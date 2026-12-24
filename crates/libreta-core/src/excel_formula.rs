use std::collections::HashMap;

use crate::book::Book;
use crate::error::{Error, Result};
use crate::expr::Expr;
use crate::formatter::format_exact;
use crate::model::CellCoordinate;

/// Where the workbook shows a cell, zero-based; `negated` when it shows the value negated, as a contra
/// line does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcelAddress {
    pub sheet: String,
    pub row: usize,
    pub column: usize,
    pub negated: bool,
}

impl ExcelAddress {
    pub fn cell(&self) -> String {
        format!("{}{}", Self::column_name(self.column), self.row + 1)
    }

    pub fn column_name(index: usize) -> String {
        let mut name = String::new();
        let mut remaining = index + 1;
        while remaining > 0 {
            let rem = (remaining - 1) % 26;
            name.insert(0, (b'A' + rem as u8) as char);
            remaining = (remaining - 1) / 26;
        }
        name
    }
}

/// A formula without its leading equals sign; `linked` when it only reads a cell on another sheet,
/// negated or not, and does no arithmetic of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExcelFormulaText {
    pub text: String,
    pub linked: bool,
}

/// A formula as Excel writes it, reading each cell where the workbook shows it. Cells show the page's sign,
/// so a contra cell reads negated; the negations are folded into the arithmetic rather than stacked.
pub struct ExcelFormula<'a> {
    book: &'a Book,
    addresses: &'a HashMap<CellCoordinate, Vec<ExcelAddress>>,
}

impl<'a> ExcelFormula<'a> {
    pub fn new(book: &'a Book, addresses: &'a HashMap<CellCoordinate, Vec<ExcelAddress>>) -> Self {
        Self { book, addresses }
    }

    /// Every cell the formula names, in both branches of a condition, since Excel carries both.
    pub fn reads(
        book: &Book,
        expression: &Expr,
        column: &str,
        scope: &str,
        line: &str,
    ) -> Result<Vec<CellCoordinate>> {
        match expression {
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => Ok(book
                .coordinate(name, written_col.as_deref(), column, scope, Some(line))
                .into_iter()
                .collect()),
            Expr::Range {
                name,
                start_column,
                end_column,
                ..
            } => Ok(
                coordinates(book, name, start_column, end_column, scope, line)?.unwrap_or_default(),
            ),
            Expr::Prior(inner) => match book.prior_period(scope, column) {
                Some(prior_column) => Self::reads(book, inner, &prior_column, scope, line),
                None => Ok(Vec::new()),
            },
            _ => {
                let mut out = Vec::new();
                for child in expression.children() {
                    out.extend(Self::reads(book, child, column, scope, line)?);
                }
                Ok(out)
            }
        }
    }

    /// The formula as written on `sheet`.
    pub fn write(
        &self,
        expression: &Expr,
        column: &str,
        scope: &str,
        line: &str,
        sheet: &str,
        negate: bool,
    ) -> Result<ExcelFormulaText> {
        let node = self.translate(expression, column, scope, line, sheet, false)?;
        let formula = if negate { negate_node(node) } else { node };
        // A contra cell's minus comes from the sign the page shows, not from any arithmetic the reader should audit.
        let linked = match &formula {
            Node::Atom { linked, .. } => *linked,
            Node::Negation(inner) => matches!(inner.as_ref(), Node::Atom { linked: true, .. }),
            _ => false,
        };
        Ok(ExcelFormulaText {
            text: render(&formula),
            linked,
        })
    }

    fn translate(
        &self,
        expression: &Expr,
        column: &str,
        scope: &str,
        line: &str,
        sheet: &str,
        condition: bool,
    ) -> Result<Node> {
        match expression {
            Expr::Number(n) => Ok(atom(format_exact(*n))),
            Expr::Ref {
                name,
                column: written_col,
                ..
            } => {
                match self
                    .book
                    .coordinate(name, written_col.as_deref(), column, scope, Some(line))
                {
                    Some(coord) => self.reference(&coord, sheet),
                    None => Ok(unavailable()),
                }
            }
            Expr::Prior(inner) => match self.book.prior_period(scope, column) {
                Some(prior_col) => self.translate(inner, &prior_col, scope, line, sheet, condition),
                None => Ok(unavailable()),
            },
            Expr::Unary { operand, .. } => {
                let inner = self.translate(operand, column, scope, line, sheet, false)?;
                Ok(negate_node(inner))
            }
            Expr::Binary { op, left, right } => {
                let l = self.translate(left, column, scope, line, sheet, false)?;
                let r = self.translate(right, column, scope, line, sheet, false)?;
                Ok(combine(*op, l, r))
            }
            Expr::Comparison { op, left, right } => {
                let excel_op = match op.as_str() {
                    "==" => "=",
                    "!=" => "<>",
                    other => other,
                };
                let l = self.translate(left, column, scope, line, sheet, false)?;
                let r = self.translate(right, column, scope, line, sheet, false)?;
                let compared = Node::Comparison {
                    op: excel_op.to_string(),
                    left: Box::new(l),
                    right: Box::new(r),
                };
                // Excel compares to TRUE or FALSE, which SUM skips when it reads them from a cell; the engine yields 1 or 0.
                if condition {
                    Ok(compared)
                } else {
                    Ok(Node::Call {
                        name: "IF".to_string(),
                        arguments: vec![compared, atom("1"), atom("0")],
                    })
                }
            }
            Expr::Function { name, arguments } if name == "if" => Ok(Node::Call {
                name: "IF".to_string(),
                arguments: vec![
                    self.translate(&arguments[0], column, scope, line, sheet, true)?,
                    self.translate(&arguments[1], column, scope, line, sheet, false)?,
                    self.translate(&arguments[2], column, scope, line, sheet, false)?,
                ],
            }),
            Expr::Function { name, arguments } => {
                self.aggregate(name, arguments, column, scope, line, sheet)
            }
            Expr::Range { .. } => Err(Error::InvalidData(
                "No Excel form for RangeExpr".to_string(),
            )),
        }
    }

