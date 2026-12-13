use std::borrow::Cow;

const MAX_KITTY_REPLY_TEXT: usize = 256;

pub(super) fn kitty_reply_text(message: &str) -> Cow<'_, str> {
    let is_printable = |ch| matches!(ch, ' '..='~');
    if message.len() <= MAX_KITTY_REPLY_TEXT && message.chars().all(is_printable) {
        return Cow::Borrowed(message);
    }
    Cow::Owned(
        message
            .chars()
            .take(MAX_KITTY_REPLY_TEXT)
            .map(|ch| if is_printable(ch) { ch } else { '?' })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::kitty_reply_text;

    #[test]
    fn kitty_reply_keeps_printable_text() {
        assert_eq!(kitty_reply_text("OK"), "OK");
        assert_eq!(
            kitty_reply_text("EINVAL:invalid image dimensions"),
            "EINVAL:invalid image dimensions"
        );
    }

    #[test]
    fn kitty_reply_replaces_non_printable_characters() {
        assert_eq!(
            kitty_reply_text("EINVAL:one\n\t\u{7f}é two"),
            "EINVAL:one???? two"
        );
    }

    #[test]
    fn kitty_reply_truncates_text_to_its_byte_limit() {
        let prefix = "a".repeat(super::MAX_KITTY_REPLY_TEXT - 1);
        let message = format!("{prefix}é tail");
        assert_eq!(kitty_reply_text(&message), format!("{prefix}?"));
    }
}
