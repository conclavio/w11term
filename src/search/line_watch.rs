//! An armed watch sees completed terminal lines, not the raw SSH byte stream.
//! No query or captured output travels through the notification journal.
use super::{MAX_REGEX_LINE_BYTES, Search};
use crate::events::{Events, MatchWatch};
use regex::Regex;
use wezterm_term::{PrintedRun, Screen, Terminal};

enum Pattern {
    Literal(String, bool),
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
            None => Pattern::Literal(fold(&self.query, self.sensitive), self.sensitive),
        };
        let Some(armed) = events.toggle_match_watch(expected) else {
            return;
        };
        let events = events.clone();
        let mut text = String::new();
        terminal.set_line_observer(Some(Box::new(move |screen, run| {
            if !pattern.matches(screen, run, &mut text) {
                return false;
            }
            events.matched_line(armed);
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

impl Pattern {
    fn matches(&self, screen: &Screen, run: PrintedRun, text: &mut String) -> bool {
        let Some(last) = screen.stable_row_to_phys(run.last) else {
            return false;
        };
        let Some(first) = screen.stable_row_to_phys(run.first) else {
            return false;
        };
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
                return false;
            }
        }
        text.clear();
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
                let value = cell.str();
                bytes += value.len();
                if bytes > MAX_REGEX_LINE_BYTES {
                    return false;
                }
                let before = text.len();
                if matches!(self, Self::Literal(_, false)) {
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
        }
        let Some(fresh) = fresh else { return false };
        // A newline alone, or appending unrelated text after an old match,
        // must never alert. A match can straddle the moment of arming.
        match self {
            Self::Regex(pattern) => pattern
                .find_iter(text)
                .any(|m| !m.is_empty() && m.start() < end && m.end() > fresh),
            Self::Literal(query, _) => {
                let from = text.ceil_char_boundary(fresh.saturating_sub(query.len() - 1));
                text[from..]
                    .find(query)
                    .is_some_and(|index| from + index < end)
            }
        }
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
