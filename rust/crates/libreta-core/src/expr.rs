use crate::error::{Error, Result};

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Ref {
        name: String,
        column: Option<String>,
        start: usize,
        length: usize,
        byte_start: usize,
        byte_end: usize,
    },
    Range {
        name: String,
        start_column: String,
        end_column: String,
        start: usize,
        length: usize,
        byte_start: usize,
        byte_end: usize,
    },
    Prior(Box<Expr>),
    Unary {
        op: char,
        operand: Box<Expr>,
    },
    Binary {
        op: char,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Comparison {
        op: String,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Function {
        name: String,
        arguments: Vec<Expr>,
    },
}

impl Expr {
    /// Whether every reference names its column, so the expression has one value whatever column it is in.
    pub fn pinned(&self) -> bool {
        fn walk(node: &Expr, any: &mut bool) -> bool {
            match node {
                Expr::Ref { column, .. } => {
                    *any = true;
                    column.is_some()
                }
                Expr::Range { .. } => {
                    *any = true;
                    true
                }
                Expr::Prior(inner) => walk(inner, any),
                Expr::Unary { operand, .. } => walk(operand, any),
                Expr::Binary { left, right, .. } => walk(left, any) && walk(right, any),
                Expr::Comparison { left, right, .. } => walk(left, any) && walk(right, any),
                Expr::Function { arguments, .. } => arguments.iter().all(|arg| walk(arg, any)),
                Expr::Number(_) => true,
            }
        }
        let mut any = false;
        walk(self, &mut any) && any
    }

    pub fn children(&self) -> Vec<&Expr> {
        match self {
            Expr::Function { arguments, .. } => arguments.iter().collect(),
            Expr::Prior(inner) => vec![inner.as_ref()],
            Expr::Unary { operand, .. } => vec![operand.as_ref()],
            Expr::Binary { left, right, .. } => vec![left.as_ref(), right.as_ref()],
            Expr::Comparison { left, right, .. } => vec![left.as_ref(), right.as_ref()],
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TokenKind {
    Number,
    Identifier,
    String,
    Symbol,
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    text: String,
    utf16_start: usize,
    utf16_end: usize,
    byte_start: usize,
    byte_end: usize,
}

pub fn parse(source: &str) -> Result<Expr> {
    let tokens = tokenize(source)?;
    let mut position = 0;
    let expr = parse_expression(&tokens, &mut position)?;
    if position != tokens.len() {
        return Err(Error::Format(format!(
            "Unexpected '{}' in formula: {source}",
            tokens[position].text
        )));
    }
    Ok(expr)
}

fn parse_expression(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    let left = parse_additive(tokens, position)?;
    if *position >= tokens.len()
        || !matches!(
            tokens[*position].text.as_str(),
            "<" | "<=" | ">" | ">=" | "==" | "!="
        )
    {
        return Ok(left);
    }
    let op = tokens[*position].text.clone();
    *position += 1;
    let right = parse_additive(tokens, position)?;
    Ok(Expr::Comparison {
        op,
        left: Box::new(left),
        right: Box::new(right),
    })
}

fn parse_additive(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    let mut left = parse_term(tokens, position)?;
    while *position < tokens.len()
        && (tokens[*position].text == "+" || tokens[*position].text == "-")
    {
        let op = tokens[*position].text.chars().next().unwrap();
        *position += 1;
        let right = parse_term(tokens, position)?;
        left = Expr::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        };
    }
    Ok(left)
}

fn parse_term(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    let mut left = parse_unary(tokens, position)?;
    while *position < tokens.len()
        && (tokens[*position].text == "*" || tokens[*position].text == "/")
    {
        let op = tokens[*position].text.chars().next().unwrap();
        *position += 1;
        let right = parse_unary(tokens, position)?;
        left = Expr::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        };
    }
    Ok(left)
}

fn parse_unary(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    if *position < tokens.len() && tokens[*position].text == "-" {
        *position += 1;
        let operand = parse_unary(tokens, position)?;
        return Ok(Expr::Unary {
            op: '-',
            operand: Box::new(operand),
        });
    }
    parse_power(tokens, position)
}

fn parse_power(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    let left = parse_primary(tokens, position)?;
    if *position >= tokens.len() || tokens[*position].text != "^" {
        return Ok(left);
    }
    *position += 1;
    let right = parse_unary(tokens, position)?;
    Ok(Expr::Binary {
        op: '^',
        left: Box::new(left),
        right: Box::new(right),
    })
}

fn parse_primary(tokens: &[Token], position: &mut usize) -> Result<Expr> {
    if *position >= tokens.len() {
        return Err(Error::Format("Formula ended unexpectedly".to_string()));
    }

    let token = &tokens[*position];
    if token.kind == TokenKind::Number {
        *position += 1;
        let value: f64 = token
            .text
            .parse()
            .map_err(|_| Error::Format(format!("Invalid number '{}' in formula", token.text)))?;
        return Ok(Expr::Number(value));
    }

    if token.text == "(" {
        *position += 1;
        let inner = parse_expression(tokens, position)?;
        expect(tokens, position, ")")?;
        return Ok(inner);
    }

    if token.kind == TokenKind::Identifier {
        *position += 1;
        let is_call = *position < tokens.len() && tokens[*position].text == "(";
        if !is_call {
            if *position >= tokens.len() || tokens[*position].text != "[" {
                return Ok(Expr::Ref {
                    name: token.text.clone(),
                    column: None,
                    start: token.utf16_start,
                    length: token.utf16_end - token.utf16_start,
                    byte_start: token.byte_start,
                    byte_end: token.byte_end,
                });
            }

            *position += 1;
            if *position >= tokens.len() || tokens[*position].kind != TokenKind::String {
                return Err(Error::Format("Expected a quoted column name".to_string()));
            }
            let start_column = tokens[*position].text.clone();
            *position += 1;

            if *position < tokens.len() && tokens[*position].text == ":" {
                *position += 1;
                if *position >= tokens.len() || tokens[*position].kind != TokenKind::String {
                    return Err(Error::Format("Expected a quoted range end".to_string()));
                }
                let end_column = tokens[*position].text.clone();
                *position += 1;
                expect(tokens, position, "]")?;
                let close = &tokens[*position - 1];
                return Ok(Expr::Range {
                    name: token.text.clone(),
                    start_column,
                    end_column,
                    start: token.utf16_start,
                    length: close.utf16_end - token.utf16_start,
                    byte_start: token.byte_start,
                    byte_end: close.byte_end,
                });
            }

            expect(tokens, position, "]")?;
            let close = &tokens[*position - 1];
            return Ok(Expr::Ref {
                name: token.text.clone(),
                column: Some(start_column),
                start: token.utf16_start,
                length: close.utf16_end - token.utf16_start,
                byte_start: token.byte_start,
                byte_end: close.byte_end,
            });
        }

        *position += 1;
        let mut arguments = Vec::new();
        if *position >= tokens.len() || tokens[*position].text != ")" {
            loop {
                arguments.push(parse_expression(tokens, position)?);
                if *position >= tokens.len() || tokens[*position].text != "," {
                    break;
                }
                *position += 1;
            }
        }
        expect(tokens, position, ")")?;

        match token.text.as_str() {
            "prior" => {
                expect_arguments(&token.text, &arguments, 1, 1)?;
                return Ok(Expr::Prior(Box::new(arguments.into_iter().next().unwrap())));
            }
            "sum" | "min" | "max" | "average" | "median" => {
                expect_arguments(&token.text, &arguments, 1, usize::MAX)?;
                return Ok(Expr::Function {
                    name: token.text.clone(),
                    arguments,
                });
            }
            "if" => {
                expect_arguments(&token.text, &arguments, 3, 3)?;
                return Ok(Expr::Function {
                    name: token.text.clone(),
                    arguments,
                });
            }
            "eomonth" => {
                expect_arguments(&token.text, &arguments, 2, 2)?;
                if arguments
                    .iter()
                    .any(|arg| matches!(arg, Expr::Range { .. }))
                {
                    return Err(Error::Format(
                        "Function 'eomonth' takes a date and a number of months, not a range"
                            .to_string(),
                    ));
                }
                return Ok(Expr::Function {
                    name: token.text.clone(),
                    arguments,
                });
            }
            _ => {
                return Err(Error::Format(format!("Unknown function '{}'", token.text)));
            }
        }
    }

    Err(Error::Format(format!(
        "Unexpected '{}' in formula",
        token.text
    )))
}

fn expect_arguments(function: &str, arguments: &[Expr], min: usize, max: usize) -> Result<()> {
    if arguments.len() < min || arguments.len() > max {
        let expected = if min == max {
            min.to_string()
        } else {
            format!("at least {min}")
        };
        let plural = if min == 1 { "" } else { "s" };
        return Err(Error::Format(format!(
            "Function '{function}' expects {expected} argument{plural}"
        )));
    }
    Ok(())
}

fn expect(tokens: &[Token], position: &mut usize, text: &str) -> Result<()> {
    if *position >= tokens.len() || tokens[*position].text != text {
        return Err(Error::Format(format!("Expected '{text}'")));
    }
    *position += 1;
    Ok(())
}

fn tokenize(source: &str) -> Result<Vec<Token>> {
    // Build byte -> UTF-16 code unit offset lookup for exact JS/C# span parity.
    let mut byte_to_utf16 = vec![0usize; source.len() + 1];
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in source.char_indices() {
        byte_to_utf16[byte_idx] = u16_pos;
        u16_pos += ch.len_utf16();
    }
    byte_to_utf16[source.len()] = u16_pos;

    let mut tokens = Vec::new();
    let mut index = 0usize;
    let bytes = source.as_bytes();

    while index < source.len() {
        let current = source[index..].chars().next().unwrap();
        if current.is_whitespace() {
            index += current.len_utf8();
            continue;
        }

        let next_is_digit = source[index + current.len_utf8()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit());
        if current.is_ascii_digit() || (current == '.' && next_is_digit) {
            let start = index;
            while index < source.len() {
                let c = bytes[index] as char;
                if c.is_ascii_digit() || c == '.' {
                    index += 1;
                } else {
                    break;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Number,
                text: source[start..index].to_string(),
                utf16_start: byte_to_utf16[start],
                utf16_end: byte_to_utf16[index],
                byte_start: start,
                byte_end: index,
            });
            continue;
        }

        if current.is_alphabetic() || current == '_' {
            let start = index;
            while index < source.len() {
                let ch = source[index..].chars().next().unwrap();
                if ch.is_alphanumeric() || ch == '_' || ch == '.' {
                    index += ch.len_utf8();
                    continue;
                }
                if source[index..].starts_with("::") {
                    let after = &source[index + 2..];
                    if after
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_alphabetic() || c == '_')
                    {
                        index += 2;
                        continue;
                    }
                }
                break;
            }
            tokens.push(Token {
                kind: TokenKind::Identifier,
                text: source[start..index].to_string(),
                utf16_start: byte_to_utf16[start],
                utf16_end: byte_to_utf16[index],
                byte_start: start,
                byte_end: index,
            });
            continue;
        }

        if current == '"' {
            let token_start = index;
            index += 1;
            let text_start = index;
            while index < source.len() {
                let ch = source[index..].chars().next().unwrap();
                if ch == '"' {
                    break;
                }
                index += ch.len_utf8();
            }
            if index >= source.len() {
                return Err(Error::Format("Unterminated string in formula".to_string()));
            }
            let text_end = index;
            index += 1;
            tokens.push(Token {
                kind: TokenKind::String,
                text: source[text_start..text_end].to_string(),
                utf16_start: byte_to_utf16[token_start],
                utf16_end: byte_to_utf16[index],
                byte_start: token_start,
                byte_end: index,
            });
            continue;
        }

        let two_char = source.get(index..index + 2);
        if matches!(two_char, Some("<=" | ">=" | "==" | "!=")) {
            tokens.push(Token {
                kind: TokenKind::Symbol,
                text: two_char.unwrap().to_string(),
                utf16_start: byte_to_utf16[index],
                utf16_end: byte_to_utf16[index + 2],
                byte_start: index,
                byte_end: index + 2,
            });
            index += 2;
            continue;
        }

        if "+-*/^()[],:<>".contains(current) {
            tokens.push(Token {
                kind: TokenKind::Symbol,
                text: current.to_string(),
                utf16_start: byte_to_utf16[index],
                utf16_end: byte_to_utf16[index + 1],
                byte_start: index,
                byte_end: index + 1,
            });
            index += 1;
            continue;
        }

        return Err(Error::Format(format!(
            "Unexpected character '{current}' in formula"
        )));
    }

    Ok(tokens)
}
