//! Find literal command heads on a single Unix or PowerShell line for manual lookup.
//! This is deliberately conservative. If splitting is ambiguous, keep the
//! ordinary first-command lookup. Nothing is evaluated or expanded.

use super::ManualShell;

const MAX_COMMANDS: usize = 16;

pub(super) fn commands(line: &str, shell: ManualShell) -> Option<Vec<&str>> {
    if line.len() > 4096 || line.contains(['\r', '\n']) {
        return None;
    }
    let powershell = shell == ManualShell::PowerShell;
    let escape = if powershell { '\u{60}' } else { '\\' };
    // Stop-parsing tokens, block comments and smart quote delimiters
    // need the full PowerShell lexer. Keep one-command lookup for these.
    if powershell
        && (line.contains("--%")
            || line.contains("<#")
            || line.contains(['\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}']))
    {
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
        if ch == escape {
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
            // PowerShell allows an invocation operator before a literal
            // executable, including after a pipe.
            '&' if powershell
                && line[start..index].trim().is_empty()
                && !line[index + 1..].starts_with('&') => {}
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
                if ch == '|'
                    && cursor
                        .next_if(|(_, c)| *c == '|' || (!powershell && *c == '&'))
                        .is_some()
                {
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

    fn commands(line: &str) -> Option<Vec<&str>> {
        super::commands(line, ManualShell::Unix)
    }

    #[test]
    fn powershell_escapes_pipes_with_a_backtick_and_accepts_a_literal_call_operator() {
        let stages = |line| super::commands(line, ManualShell::PowerShell);
        assert_eq!(
            stages(
                r#"Write-Output a`|b | & 'C:\bin\sort.exe' | Select-String 'it''s|ok' # | ignored"#
            )
            .unwrap(),
            [
                "Write-Output a`|b",
                r#"& 'C:\bin\sort.exe'"#,
                "Select-String 'it''s|ok'"
            ]
        );
        assert_eq!(
            stages(r#"Get-Item C:\ | Sort-Object; Get-Date"#).unwrap(),
            [r"Get-Item C:\", "Sort-Object", "Get-Date"]
        );
        assert_eq!(
            stages("Get-Date 2>&1 | Out-String && Get-Item").unwrap(),
            ["Get-Date 2>&1", "Out-String", "Get-Item"]
        );
        assert!(stages("Get-Item | Where-Object { $_.Length } | Sort-Object").is_none());
        assert!(stages("echo --% e | foo").is_none());
        assert!(stages("foo <# | comment #> | bar").is_none());
    }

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
