//! Select a bounded portion of a WebUI message without changing the search source.
use super::*;
use std::ops::Range;

// Take up to two neighboring lines per side. An unbroken log line can
// exceed the entire request budget, so also limit each side in bytes.
pub(super) fn bounds(text: &str, hit: Range<usize>) -> Option<Range<usize>> {
    const SIDE: usize = 1536;
    let left = text.ceil_char_boundary(hit.start.saturating_sub(SIDE));
    let right = text.floor_char_boundary(hit.end + SIDE);
    let start = text[left..hit.start]
        .rmatch_indices('\n')
        .nth(2)
        .map_or(left, |(i, _)| left + i + 1);
    let end = text[hit.end..right]
        .match_indices('\n')
        .nth(2)
        .map_or(right, |(i, _)| hit.end + i);
    (start != 0 || !matches!(&text[end..], "" | "\n")).then_some(start..end)
}

fn around(text: &str, hit: Range<usize>) -> Option<String> {
    let Range { start, end } = bounds(text, hit)?;
    let before = start != 0;
    let after = !matches!(&text[end..], "" | "\n");
    let first = text[..start].matches('\n').count() + 1;
    let last = first
        + text[start..end]
            .trim_end_matches('\n')
            .matches('\n')
            .count();
    let mut body = if first == last {
        format!("[Excerpt from line {first}]\n")
    } else {
        format!("[Excerpt from lines {first}–{last}]\n")
    };
    if before {
        body.push_str("[Earlier text omitted]\n");
    }
    body.push_str(&text[start..end]);
    if after {
        body.push_str("\n[Later text omitted]");
    }
    Some(body)
}

impl Reader {
    pub(super) fn quote_hit(&mut self, index: usize, span: Range<usize>) {
        let Some(body) = around(&self.messages[index].text, span) else {
            return;
        };
        self.messages[index].quote = Quote::Excerpt(body);
        let prior = self.messages[..index]
            .iter()
            .filter(|m| m.included())
            .count();
        self.review_page = Some(prior / Self::PER_PAGE);
        self.ticket = Arc::new(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_preserves_original_rows_and_identifies_both_omissions() {
        let text = "skip\none\ntwo\nmatch\nfour\nfive\nhidden";
        let i = text.find("match").unwrap();
        assert_eq!(
            around(text, i..i + 5).unwrap(),
            "[Excerpt from lines 2–6]\n[Earlier text omitted]\none\ntwo\nmatch\nfour\nfive\n[Later text omitted]"
        );
        assert!(around("one\ntwo\nthree\n", 0..3).is_none());
        assert!(
            around("one\ntwo\nthree\nfour", 0..3)
                .unwrap()
                .starts_with("[Excerpt from lines 1–3]\none")
        );
    }

    #[test]
    fn long_multibyte_rows_keep_the_entire_match_and_fit_the_quote() {
        let needle = "İ".repeat(512);
        let text = format!("{}{}{}", "🦀".repeat(7000), needle, "雪".repeat(7000));
        let start = text.find(&needle).unwrap();
        let body = around(&text, start..start + needle.len()).unwrap();
        assert!(body.contains(&needle));
        assert!(body.starts_with("[Excerpt from line 1]\n[Earlier text omitted]\n"));
        assert!(body.ends_with("[Later text omitted]"));
        assert!(body.len() < openrouter::MAX_INPUT);
    }
}