    fn aggregate(
        &self,
        func_name: &str,
        arguments: &[Expr],
        column: &str,
        scope: &str,
        line: &str,
        sheet: &str,
    ) -> Result<Node> {
        let name = func_name.to_ascii_uppercase();
        if arguments.len() == 1
            && let Expr::Range {
                name: range_name,
                start_column,
                end_column,
                ..
            } = &arguments[0]
            && let Some(cells) =
                coordinates(self.book, range_name, start_column, end_column, scope, line)?
            && let Some((negated_span, true)) = self.span(&cells, sheet)?
        {
            // The negation of every cell moves outside, where min and max trade places.
            let swapped = match name.as_str() {
                "MIN" => "MAX",
                "MAX" => "MIN",
                other => other,
            };
            return Ok(negate_node(Node::Call {
                name: swapped.to_string(),
                arguments: vec![atom(negated_span)],
            }));
        }

        let mut args = Vec::new();
        for argument in arguments {
            let Expr::Range {
                name: range_name,
                start_column,
                end_column,
                ..
            } = argument
            else {
                args.push(self.translate(argument, column, scope, line, sheet, false)?);
                continue;
            };
            match coordinates(self.book, range_name, start_column, end_column, scope, line)? {
                None => args.push(unavailable()),
                Some(coords) => match self.span(&coords, sheet)? {
                    Some((span_text, false)) => args.push(atom(span_text)),
                    _ => {
                        for coord in coords {
                            args.push(self.reference(&coord, sheet)?);
                        }
                    }
                },
            }
        }
        Ok(Node::Call {
            name,
            arguments: args,
        })
    }

    /// A range Excel can write as one span: cells in a single row or column, in order, alike in sign.
    fn span(&self, coords: &[CellCoordinate], sheet: &str) -> Result<Option<(String, bool)>> {
        if coords.is_empty() {
            return Ok(None);
        }
        let mut cells = Vec::with_capacity(coords.len());
        for coord in coords {
            cells.push(self.address(coord, sheet)?);
        }
        let first = cells[0];
        let is_row = cells
            .iter()
            .enumerate()
            .all(|(i, cell)| cell.row == first.row && cell.column == first.column + i);
        let is_column = cells
            .iter()
            .enumerate()
            .all(|(i, cell)| cell.column == first.column && cell.row == first.row + i);
        if !(is_row || is_column)
            || cells
                .iter()
                .any(|cell| cell.sheet != first.sheet || cell.negated != first.negated)
        {
            return Ok(None);
        }
        let span = if cells.len() == 1 {
            first.cell()
        } else {
            format!("{}:{}", first.cell(), cells.last().unwrap().cell())
        };
        Ok(Some((
            format!("{}{span}", qualifier(first, sheet)),
            first.negated,
        )))
    }

    fn reference(&self, coord: &CellCoordinate, sheet: &str) -> Result<Node> {
        let addr = self.address(coord, sheet)?;
        let node = Node::Atom {
            text: format!("{}{}", qualifier(addr, sheet), addr.cell()),
            linked: addr.sheet != sheet,
        };
        Ok(if addr.negated {
            Node::Negation(Box::new(node))
        } else {
            node
        })
    }

    /// A cell shown on the formula's own sheet is read there, wherever else it also appears.
    fn address(&self, coord: &CellCoordinate, sheet: &str) -> Result<&ExcelAddress> {
        let shown = self.addresses.get(coord).ok_or_else(|| {
            Error::InvalidData(format!(
                "The workbook holds no cell for '{}[{}]'",
                coord.line, coord.column
            ))
        })?;
        Ok(shown
            .iter()
            .find(|addr| addr.sheet == sheet)
            .unwrap_or(&shown[0]))
    }
}

fn qualifier(address: &ExcelAddress, sheet: &str) -> String {
    if address.sheet == sheet {
        String::new()
    } else {
        format!("'{}'!", address.sheet.replace('\'', "''"))
    }
}

