//! Identify explicit correlation fields in the visible part of a log entry.
//! A click looks up the span again before searching the local snapshot.
use super::*;
use std::sync::LazyLock;

// Leave long or partially displayed values as selectable plain text. Read a
// small margin on both sides to check field and value boundaries across parts.
const MAX_LINKS: usize = 24;
const MARGIN: usize = 256;

fn identifiers(text: &str, part: Range<usize>) -> Vec<Range<usize>> {
    static FIELD: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r#"(?i-u)(?:^|[\s,{;(])(?P<key_quote>["']?)"#,
            r#"(?:x[-_.])?(?:request|trace|span|correlation|transaction)[_.-]?id"#,
            r#"(?P<key_end>["']?)[ \t]*[:=][ \t]*(?P<quote>["']?)"#,
            r#"(?P<id>[a-z0-9][a-z0-9_.-]*)"#
        ))
        .unwrap()
    });
    let start = text.ceil_char_boundary(part.start.saturating_sub(MARGIN));
    let end = text.floor_char_boundary((part.end + MARGIN).min(text.len()));
    FIELD
        .captures_iter(&text[start..end])
        .filter_map(|capture| {
            let value = capture.name("id")?;
            let range = start + value.start()..start + value.end();
            if range.start < part.start
                || range.end > part.end
                || !(4..=128).contains(&range.len())
                || capture["key_quote"] != capture["key_end"]
                || !value.as_str().as_bytes().last()?.is_ascii_alphanumeric()
            {
                return None;
            }
            let after = text[range.end..].strip_prefix(&capture["quote"])?;
            if let Some(next) = after.chars().next()
                && !next.is_whitespace()
                && !",;})]".contains(next)
            {
                return None;
            }
            Some(range)
        })
        .take(MAX_LINKS)
        .collect()
}

impl Content {
    pub(super) fn ids(&self) -> Vec<Range<usize>> {
        let layout = self.layout();
        let part = layout.parts[layout.current].clone();
        let mut ids = identifiers(&self.text, part);
        // Keep the local search highlight readable when it overlaps an ID.
        if let Some(hit) = &layout.hit {
            ids.retain(|range| range.end <= hit.start || range.start >= hit.end);
        }
        ids
    }
}

impl Entry {
    pub(in super::super) fn related_id(&self, offset: usize) -> Option<Query> {
        let content = self.content();
        let token = content
            .ids()
            .into_iter()
            .find(|range| range.start == offset)?;
        Some(Query {
            text: content.text[token].to_owned(),
            regex: false,
            match_case: true,
            whole_word: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_bounded_correlation_values_are_actions() {
        let text = r#"evt {"request_id": "Req-123.a", "nested":{"traceId":"abcd9876"}}
x-correlation-id=Rz_28; span.id:'span-293' transaction_id=98217"#;
        let values = identifiers(text, 0..text.len())
            .into_iter()
            .map(|range| &text[range])
            .collect::<Vec<_>>();
        assert_eq!(
            values,
            ["Req-123.a", "abcd9876", "Rz_28", "span-293", "98217"]
        );
        for text in [
            r#"{"id":"data","session_id":"secure","traceId":"bad/code"}"#,
            "path=/a/traceid=foo123 other_request_id=abcd id=123456",
            "request_id=bad@host trace_id=https://example.invalid",
            "traceid='mismatch\" request_id=123",
            r#"{"traceId":"abc\"def"}"#,
            &format!("request_id={}!", "x".repeat(129)),
        ] {
            assert!(identifiers(text, 0..text.len()).is_empty(), "{text}");
        }
        let many = " requestId=abcdef".repeat(MAX_LINKS + 1);
        assert_eq!(identifiers(&many, 0..many.len()).len(), MAX_LINKS);
    }

    #[test]
    fn a_field_can_start_in_the_previous_part_but_clipped_values_stay_plain() {
        let text = "前置 request_id=server.123";
        let start = text.find("server").unwrap();
        let ids = identifiers(text, start..text.len());
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0], start..text.len());
        assert!(identifiers(text, start + 1..text.len()).is_empty());
        assert!(identifiers(text, 0..text.len() - 1).is_empty());
        let entry = Entry::new(1, text.into(), None);
        assert!(entry.related_id(start + 1).is_none());
        let query = entry.related_id(start).unwrap();
        assert_eq!(query.text, "server.123");
        assert!(query.match_case && !query.regex);
        assert!(!query.compile().unwrap().is_match("serverX123"));
    }
}
