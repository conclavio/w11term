//! An armed watch sees completed terminal lines, not the raw SSH byte stream.
//! No query or captured output travels through the notification journal.
use super::{MAX_REGEX_LINE_BYTES, Search};
use crate::events::{Events, MatchWatch};
use regex::Regex;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use wezterm_term::{PrintedRun, Screen, Terminal};

enum Pattern {
    Literal {
        query: String,
        sensitive: bool,
        whole_word: bool,
    },
    Regex(Regex),
}

impl Search {
    pub(crate) fn toggle_watch(
        &self,
        terminal: &mut Terminal,
        events: &Events,
        expected: MatchWatch,
    ) {
        if expected.armed() {
            if events.toggle_match_watch(expected).is_some() {
                terminal.set_line_observer(None);
            }
            return;
        }
        if !self.open || self.query.is_empty() || self.error.is_some() {
            return;
        }
        let pattern = match &self.compiled {
            Some(pattern) => Pattern::Regex(pattern.clone()),
            None => Pattern::Literal {
                query: fold(&self.query, self.sensitive),
                sensitive: self.sensitive,
                whole_word: self.whole_word,
            },
        };
        let Some(armed) = events.toggle_match_watch(expected) else {
            return;
        };
        let events = events.clone();
        let mut scratch = Scratch::default();
        terminal.set_line_observer(Some(Box::new(move |screen, run| {
            let Some(location) = pattern.locate(screen, run, &mut scratch) else {
                return false;
            };
            events.matched_line(armed, location);
            true
        })));
    }
}

fn fold(value: &str, sensitive: bool) -> String {
    if sensitive {
        value.to_owned()
    } else {
        value.chars().flat_map(char::to_lowercase).collect()
    }
}

/// The inbox keeps only a position and a change detector. A stable row
/// number alone can refer to different content after a redraw or reflow.
#[derive(Clone, Copy, Debug)]
pub struct MatchLocation {
    epoch: u64,
    first: isize,
    last: isize,
    signature: u64,
}

impl MatchLocation {
    fn signature(screen: &Screen, rows: Range<usize>) -> Option<u64> {
        let mut hash = DefaultHasher::new();
        let mut bytes = 0;
        for line in screen.physical_lines().take(rows.end).skip(rows.start) {
            // Two rewrites can share a sequence number in one SSH packet.
            line.current_seqno().hash(&mut hash);
            for cell in line.visible_cells() {
                let value = super::visible_text(&cell);
                bytes += value.len();
                if bytes > MAX_REGEX_LINE_BYTES {
                    return None;
                }
                cell.cell_index().hash(&mut hash);
                value.hash(&mut hash);
            }
        }
        Some(hash.finish())
    }

    pub(crate) fn offset(self, terminal: &Terminal, current: usize) -> Option<usize> {
        let screen = terminal.screen();
        if terminal.is_alt_screen_active()
            || terminal.synchronized_output()
            || self.epoch != screen.row_epoch()
        {
            return None;
        }
        let first = screen.stable_row_to_phys(self.first)?;
        let last = screen.stable_row_to_phys(self.last)?;
        if Self::signature(screen, first..last + 1)? != self.signature {
            return None;
        }
        let live = screen.phys_row(0);
        let top = live.saturating_sub(current);
        if (top..top + screen.physical_rows).contains(&first) && last < top + screen.physical_rows {
            return Some(current);
        }
        Some(live.saturating_sub(first))
    }
}

#[derive(Default)]
struct Scratch {
    text: String,
    row_ends: Vec<usize>,
}

