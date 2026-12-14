//! Find literal command heads on a single Unix shell line for manual lookup.
//! This is deliberately conservative. If splitting is ambiguous, keep the
//! ordinary first-command lookup. Nothing is evaluated or expanded.

const MAX_COMMANDS: usize = 16;

pub(super) fn commands(line: &str) -> Option<Vec<&str>> {
    if line.len() > 4096 || line.contains(['\r', '\n']) {
        return None;
    }
    let mut cursor = line.char_indices().peekable();
    let mut start = 0;
    let mut quote = None;
    let mut parts = Vec::new();
    let mut boundary = true;
    let mut end = line.len();
    while let Some((index, ch)) = cursor.next() {
        if quote == Some('\'') {
            if ch == '\'' {
                quote = None;
            }
            continue;
        }
        if ch == '\\' {
            cursor.next()?;
            boundary = false;
            continue;
        }
        // Substitutions can contain arbitrary nested quoting and pipelines.
        if ch == '\u{60}'
            || (ch == '$'
                && cursor
                    .peek()
                    .is_some_and(|(_, c)| matches!(c, '(' | '{' | '\'' | '"')))
        {
            return None;
        }
        if quote == Some('"') {
            if ch == '"' {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => quote = Some(ch),
            '#' if boundary => {
                end = index;
                break;
            }
            '(' | ')' | '{' | '}' => return None,
            '|' | '&' | ';' => {
                // Redirections such as 2>&1, &>file and >|file.
                if (ch != ';' && line[..index].ends_with(['>', '<']))
                    || (ch == '&' && line[index + 1..].starts_with('>'))
                {
                    boundary = true;
                    continue;
                }
                let part = line[start..index].trim();
                if part.is_empty() || parts.len() == MAX_COMMANDS - 1 {
                    return None;
                }
                parts.push(part);
                start = index + 1;
                if ch == '|' && cursor.next_if(|(_, c)| matches!(c, '&' | '|')).is_some() {
                    start += 1;
                } else if ch == '&' {
                    cursor.next_if(|(_, c)| *c == '&')?;
                    start += 1;
                }
                boundary = true;
                continue;
            }
            _ => (),
        }
        boundary = ch.is_whitespace();
    }
    if quote.is_some() || parts.is_empty() {
        return None;
    }
    let last = line[start..end].trim();
    if !last.is_empty() {
        parts.push(last);
    } else if !line[..end].trim_end().ends_with(';') {
        return None;
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_separators_escapes_comments_and_redirections_remain_arguments() {
        assert_eq!(
            commands(r#"journalctl 2>&1 | rg 'a|b' |& sed "s/;/_/g" && echo a\|b || git status; pwd # | ignored"#).unwrap(),
            ["journalctl 2>&1", "rg 'a|b'", r#"sed "s/;/_/g""#, r"echo a\|b", "git status", "pwd"]
        );
        assert_eq!(
            commands("cat <in | sort >|out; sudo git log &>file;").unwrap(),
            ["cat <in", "sort >|out", "sudo git log &>file"]
        );
        assert!(commands("printf '%s' 'a|b'").is_none());
        assert!(commands("ps # cpu | pretend").is_none());
    }

    #[test]
    fn complex_or_unfinished_lines_retain_first_command_behavior() {
        for input in [
            "one | 'bad",
            "one | ",
            "one & two",
            "one ||| two",
            "cat <<EOF\nline | more",
            "one $(a | b) | tail",
            "one | (two || three)",
            "one | head \\",
            "echo \"$(echo a | b)\" | head",
            "cat | `echo head`",
            "echo ${name:-a|b} | cat",
        ] {
            assert!(commands(input).is_none(), "{input}");
        }
        assert!(commands(&["cat"; MAX_COMMANDS].join("|")).is_some());
        assert!(commands(&["cat"; MAX_COMMANDS + 1].join("|")).is_none());
    }
}