fn coordinates(
    book: &Book,
    range_name: &str,
    start_column: &str,
    end_column: &str,
    scope: &str,
    line: &str,
) -> Result<Option<Vec<CellCoordinate>>> {
    let Some(name) = book.resolve_self(range_name, scope, Some(line)) else {
        return Ok(None);
    };
    let cols = book.columns_in_range(&name, start_column, end_column)?;
    Ok(Some(
        cols.into_iter()
            .map(|c| CellCoordinate::new(name.clone(), c))
            .collect(),
    ))
}

#[derive(Clone, Debug)]
enum Node {
    Atom {
        text: String,
        linked: bool,
    },
    Call {
        name: String,
        arguments: Vec<Node>,
    },
    Negation(Box<Node>),
    Binary {
        op: char,
        left: Box<Node>,
        right: Box<Node>,
    },
    Comparison {
        op: String,
        left: Box<Node>,
        right: Box<Node>,
    },
}

impl Node {
    fn precedence(&self) -> u8 {
        match self {
            Node::Atom { .. } | Node::Call { .. } => 6,
            Node::Negation(_) => 5,
            Node::Binary { op: '^', .. } => 4,
            Node::Binary { op: '*' | '/', .. } => 3,
            Node::Binary { .. } => 2,
            Node::Comparison { .. } => 1,
        }
    }
}

fn atom(text: impl Into<String>) -> Node {
    Node::Atom {
        text: text.into(),
        linked: false,
    }
}

/// Stands in for a read the engine could not make, such as the period before the first. Only a branch the
/// condition never takes holds one, since a cell that needs it is unresolved and gets no formula.
fn unavailable() -> Node {
    Node::Call {
        name: "NA".to_string(),
        arguments: Vec::new(),
    }
}

/// Negates by rewriting where that removes a sign: `-(a - b)` is `b - a`, and `-(-a * b)` is `a * b`.
/// Each rewrite is exact in floating point, since negation only flips the sign bit.
fn negate_node(node: Node) -> Node {
    if let Some(pos) = positive(&node) {
        return pos;
    }
    match node {
        Node::Binary {
            op: '-',
            left,
            right,
        } => combine('+', negate_node(*left), *right),
        Node::Binary {
            op: '+',
            left,
            right,
        } => combine('-', negate_node(*left), *right),
        Node::Binary {
            op: op @ ('*' | '/'),
            left,
            right,
        } => Node::Binary {
            op,
            left: Box::new(negate_node(*left)),
            right,
        },
        other => Node::Negation(Box::new(other)),
    }
}

fn combine(op: char, left: Node, right: Node) -> Node {
    let pos_left = positive(&left);
    let pos_right = positive(&right);
    match (op, pos_left, pos_right) {
        ('+', _, Some(pos_r)) => combine('-', left, pos_r),
        ('+', Some(pos_l), None) => Node::Binary {
            op: '-',
            left: Box::new(right),
            right: Box::new(pos_l),
        },
        ('-', _, Some(pos_r)) => combine('+', left, pos_r),
        ('*' | '/', _, Some(pos_r)) => Node::Binary {
            op,
            left: Box::new(negate_node(left)),
            right: Box::new(pos_r),
        },
        _ => Node::Binary {
            op,
            left: Box::new(left),
            right: Box::new(right),
        },
    }
}

/// A term that reads negated, such as `-a` or `-a * b`, without its sign; `None` for any other.
fn positive(node: &Node) -> Option<Node> {
    match node {
        Node::Negation(inner) => Some((**inner).clone()),
        Node::Binary {
            op: op @ ('*' | '/'),
            left,
            right,
        } => positive(left).map(|pos_left| Node::Binary {
            op: *op,
            left: Box::new(pos_left),
            right: right.clone(),
        }),
        _ => None,
    }
}

fn render(node: &Node) -> String {
    match node {
        Node::Atom { text, .. } => text.clone(),
        Node::Call { name, arguments } => {
            let rendered: Vec<String> = arguments.iter().map(render).collect();
            format!("{name}({})", rendered.join(","))
        }
        Node::Negation(operand) => {
            format!(
                "-{}",
                operand_str(operand, operand.precedence() < node.precedence())
            )
        }
        Node::Binary { op, left, right } => {
            // Excel binds a unary minus tighter than a power, so -a^2 would square the negation.
            let left_paren = left.precedence() < node.precedence()
                || (*op == '^' && matches!(left.as_ref(), Node::Negation(_)));
            let right_paren = right.precedence() <= node.precedence();
            format!(
                "{}{}{}",
                operand_str(left, left_paren),
                op,
                operand_str(right, right_paren)
            )
        }
        Node::Comparison { op, left, right } => {
            let left_paren = left.precedence() <= node.precedence();
            let right_paren = right.precedence() <= node.precedence();
            format!(
                "{}{}{}",
                operand_str(left, left_paren),
                op,
                operand_str(right, right_paren)
            )
        }
    }
}

fn operand_str(node: &Node, parenthesize: bool) -> String {
    if parenthesize {
        format!("({})", render(node))
    } else {
        render(node)
    }
}
