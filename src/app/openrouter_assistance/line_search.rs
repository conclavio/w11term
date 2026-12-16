//! Search the current local edit. Never keep an old result or rendered excerpt.
use super::{clip, display_safe, literal_search, passage};
use std::{collections::BTreeSet, fmt::Write, ops::Range};

const INTERVAL: usize = 256;
// A single occurrence shows a small window even when the analysis allows
// much more. Matching lines use the caller's actual remaining allowance.
const MAX_QUOTE: usize = 8 * 1024;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum Excerpt {
    #[default]
    Context,
    Line,
    Matches,
}

impl Excerpt {
    pub(super) const ALL: [Self; 3] = [Self::Context, Self::Line, Self::Matches];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Context => "With context",
            Self::Line => "Line only",
            Self::Matches => "Matching lines",
        }
    }
}

#[derive(Default)]
pub(super) struct Search {
    pub(super) mode: Excerpt,
    pub(super) last_lines: bool,
    query: String,
    error: Option<&'static str>,
    matches: Option<Matches>,
}

struct Matches {
    pattern: regex::Regex,
    // A two-MiB stream can have two million hits. Keep one offset per
    // interval, and locate a requested hit within that interval on demand.
    checkpoints: Vec<usize>,
    count: usize,
    at: usize,
    span: Range<usize>,
    line: usize,
}

pub(super) fn breaks(text: &str) -> usize {
    text.matches(['\r', '\n']).count() - text.matches("\r\n").count()
}

#[derive(Default)]
pub(super) struct Quote {
    pub(super) text: String,
    pub(super) rows: Vec<usize>,
    pub(super) skipped: bool,
    pub(super) limited: bool,
}

/// Walk from the selected end without retaining an index of every matching
/// line. A Windows editor may supply CRLF, lone CR, or a mix of endings.
fn matching_rows<'a>(
    mut text: &'a str,
    pattern: &'a regex::Regex,
    last: bool,
) -> impl Iterator<Item = (usize, &'a str)> {
    let mut number = if last { breaks(text) + 1 } else { 1 };
    std::iter::from_fn(move || {
        if last {
            while !text.is_empty() {
                let current = number;
                let row = if let Some(pos) = text.rfind(['\r', '\n']) {
                    let row = &text[pos + 1..];
                    let head = &text[..pos];
                    text = if text.as_bytes()[pos] == b'\n' {
                        head.strip_suffix('\r').unwrap_or(head)
                    } else {
                        head
                    };
                    number -= 1;
                    row
                } else {
                    std::mem::take(&mut text)
                };
                if !row.is_empty() && pattern.is_match(row) {
                    return Some((current, row));
                }
            }
            return None;
        }
        let hit = pattern.find(text).filter(|hit| !hit.is_empty())?;
        let gap = &text[..hit.start()];
        number += breaks(gap);
        let start = gap.rfind(['\r', '\n']).map_or(0, |p| p + 1);
        let end = text[hit.end()..]
            .find(['\r', '\n'])
            .map_or(text.len(), |p| hit.end() + p);
        let row = &text[start..end];
        text = &text[end..];
        Some((number, row))
    })
}

fn matching_lines(
    text: &str,
    pattern: &regex::Regex,
    covered: &BTreeSet<usize>,
    limit: usize,
    last: bool,
) -> Option<Quote> {
    let marker = if last {
        "[Earlier matching lines omitted]"
    } else {
        "[More matching lines omitted]"
    };
    let mut quote = Quote::default();
    for (number, row) in matching_rows(text, pattern, last) {
        if covered.contains(&number) {
            quote.skipped = true;
            continue;
        }
        // Do not reserve a marker until another uncovered row actually
        // exists. A last line can occupy the final byte of the allowance.
        let remaining = limit.saturating_sub(quote.text.len());
        if row.len() <= remaining {
            let safe = display_safe(row);
            let line = format!("{number}: {safe}\n");
            if line.len() <= remaining + 1 {
                quote.text.push_str(&line);
                quote.rows.push(number);
                continue;
            }
        }
        // Do not make a marker-only attachment. The single-hit modes
        // can still extract a small window on an oversized line.
        while quote.text.len() + marker.len() > limit {
            quote.rows.pop()?;
            quote.text.pop();
            quote
                .text
                .truncate(quote.text.rfind('\n').map_or(0, |n| n + 1));
        }
        if quote.rows.is_empty() {
            return None;
        }
        quote.limited = true;
        quote.text.push_str(marker);
        break;
    }
    if !quote.limited {
        quote.text.pop();
    }
    // Reverse only the bounded excerpt, including its omission marker.
    if last && !quote.rows.is_empty() {
        quote.rows.reverse();
        let mut ordered = String::with_capacity(quote.text.len());
        for line in quote.text.rsplit('\n') {
            if !ordered.is_empty() {
                ordered.push('\n');
            }
            ordered.push_str(line);
        }
        quote.text = ordered;
    }
    Some(quote)
}

