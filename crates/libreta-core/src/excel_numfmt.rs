use crate::error::{Error, Result};
use crate::formatter::format_exact;
use crate::schema::FormatSpec;

/// Translates a `formats.yaml` `FormatSpec` into an Excel number format string so a cell holds its
/// exact value and only displays the scaled, rounded, and decorated form.
///
/// `zero` replaces a zero outright, as a calculated zero reads as a dash.
pub fn excel_number_format(spec: &FormatSpec, zero: Option<&str>) -> Result<String> {
    if let Some(pattern) = &spec.date {
        return date_pattern(pattern);
    }

    let mut suffix = spec.suffix.as_str();
    let percent = spec.scale == 100.0 && suffix.ends_with('%');
    if percent {
        suffix = &suffix[..suffix.len() - 1];
    }
    let thousands = if percent { 0 } else { thousands(spec.scale)? };

    let mut digits = String::from(if spec.separator.is_empty() {
        "0"
    } else {
        "#,##0"
    });
    if spec.decimals > 0 {
        digits.push('.');
        for _ in 0..spec.decimals {
            digits.push('0');
        }
    }
    for _ in 0..thousands {
        digits.push(',');
    }

    let positive = format!(
        "{}{}{}{}",
        literal(&spec.prefix),
        digits,
        literal(suffix),
        if percent { "%" } else { "" }
    );
    let negative = if spec.negative == "parentheses" {
        format!("({positive})")
    } else {
        format!("-{positive}")
    };

    Ok(match zero {
        None => format!("{positive};{negative}"),
        Some(z) => format!("{positive};{negative};{}", literal(z)),
    })
}

fn thousands(scale: f64) -> Result<usize> {
    for commas in 0..=4 {
        if (scale * 1000_f64.powi(commas as i32) - 1.0).abs() < 1e-9 {
            return Ok(commas);
        }
    }
    Err(Error::InvalidData(format!(
        "A format with scale {} cannot be written to Excel, which scales only by thousands or to a percent.",
        format_exact(scale)
    )))
}

fn date_pattern(pattern: &str) -> Result<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut format = String::new();
    let mut index = 0;

    while index < chars.len() {
        let symbol = chars[index];
        if matches!(symbol, 'y' | 'M' | 'd') {
            let mut run = 1;
            while index + run < chars.len() && chars[index + run] == symbol {
                run += 1;
            }
            let count = if symbol == 'M' { run.min(4) } else { run };
            let lower = symbol.to_ascii_lowercase();
            for _ in 0..count {
                format.push(lower);
            }
            index += run;
        } else if symbol == '\'' || symbol == '"' {
            let Some(rel_end) = chars[index + 1..].iter().position(|&c| c == symbol) else {
                return Err(Error::InvalidData(format!(
                    "Date pattern '{pattern}' leaves a quote open."
                )));
            };
            let end = index + 1 + rel_end;
            let inner: String = chars[index + 1..end].iter().collect();
            format.push_str(&literal(&inner));
            index = end + 1;
        } else if symbol == '\\' && index + 1 < chars.len() {
            index += 1;
            format.push_str(&literal(&chars[index].to_string()));
            index += 1;
        } else if symbol.is_alphabetic() {
            return Err(Error::InvalidData(format!(
                "Date pattern '{pattern}' uses '{symbol}', which a date without a time cannot show in Excel."
            )));
        } else {
            if matches!(symbol, ' ' | '-' | '/' | ',' | '.' | ':' | '(' | ')') {
                format.push(symbol);
            } else {
                format.push_str(&literal(&symbol.to_string()));
            }
            index += 1;
        }
    }

    Ok(format)
}

fn literal(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("\"{}\"", text.replace('"', "\"\\\"\""))
    }
}
