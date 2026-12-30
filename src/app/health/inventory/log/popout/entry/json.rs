//! Indent valid log payloads without round-tripping through a map or a float.
//! The original line remains the source for Copy and for the raw view.
use serde_json::value::RawValue;

// Skip common syslog prefixes (including [pid]) but never retry an unbounded
// set of candidate offsets on a hostile line.
fn payload_start(text: &str) -> Option<usize> {
    let end = text.trim_end().as_bytes().last()?;
    let open = match end {
        b'}' => '{',
        b']' => '[',
        _ => return None,
    };
    text.match_indices(open)
        .map(|(offset, _)| offset)
        .take_while(|offset| *offset <= 1024)
        .filter(|&offset| {
            offset == 0 || matches!(text.as_bytes()[offset - 1], b' ' | b'\t' | b':' | b'=')
        })
        .take(4)
        .find(|&offset| serde_json::from_str::<&RawValue>(&text[offset..]).is_ok())
}

pub(super) fn format(text: &str) -> Option<String> {
    let start = payload_start(text)?;
    let mut out = String::with_capacity(text.len());
    if start > 0 {
        let prefix = text[..start].trim_end();
        if !prefix.is_empty() {
            out.push_str(prefix);
            out.push('\n');
        }
    }
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut indent = false;
    for c in text[start..].chars() {
        if quoted {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
        } else if !c.is_ascii_whitespace() {
            if matches!(c, ']' | '}') {
                depth = depth.checked_sub(1)?;
                indent = !out.ends_with(['[', '{']);
            }
            if indent {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', depth * 2));
                indent = false;
            }
            out.push(c);
            match c {
                '"' => quoted = true,
                '{' | '[' => {
                    depth += 1;
                    if depth > 64 {
                        return None;
                    }
                    indent = true;
                }
                ',' => indent = true,
                ':' => out.push(' '),
                _ => (),
            }
        }
        if out.len() > w11term::clipboard::MAX_TEXT {
            return None;
        }
    }
    (out != text).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_duplicate_keys_order_numbers_and_escaped_punctuation() {
        let text = r#"{"z":1.2300e+41,"a":12345678901234567890123,"a":["雪 \"}[,:\\",{},[  ]], "nested":{"id":false}}"#;
        let pretty = format(text).unwrap();
        assert_eq!(
            pretty,
            r#"{
  "z": 1.2300e+41,
  "a": 12345678901234567890123,
  "a": [
    "雪 \"}[,:\\",
    {},
    []
  ],
  "nested": {
    "id": false
  }
}"#
        );
        serde_json::from_str::<&RawValue>(&pretty).unwrap();
    }

    #[test]
    fn handles_a_journal_prefix_and_falls_back_for_bad_or_excessive_data() {
        assert_eq!(
            format("Nov 14 10:00:00 svc[9]: [1, 2] ").unwrap(),
            "Nov 14 10:00:00 svc[9]:\n[\n  1,\n  2\n]"
        );
        for text in [
            "plain",
            "svc: {x: false}",
            "[1,]",
            "false",
            "{} trailing",
            "svc {\"x\": 2} error",
        ] {
            assert!(format(text).is_none());
        }
        assert!(format(&format!("{}0{}", "[".repeat(65), "]".repeat(65))).is_none());
        assert!(format(&format!("[{}0]", "0,".repeat(220_000))).is_none());
    }
}