impl Search {
    pub(super) fn offer_last_lines(&self, limited: bool) -> bool {
        self.mode == Excerpt::Matches && self.matches.is_some() && (limited || self.last_lines)
    }

    pub(super) fn set_last_lines(&mut self, last: bool) -> bool {
        if self.mode != Excerpt::Matches || self.last_lines == last {
            return false;
        }
        self.last_lines = last;
        true
    }

    pub(super) fn query(&self) -> &str {
        &self.query
    }

    pub(super) fn error(&self) -> Option<&'static str> {
        self.error
    }

    pub(super) fn position(&self) -> Option<(usize, usize)> {
        let hits = self.matches.as_ref()?;
        Some((hits.at + 1, hits.count))
    }

    fn begin(&mut self, query: String) -> Option<regex::Regex> {
        self.matches = None;
        self.error = None;
        self.query = clip(&query, 1024).to_owned();
        if query.is_empty() {
            return None;
        }
        if query.contains(['\r', '\n']) {
            self.error = Some("Search for text on one line");
            return None;
        }
        // Validate the full paste, never search just its clipped prefix.
        match literal_search(&query) {
            Ok(pattern) => Some(pattern),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    pub(super) fn update(&mut self, text: &str, query: String) {
        if let Some(pattern) = self.begin(query) {
            self.index(text, pattern);
        }
    }

    // Count hits in the active result only. A common single character can
    // appear millions of times in each of twelve captures.
    pub(super) fn across<'a>(
        &mut self,
        texts: impl Iterator<Item = &'a str>,
        query: String,
    ) -> Vec<usize> {
        let Some(pattern) = self.begin(query) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (i, text) in texts.enumerate() {
            if pattern.is_match(text) {
                if rows.is_empty() {
                    self.index(text, pattern.clone());
                }
                rows.push(i);
            }
        }
        rows
    }

    pub(super) fn enter(&mut self, text: &str, backwards: bool) {
        let Some(previous) = self.matches.take() else {
            return;
        };
        self.index(text, previous.pattern);
        if backwards {
            self.next(text, true);
        }
    }

    fn index(&mut self, text: &str, pattern: regex::Regex) {
        let mut iter = pattern.find_iter(text);
        let Some(first) = iter.next() else {
            return;
        };
        let mut count = 1usize;
        let mut checkpoints = vec![first.start()];
        for hit in iter {
            if count.is_multiple_of(INTERVAL) {
                checkpoints.push(hit.start());
            }
            count += 1;
        }
        self.matches = Some(Matches {
            pattern,
            checkpoints,
            count,
            at: 0,
            span: first.range(),
            line: 1 + breaks(&text[..first.start()]),
        });
    }

    pub(super) fn next(&mut self, text: &str, backwards: bool) {
        let Some(hits) = &mut self.matches else {
            return;
        };
        let at = if backwards {
            (hits.at + hits.count - 1) % hits.count
        } else {
            (hits.at + 1) % hits.count
        };
        let start = hits.checkpoints[at / INTERVAL];
        let Some(found) = text
            .get(start..)
            .and_then(|tail| hits.pattern.find_iter(tail).nth(at % INTERVAL))
        else {
            self.matches = None;
            return;
        };
        // Count only intervening hard breaks when stepping through many hits
        // near the end of a large file. A hit cannot straddle a CRLF.
        let old = hits.span.start;
        let new = start + found.start();
        let Some(between) = text.get(old.min(new)..old.max(new)) else {
            self.matches = None;
            return;
        };
        hits.line = if new >= old {
            hits.line + breaks(between)
        } else {
            hits.line.saturating_sub(breaks(between))
        };
        hits.at = at;
        hits.span = new..start + found.end();
    }

    #[cfg(test)]
    fn excerpt(&self, text: &str) -> Option<String> {
        self.quote(text, &BTreeSet::new(), MAX_QUOTE)
            .map(|q| q.text)
    }

    pub(super) fn matches_for(
        &self,
        text: &str,
        covered: &BTreeSet<usize>,
        allowance: usize,
    ) -> Option<Quote> {
        matching_lines(
            text,
            &self.matches.as_ref()?.pattern,
            covered,
            allowance,
            self.last_lines,
        )
    }

    pub(super) fn omission(&self) -> &'static str {
        if self.last_lines {
            "Earlier matching lines omitted"
        } else {
            "More matching lines omitted"
        }
    }

    pub(super) fn for_output(&self, text: &str, limit: usize) -> Option<Quote> {
        let quote = self.quote(text, &BTreeSet::new(), limit)?;
        (!quote.text.is_empty() && quote.text.len() <= limit).then_some(quote)
    }

    pub(super) fn quote(
        &self,
        text: &str,
        covered: &BTreeSet<usize>,
        allowance: usize,
    ) -> Option<Quote> {
        let hits = self.matches.as_ref()?;
        let matched = text.get(hits.span.clone())?;
        if hits.pattern.find(matched)?.as_str() != matched {
            return None;
        }
        if self.mode == Excerpt::Matches {
            return self.matches_for(text, covered, allowance);
        }
        // Never offer a context-only addition if the actual hit is covered.
        if covered.contains(&hits.line) {
            return Some(Quote {
                skipped: true,
                ..Default::default()
            });
        }
        // Apply display escaping after slicing. If controls expand the quote
        // beyond its limit, narrow both sides without cutting an escape or hit.
        let Range { start, end } = hits.span;
        for side in [1536, 768, 384, 192, 96, 0] {
            let left = text.ceil_char_boundary(start.saturating_sub(side));
            let right = text.floor_char_boundary(end + side);
            let normalize = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n");
            let mut window = normalize(&text[left..start]);
            let hit = window.len()..window.len() + matched.len();
            window.push_str(matched);
            window.push_str(&normalize(&text[end..right]));
            let lines = if self.mode == Excerpt::Line { 0 } else { 2 };
            let range = passage::bounds_with_context(&window, hit.clone(), lines)
                .unwrap_or(0..window.len());
            let first = hits
                .line
                .checked_sub(window[range.start..hit.start].matches('\n').count())?;
            let mut quote = Quote::default();
            if left > 0 || range.start > 0 {
                quote.text.push_str("[Earlier text omitted]\n");
            }
            let after = right < text.len() || !matches!(&window[range.end..], "" | "\n");
            for (index, row) in window[range].lines().enumerate() {
                let number = first + index;
                if covered.contains(&number) {
                    quote.skipped = true;
                    continue;
                }
                quote.rows.push(number);
                let _ = writeln!(quote.text, "{number}: {row}");
            }
            if after {
                quote.text.push_str("[Later text omitted]");
            } else {
                quote.text.pop();
            }
            quote.text = display_safe(&quote.text);
            if quote.text.len() <= MAX_QUOTE {
                return Some(quote);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_lines_preserve_order_mixed_endings_and_exact_byte_limits() {
        let mut search = Search::default();
        let text = "\r\nX\r\r\n\nx 雪\nx x\ry\r\nX end\r\n";
        search.update(text, "x".into());
        assert!(!search.set_last_lines(true));
        search.mode = Excerpt::Matches;
        assert!(search.set_last_lines(true));
        let expected = "2: X\n5: x 雪\n6: x x\n8: X end";
        let all = search.for_output(text, expected.len()).unwrap();
        assert_eq!(all.text, expected);
        assert_eq!(all.rows, [2, 5, 6, 8]);
        assert!(!all.limited);
        assert!(search.for_output(text, expected.len() - 1).is_none());
        let long = format!("x{}\nx middle\nx hidden\r\nx last", "a".repeat(200));
        search.update(&long, "x".into());
        let expected = "[Earlier matching lines omitted]\n2: x middle\n4: x last";
        let covered = BTreeSet::from([3]);
        let tail = search.matches_for(&long, &covered, expected.len()).unwrap();
        assert_eq!(tail.text, expected);
        assert_eq!(tail.rows, [2, 4]);
        assert!(tail.limited && tail.skipped);
        let less = search
            .matches_for(&long, &covered, expected.len() - 1)
            .unwrap();
        assert_eq!(less.rows, [4]);
        assert_eq!(less.text, "[Earlier matching lines omitted]\n4: x last");
    }

    #[test]
    fn literal_matches_wrap_in_both_directions_and_track_the_current_edit() {
        let mut search = Search::default();
        let text = "É.*\r\nmiddle\nÉabc\rhidden\nmiddle\r\né.*";
        search.update(text, "é.*".into());
        assert_eq!(search.query(), "é.*");
        assert_eq!(search.position(), Some((1, 2)));
        assert_eq!(
            search.excerpt(text).unwrap(),
            "1: É.*\n2: middle\n3: Éabc\n[Later text omitted]"
        );
        search.next(text, true);
        assert_eq!(search.position(), Some((2, 2)));
        assert_eq!(
            search.excerpt(text).unwrap(),
            "[Earlier text omitted]\n4: hidden\n5: middle\n6: é.*"
        );
        search.next(text, false);
        assert_eq!(search.position(), Some((1, 2)));
        assert!(search.excerpt("☀").is_none());
        let edited = "new text\né.* [redacted]\n";
        search.update(edited, search.query().to_owned());
        assert_eq!(search.position(), Some((1, 1)));
        assert_eq!(
            search.excerpt(edited).unwrap(),
            "1: new text\n2: é.* [redacted]"
        );
    }

    #[test]
    fn a_focus_in_the_middle_cannot_recover_an_omitted_command_or_private_tail() {
        let mut search = Search::default();
        let text = "Command · private\rstatus\r\nstdout\none\rtwo\rhit\nfour\r\nfive\r\nsecret";
        search.update(text, "HIT".into());
        assert_eq!(
            search.excerpt(text).unwrap(),
            "[Earlier text omitted]\n4: one\n5: two\n6: hit\n7: four\n8: five\n[Later text omitted]"
        );
    }

    #[test]
    fn line_only_keeps_the_current_line_and_correct_omission_markers() {
        let mut search = Search {
            mode: Excerpt::Line,
            ..Default::default()
        };
        let text = "雪 first\r\nprivate name\n雪 middle\rprivate command\r\n雪 last\n";
        search.update(text, "雪".into());
        assert_eq!(
            search.excerpt(text).unwrap(),
            "1: 雪 first\n[Later text omitted]"
        );
        search.next(text, false);
        assert_eq!(
            search.excerpt(text).unwrap(),
            "[Earlier text omitted]\n3: 雪 middle\n[Later text omitted]"
        );
        search.next(text, false);
        assert_eq!(
            search.excerpt(text).unwrap(),
            "[Earlier text omitted]\n5: 雪 last"
        );
        search.mode = Excerpt::Context;
        assert!(search.excerpt(text).unwrap().contains("4: private command"));
    }

    #[test]
    fn an_exact_fit_keeps_the_last_line_and_omissions_release_its_coverage() {
        let mut search = Search {
            mode: Excerpt::Matches,
            ..Default::default()
        };
        let single = format!("x{}", "a".repeat(8188));
        search.update(&single, "x".into());
        let quote = search.for_output(&single, 8192).unwrap();
        assert_eq!(quote.text.len(), 8192);
        assert!(!quote.limited);
        assert!(search.for_output(&single, 8191).is_none());
        let text = format!("x0\n{single}\nx1");
        search.update(&text, "x".into());
        let exact = "1: x0\n".len() + 8192;
        let prefix = text.strip_suffix("\nx1").unwrap();
        let quote = search.for_output(prefix, exact).unwrap();
        assert_eq!(quote.rows, [1, 2]);
        let shorter = search.for_output(&text, exact).unwrap();
        assert!(shorter.limited);
        assert_eq!(shorter.rows, [1]);
        assert_eq!(shorter.text, "1: x0\n[More matching lines omitted]");
    }

    #[test]
    fn collect_matching_lines_once_in_source_order_across_mixed_breaks() {
        let mut search = Search {
            mode: Excerpt::Matches,
            ..Default::default()
        };
        let text = "omit\r\nÉ é\rprivate\n\né 雪\r\n\r\nÉ\u{200b}";
        search.update(text, "é".into());
        let expected = "2: É é\n5: é 雪\n7: É\\u{200b}";
        assert_eq!(search.excerpt(text).as_deref(), Some(expected));
        search.next(text, true);
        assert_eq!(search.excerpt(text).as_deref(), Some(expected));
    }

    #[test]
    fn dense_and_oversized_matches_never_create_a_partial_or_empty_attachment() {
        let mut search = Search {
            mode: Excerpt::Matches,
            ..Default::default()
        };
        let dense = "雪雪\n".repeat(4000);
        search.update(&dense, "雪".into());
        let quote = search.excerpt(&dense).unwrap();
        assert!(quote.len() <= MAX_QUOTE);
        assert!(quote.starts_with("1: 雪雪\n2: 雪雪\n"));
        assert!(quote.ends_with(": 雪雪\n[More matching lines omitted]"));
        let long = "雪".repeat(MAX_QUOTE);
        search.update(&long, "雪".into());
        assert!(search.excerpt(&long).is_none());
        search.mode = Excerpt::Line;
        assert!(search.excerpt(&long).is_some());
    }

    #[test]
    fn empty_missing_invalid_or_oversized_queries_clear_the_previous_match() {
        let text = "雪".repeat(1024);
        let mut search = Search::default();
        for invalid in ["\n".to_owned(), text.clone()] {
            search.update(&text, "雪".into());
            assert!(search.position().is_some());
            search.update(&text, invalid);
            assert!(search.error().is_some());
            assert!(search.query().len() <= 1024);
            assert!(search.position().is_none() && search.excerpt(&text).is_none());
        }
        for empty in ["", "missing"] {
            search.update(&text, empty.into());
            search.next(&text, true);
            assert!(search.error().is_none());
            assert!(search.position().is_none() && search.excerpt(&text).is_none());
        }
    }

    #[test]
    fn dense_matches_use_sparse_offsets_and_keep_the_real_line_across_checkpoints() {
        let text = "x\r\n".repeat(2 * INTERVAL + 1);
        let mut search = Search::default();
        search.update(&text, "x".into());
        assert_eq!(search.matches.as_ref().unwrap().checkpoints.len(), 3);
        search.next(&text, true);
        assert_eq!(search.position(), Some((513, 513)));
        assert!(search.excerpt(&text).unwrap().ends_with("513: x"));
        search.next(&text, true);
        assert_eq!(search.position(), Some((512, 513)));
        assert!(search.excerpt(&text).unwrap().contains("510: x"));
        search.next(&text, false);
        assert_eq!(search.position(), Some((513, 513)));
    }

    #[test]
    fn large_multibyte_and_control_heavy_rows_preserve_whole_safe_matches() {
        let mut search = Search::default();
        let needle = "needle".repeat(160);
        for side in ["🦀".repeat(262_144), "\x01\u{202e}".repeat(2000)] {
            let text = format!("{side}{needle}{side}");
            search.update(&text, needle.clone());
            let quote = search.excerpt(&text).unwrap();
            assert!(quote.starts_with("[Earlier text omitted]\n1: "));
            assert!(quote.ends_with("\n[Later text omitted]"));
            assert!(quote.contains(&needle));
            assert!(!quote.contains(['\x01', '\u{202e}']));
            assert!(quote.len() <= MAX_QUOTE);
        }
    }
}
