//! SSH exec first passes the command through the account's login shell.

/// Quote one argument (including a script passed to sh -c) for POSIX shells
/// and Fish. Fish consumes \' and \\ inside single quotes. Move a backslash
/// outside the quotes when either escape could form, including at the end of
/// the word. Both shell families understand unquoted \\ and \'.
pub(crate) fn quote(value: &str) -> String {
    let mut word = String::with_capacity(value.len() + 2);
    word.push('\'');
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => word.push_str(r"'\''"),
            '\\' if matches!(chars.peek(), None | Some('\\' | '\'' | '\r' | '\n')) => {
                word.push_str(r"'\\'");
            }
            _ => word.push(ch),
        }
    }
    word.push('\'');
    word
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_literal_backslashes_at_quote_boundaries() {
        assert_eq!(quote(""), "''");
        assert_eq!(quote(r"unit\x2dname"), r"'unit\x2dname'");
        assert_eq!(quote(r"trail\"), r"'trail'\\''");
        assert_eq!(quote(r"one\'s"), r"'one'\\''\''s'");
        assert_eq!(quote(r"two\\slashes"), r"'two'\\'\slashes'");
    }

    // The Linux shell-directory check runs this module standalone so it tests
    // the production encoder without a Windows GUI or an SSH server.
    #[cfg(unix)]
    #[test]
    fn login_shells_pass_the_same_scripts_and_arguments_byte_for_byte() {
        let words = [
            "",
            r"one\'s folder",
            r"trailing\",
            r"\\",
            r"four\\\\slashes",
            "line\\\nbreak\n",
            "雪 $HOME * ; # ~ \" | &",
            include_str!("health-systemd-timer-control.sh"),
        ];
        let args = words.map(quote).join(" ");
        let command = format!(r"printf '<%s>\n' {args}");
        let expected = format!("<{}>\n", words.join(">\n<"));
        for shell in ["sh", "bash", "zsh", "fish"] {
            let output = std::process::Command::new(shell)
                .args(["-c", &command])
                .output()
                .unwrap();
            assert!(output.status.success(), "{shell}: {:?}", output.stderr);
            assert_eq!(output.stdout, expected.as_bytes(), "{shell}");
        }
    }
}
