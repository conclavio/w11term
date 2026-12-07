//! Text formatting and number parsing shared by the diagnostic viewers and CLI.

pub fn safe_text(text: &str) -> String {
    escape_display(text, |c| c.is_control() && c != '\t')
}

/// Reveal invisible formatting characters in values the user is asked to approve.
pub fn approval_text(text: &str) -> String {
    escape_display(text, approval_requires_escape)
}

/// Reveal formatting and controls in multiline approval text while keeping LF
/// as a visual line break. Double literal backslashes to distinguish escapes.
pub fn approval_multiline_text(text: &str) -> String {
    escape_display(text, |c| {
        c != '\n' && (c == '\\' || approval_requires_escape(c))
    })
}

fn approval_requires_escape(c: char) -> bool {
    static FORMAT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[\p{Cf}\p{Default_Ignorable_Code_Point}]")
            .expect("fixed Unicode approval character class")
    });
    c.is_control() || (!c.is_ascii() && FORMAT.is_match(c.encode_utf8(&mut [0; 4])))
}

pub(crate) fn escape_display(text: &str, escape_other: impl Fn(char) -> bool) -> String {
    let mut safe = String::with_capacity(text.len());
    for c in text.chars() {
        if escape_other(c)
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            safe.extend(c.escape_default());
        } else {
            safe.push(c);
        }
    }
    safe
}

pub fn ssh_endpoint(user: &str, host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("{user}@[{host}]:{port}")
    } else {
        format!("{user}@{host}:{port}")
    }
}

pub fn bytes(value: u64) -> String {
    for (unit, scale) in [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ] {
        if value >= scale {
            return format!("{:.1} {unit}", value as f64 / scale as f64);
        }
    }
    format!("{value} B")
}

pub fn signed_delta(before: u64, after: u64, magnitude: impl FnOnce(u64) -> String) -> String {
    let sign = match after.cmp(&before) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    };
    format!("{sign}{}", magnitude(after.abs_diff(before)))
}

/// Parse a nonnegative decimal with up to two fractional digits into exact hundredths.
pub fn parse_unsigned_hundredths(value: &str) -> Option<u64> {
    let (whole, fraction) = value
        .split_once('.')
        .map_or((value, ""), |(whole, fraction)| (whole, fraction));
    let decimal_places = fraction.len();
    if whole.is_empty()
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || decimal_places > 2
        || (decimal_places == 0 && value.contains('.'))
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let whole = whole.parse::<u64>().ok()?;
    let hundredths = match decimal_places {
        0 => 0,
        1 => fraction.parse::<u64>().ok()? * 10,
        _ => fraction.parse::<u64>().ok()?,
    };
    whole.checked_mul(100)?.checked_add(hundredths)
}

pub fn markdown_literal(text: &str) -> String {
    // Use a delimiter longer than any backtick run in the label.
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest + 1);
    format!("{ticks} {text} {ticks}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_escapes_layout_controls_and_line_breaks_but_keeps_tabs() {
        assert_eq!(
            safe_text("雪\t👩\u{200d}💻\r\n\u{2028}a\u{2029}b\u{202e}c\u{2066}d"),
            "雪\t👩\u{200d}💻\\r\\n\\u{2028}a\\u{2029}b\\u{202e}c\\u{2066}d"
        );
    }

    #[test]
    fn approval_reveals_invisible_characters_including_emoji_joiners() {
        assert_eq!(
            approval_text("a\t\u{00ad}b\u{200b}c\u{2060}👩\u{200d}💻\u{e0061}"),
            r"a\t\u{ad}b\u{200b}c\u{2060}👩\u{200d}💻\u{e0061}"
        );
    }

    #[test]
    fn approval_escapes_unicode_formatting_but_keeps_literal_backslashes() {
        assert_eq!(
            approval_text("C:\\logs\\notes 雪 a\u{301} \u{600}\u{fe0f}\u{e0100}\u{1160}"),
            concat!(
                r"C:\logs\notes 雪 ",
                "a\u{301} ",
                r"\u{600}\u{fe0f}\u{e0100}\u{1160}",
            ),
        );
    }

    #[test]
    fn multiline_approval_preserves_lf_and_distinguishes_literal_escapes() {
        assert_eq!(
            approval_multiline_text("雪\\u{fe0f}\t\u{2066}\r\ncheck\u{1b}\u{fe0f}\u{2028}\nnormal"),
            concat!(
                r"雪\\u{fe0f}\t\u{2066}\r",
                "\n",
                r"check\u{1b}\u{fe0f}\u{2028}",
                "\nnormal",
            ),
        );
    }
}
