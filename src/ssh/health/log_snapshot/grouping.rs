//! Optional normalization of variable text in SSH log comparison keys.
use anyhow::{Context, Result, ensure};
use regex::{Regex, RegexBuilder};
use std::borrow::Cow;

pub fn compile(pattern: &str) -> Result<Regex> {
    ensure!(
        !pattern.is_empty() && pattern.len() <= 1024 && !pattern.chars().any(char::is_control),
        "Invalid grouping regex. Enter a single line of up to 1 KiB"
    );
    RegexBuilder::new(pattern)
        .size_limit(1024 * 1024)
        .build()
        .context("Invalid grouping regex")
}

pub fn mask<'a>(message: &'a str, pattern: &Regex) -> Cow<'a, str> {
    let mut matches = pattern
        .find_iter(message)
        .filter(|matched| !matched.is_empty());
    let Some(first) = matches.next() else {
        return Cow::Borrowed(message);
    };
    let mut masked = String::with_capacity(message.len());
    let mut end = 0;
    for matched in std::iter::once(first).chain(matches) {
        masked.push_str(&message[end..matched.start()]);
        masked.push('*');
        end = matched.end();
    }
    masked.push_str(&message[end..]);
    Cow::Owned(masked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_every_nonempty_match_and_keeps_unmatched_text() -> Result<()> {
        let pattern = compile(r"[0-9]+|^|$")?;
        assert_eq!(
            mask("request 201 failed in 33 ms", &pattern),
            "request * failed in * ms"
        );
        assert!(matches!(
            mask("retry now", &pattern),
            Cow::Borrowed("retry now")
        ));
        assert!(compile("[").is_err());
        assert!(compile(&"x".repeat(1025)).is_err());
        Ok(())
    }
}