impl Pattern {
    fn locate(
        &self,
        screen: &Screen,
        run: PrintedRun,
        scratch: &mut Scratch,
    ) -> Option<MatchLocation> {
        let last = screen.stable_row_to_phys(run.last)?;
        let first = screen.stable_row_to_phys(run.first)?;
        // Anchor regular expressions against the whole logical line. Avoid
        // walking the scrollback or matching a truncated overlong prefix.
        let mut start = last;
        for line in screen
            .physical_lines()
            .rev()
            .skip(screen.scrollback_rows() - last)
        {
            if !line.last_cell_was_wrapped() {
                break;
            }
            start -= 1;
            if last - start >= MAX_REGEX_LINE_BYTES {
                return None;
            }
        }
        let Scratch { text, row_ends } = scratch;
        text.clear();
        row_ends.clear();
        let mut fresh = None;
        let mut end = 0;
        let mut bytes = 0;
        for (row, line) in screen
            .physical_lines()
            .enumerate()
            .take(last + 1)
            .skip(start)
        {
            for cell in line.visible_cells() {
                let value = super::visible_text(&cell);
                bytes += value.len();
                if bytes > MAX_REGEX_LINE_BYTES {
                    return None;
                }
                let before = text.len();
                if matches!(
                    self,
                    Self::Literal {
                        sensitive: false,
                        ..
                    }
                ) {
                    text.extend(value.chars().flat_map(char::to_lowercase));
                } else {
                    text.push_str(value);
                }
                let col = cell.cell_index();
                if (row > first || (row == first && col + cell.width() > run.start))
                    && (row < last || col < run.end)
                    && before != text.len()
                {
                    fresh.get_or_insert(before);
                    end = text.len();
                }
            }
            row_ends.push(text.len());
        }
        let fresh = fresh?;
        // A newline alone, or appending unrelated text after an old match,
        // must never alert. A match can straddle the moment of arming.
        let hit = match self {
            Self::Regex(pattern) => pattern
                .find_iter(text)
                .find(|m| !m.is_empty() && m.start() < end && m.end() > fresh)?
                .range(),
            Self::Literal {
                query, whole_word, ..
            } => {
                let mut from = text.ceil_char_boundary(fresh.saturating_sub(query.len() - 1));
                loop {
                    let index = from + text[from..].find(query)?;
                    if index >= end {
                        return None;
                    }
                    let after = index + query.len();
                    if !whole_word
                        || (!text[..index]
                            .chars()
                            .next_back()
                            .is_some_and(regex_syntax::is_word_character)
                            && !text[after..]
                                .chars()
                                .next()
                                .is_some_and(regex_syntax::is_word_character))
                    {
                        break index..after;
                    }
                    from = text.ceil_char_boundary(index + 1);
                }
            }
        };
        let first = start + row_ends.partition_point(|&end| end <= hit.start);
        let last = start + row_ends.partition_point(|&end| end < hit.end);
        Some(MatchLocation {
            epoch: run.row_epoch,
            first: screen.phys_to_stable_row_index(first),
            last: screen.phys_to_stable_row_index(last),
            signature: MatchLocation::signature(screen, first..last + 1)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wezterm_term::TerminalSize;

    fn fixture() -> (Terminal, Events, Search) {
        let (writer, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = crate::terminal::create(
            TerminalSize {
                cols: 12,
                rows: 4,
                ..Default::default()
            },
            writer,
        );
        let events = Events::default();
        events.command_stream(Some(7));
        (terminal, events, Search::default())
    }

    #[test]
    fn watches_ignore_concealed_output_and_still_match_visible_text() {
        for regex in [false, true] {
            let (mut term, events, mut search) = fixture();
            search.configure_with_mode("hidden".into(), false, regex, &term, 0);
            search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
            term.advance_bytes(b"\x1b[8mhidden\x1b[28m\r\nhid\x1b[8mx\x1b[28mden\r\n");
            assert!(events.match_watch().unwrap().armed());
            term.advance_bytes(b"hidden\r\n");
            assert!(!events.match_watch().unwrap().armed());
        }
    }

    #[test]
    fn line_watch_honors_whole_words_for_both_search_modes() {
        for regex in [false, true] {
            let (mut term, events, mut search) = fixture();
            search.configure_with_options(
                "error".into(),
                crate::search::SearchOptions {
                    regex,
                    whole_word: true,
                    sensitive: false,
                },
                &term,
                0,
            );
            search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
            term.advance_bytes(b"errors error_count\r\n");
            assert!(events.match_watch().unwrap().armed());
            term.advance_bytes(b"errors ERROR!\r\n");
            assert!(!events.match_watch().unwrap().armed());
            assert_eq!(events.since(0).events.len(), 1);
        }
    }

    #[test]
    fn alert_returns_to_the_matched_wrap_without_serializing_a_location() {
        let (mut term, events, mut search) = fixture();
        let inbox = crate::events::Inbox::new(|| {});
        events.connect_inbox(42, "test", &inbox);
        search.configure("target".into(), false, &term, 0);
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        term.advance_bytes(b"abcdefghijklTARGET is a long match\r\n");
        let event = events.since(0).events.remove(0);
        let public = serde_json::to_value(&event).unwrap();
        assert!(public.get("matched_line").is_none());
        assert!(inbox.read_pane_notice(17, event.sequence).is_none());
        let notice = inbox.read_pane_notice(42, event.sequence).unwrap();
        let (generation, location) = notice.matched_line.unwrap();
        assert_eq!(generation, 7);
        assert!(!notice.unread);
        assert_eq!(location.first, 1);
        assert_eq!(location.offset(&term, 0), Some(0));
        term.advance_bytes(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n");
        let offset = term.screen().phys_row(0) - 1;
        assert!(offset > 0);
        assert_eq!(location.offset(&term, 0), Some(offset));
        assert_eq!(location.offset(&term, offset + 1), Some(offset + 1));
        term.advance_bytes(b"\x1b[3J");
        assert_eq!(location.offset(&term, 0), None);
    }

    #[test]
    fn a_rewrite_in_the_same_packet_invalidates_the_location() {
        let (mut term, events, mut search) = fixture();
        let inbox = crate::events::Inbox::new(|| {});
        events.connect_inbox(42, "test", &inbox);
        search.configure("abc".into(), true, &term, 0);
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        term.advance_bytes(b"abc\r\n\x1b[Hxyz");
        let (_, location) = inbox.rows()[0].matched_line.unwrap();
        assert_eq!(location.offset(&term, 0), None);
    }

    #[test]
    fn matches_completed_rendered_text_across_styles_packets_and_wraps_only_once() {
        let (mut term, events, mut search) = fixture();
        search.configure_with_mode("^build [0-9]+ 雪 ready$".into(), false, true, &term, 0);
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        search.open = false;
        term.advance_bytes(b"\x1b]0;build 12 ready\x07BUILD \x1b[31m1");
        term.advance_bytes("2 雪\x1b[0m ready\r".as_bytes());
        assert!(events.since(0).events.is_empty());
        term.advance_bytes(b"\n");
        term.advance_bytes("build 12 雪 ready\r\n".as_bytes());
        let batch = events.since(0);
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.events[0].kind, "pane-match");
        assert_eq!(batch.events[0].data, serde_json::json!({"connection": 7}));
        assert!(!events.match_watch().unwrap().armed());
    }

    #[test]
    fn excludes_old_matches_hidden_sequences_and_overwritten_progress() {
        let (mut term, events, mut search) = fixture();
        term.advance_bytes(b"OK");
        search.configure("OK".into(), true, &term, 0);
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        term.advance_bytes(b"!\r\n\x1b]0;OK\x07\r\nok\r\nOK\rNO\r\n");
        assert!(events.match_watch().unwrap().armed());
        term.advance_bytes(b"O");
        term.advance_bytes(b"K\x1bE");
        assert!(!events.match_watch().unwrap().armed());
    }

    #[test]
    fn cancellation_bad_queries_and_reconnect_cannot_leak_a_match() {
        let (mut term, events, mut search) = fixture();
        let idle = events.match_watch().unwrap();
        search.configure_with_mode("[".into(), false, true, &term, 0);
        search.toggle_watch(&mut term, &events, idle);
        assert_eq!(events.match_watch(), Some(idle));
        search.configure("[warn]".into(), false, &term, 0);
        search.toggle_watch(&mut term, &events, idle);
        let armed = events.match_watch().unwrap();
        search.toggle_watch(&mut term, &events, armed);
        search.toggle_watch(&mut term, &events, idle);
        term.advance_bytes(b"[WARN]\r\n");
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        events.command_stream(Some(8));
        term.advance_bytes(b"[WARN]\r\n");
        assert!(events.since(0).events.is_empty());
        search.toggle_watch(&mut term, &events, events.match_watch().unwrap());
        term.advance_bytes(b"[WARN]\r\n");
        assert_eq!(events.since(0).events.len(), 1);
    }
}
