/// Splits one CSV line, where a cell in double quotes may hold commas and `""` stands for a quote.
/// Fails on an unterminated quote or text after a closing one; cells never span lines.
pub fn try_split(line: &str) -> Option<Vec<String>> {
    if !line.contains('"') {
        return Some(line.split(',').map(str::to_string).collect());
    }

    let mut parsed = Vec::new();
    let mut index = 0;
    loop {
        let start = index;
        while let Some(ch) = line[index..].chars().next() {
            if ch.is_whitespace() {
                index += ch.len_utf8();
            } else {
                break;
            }
        }

        if line[index..].starts_with('"') {
            let mut cell = String::new();
            index += 1;
            loop {
                let ch = line[index..].chars().next()?;
                if ch == '"' {
                    if line[index + 1..].starts_with('"') {
                        cell.push('"');
                        index += 2;
                        continue;
                    }
                    index += 1;
                    break;
                }
                cell.push(ch);
                index += ch.len_utf8();
            }

            while let Some(ch) = line[index..].chars().next() {
                if ch.is_whitespace() {
                    index += ch.len_utf8();
                } else {
                    break;
                }
            }

            if index < line.len() && !line[index..].starts_with(',') {
                return None;
            }
            parsed.push(cell);
        } else {
            index = match line[start..].find(',') {
                Some(offset) => start + offset,
                None => line.len(),
            };
            parsed.push(line[start..index].to_string());
        }

        if index == line.len() {
            return Some(parsed);
        }
        index += 1;
    }
}
