//! Search transcript bodies only on request. Keep snippets local to the
//! open library and never add them to a resumed conversation.
use super::{Entry, Query, Transcript, approval_text_preview};

#[derive(Default)]
pub(in crate::app::openrouter_assistance) struct Search {
    pub text: String,
    pub inside: bool,
    // The library can hold 8 MiB. Scan at most once per edit, never on redraw.
    matches: std::collections::BTreeMap<u64, (usize, String)>,
    pub error: Option<&'static str>,
}

impl Search {
    pub fn matching_turn(&self, id: u64) -> Option<usize> {
        self.matches.get(&id).map(|(index, _)| *index)
    }

    pub fn refresh(&mut self, entries: &[Entry]) {
        self.matches.clear();
        self.error = None;
        if !self.inside || self.text.trim().is_empty() {
            return;
        }
        let needle = self.text.trim();
        if needle.len() > 1024 {
            self.error = Some("Limit the search phrase to 1 KiB");
            return;
        }
        let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(needle))
            .case_insensitive(true)
            .build()
        else {
            self.error = Some("Use a shorter search phrase");
            return;
        };
        for item in entries {
            if let Some(snippet) = excerpt(&item.transcript, &pattern) {
                self.matches.insert(item.id, snippet);
            }
        }
    }

    pub fn rows<'a>(&'a self, entries: &'a [Entry]) -> Vec<(&'a Entry, Option<&'a str>)> {
        if self.inside {
            if self.text.trim().is_empty() {
                return entries.iter().map(|entry| (entry, None)).collect();
            }
            return entries
                .iter()
                .filter_map(|entry| {
                    self.matches
                        .get(&entry.id)
                        .map(|(_, text)| (entry, Some(text.as_str())))
                })
                .collect();
        }
        let query = Query::names_and_details(&self.text);
        let mut rows: Vec<_> = entries
            .iter()
            .filter_map(|item| {
                let fields = std::iter::once((item.title.as_str(), true)).chain(
                    item.transcript.turns.iter().flat_map(|turn| {
                        [
                            (turn.question.as_str(), false),
                            (turn.reply.model.as_deref().unwrap_or_default(), true),
                        ]
                    }),
                );
                query.rank_text_fields(fields).map(|rank| (rank, item))
            })
            .collect();
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter().map(|(_, entry)| (entry, None)).collect()
    }
}

fn excerpt(transcript: &Transcript, pattern: &regex::Regex) -> Option<(usize, String)> {
    for (index, turn) in transcript.turns.iter().enumerate().rev() {
        for (label, text) in [
            ("Reply", turn.reply.text.as_str()),
            ("Question", turn.question.as_str()),
            ("Attachment", turn.attachment.as_deref().unwrap_or_default()),
        ] {
            if let Some(snippet) = snippet(text, pattern) {
                return Some((index, format!("{label} {} · {snippet}", index + 1)));
            }
        }
    }
    snippet(&transcript.evidence, pattern).map(|s| (0, format!("Original input · {s}")))
}

fn snippet(text: &str, pattern: &regex::Regex) -> Option<String> {
    let start = pattern.find(text)?.start();
    let line = text[..start].rsplit(['\r', '\n']).next()?;
    let offset = line.char_indices().rev().nth(23).map_or(0, |(i, _)| i);
    let prefix = &line[offset..];
    let rest = text[start..].split(['\r', '\n']).next()?;
    let ellipsis = if offset == 0 { "" } else { "…" };
    // Reserve space for the match even if every prefix character needs escaping.
    Some(format!(
        "{ellipsis}{}{}",
        approval_text_preview(prefix, 36),
        approval_text_preview(rest, 100)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::openrouter_assistance::{Reply, Task};
    use w11term::openrouter::saved::Exchange;

    fn entry() -> Entry {
        let turn = || Exchange {
            question: "Which thread?".into(),
            attachment: None,
            reply: Reply {
                model: Some("fixture/model".into()),
                text: "Earlier disk [busy]".into(),
                truncated: false,
                usage: None,
            },
        };
        let mut turns = vec![turn()];
        let mut turn = turn();
        turn.question = "What next?".into();
        turn.attachment = Some(w11term::openrouter::Attachment::Command(
            "[redacted] output only".into(),
        ));
        turn.reply.text = "disk [busy] now".into();
        turns.push(turn);
        Entry {
            id: 1,
            title: "Machine one".into(),
            saved_at: 0,
            transcript: Transcript {
                task: Task::Viewport,
                evidence: "load average".into(),
                turns,
            },
        }
    }

    #[test]
    fn transcript_search_is_opt_in_literal_and_prefers_the_latest_match() {
        let items = [entry()];
        let mut search = Search {
            text: "[BUSY]".into(),
            ..Default::default()
        };
        search.refresh(&items);
        assert!(search.rows(&items).is_empty());
        search.inside = true;
        for (query, expected) in [
            ("[BUSY]", "Reply 2 · disk [busy] now"),
            ("load", "Original input · load average"),
            ("redacted", "Attachment 2 · [redacted] output only"),
            ("thread", "Question 1 · Which thread?"),
            ("earlier", "Reply 1 · Earlier disk [busy]"),
        ] {
            search.text = query.into();
            search.refresh(&items);
            assert_eq!(search.rows(&items)[0].1, Some(expected));
        }
        search.text = ".*".into();
        search.refresh(&items);
        assert!(search.rows(&items).is_empty());
        search.text = "a".repeat(1025);
        search.refresh(&items);
        assert!(search.error.is_some() && search.rows(&items).is_empty());
        search.text = "^mach".into();
        search.inside = false;
        search.refresh(&items);
        assert_eq!(search.rows(&items)[0].1, None);
        assert!(search.error.is_none() && search.matches.is_empty());
    }

    #[test]
    fn preview_positions_track_the_match_and_stay_on_the_selected_copy() {
        use super::super::preview::Position;
        let items = [entry()];
        let mut search = Search::default();
        let last = Position::start(&items[0], &search).unwrap();
        assert_eq!(last.index, 1);
        assert!(last.step(&items, true).is_none());
        search.inside = true;
        for query in ["load", "thread", "earlier"] {
            search.text = query.into();
            search.refresh(&items);
            let first = Position::start(&items[0], &search).unwrap();
            assert_eq!(first.index, 0);
            assert!(first.step(&items, false).is_none());
            assert!(first.step(&[], true).is_none());
            assert!(first.step(&items, true) == Some(last));
            assert!(last.step(&items, false) == Some(first));
        }
    }

    #[test]
    fn snippets_stay_on_one_line_escape_controls_and_keep_the_match_in_view() {
        let source = format!(
            "private\n{}\u{202e}needle{}\r\nprivate",
            "雪".repeat(400),
            "x".repeat(200)
        );
        let result = snippet(&source, &regex::Regex::new("needle").unwrap()).unwrap();
        assert!(result.starts_with('…') && result.ends_with('…'));
        assert!(result.contains(r"\u{202e}needle"));
        assert!(!result.contains("private") && !result.contains('\u{202e}'));
        assert!(result.chars().count() < 140);
    }
}
