use super::{Arc, Match, Search, Terminal, panes::hit_rows, visible_text};

const MAX_COPY_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MatchText {
    Complete(Arc<str>),
    TooLong,
}

impl Search {
    // Materialize only the selected match, once per scan or navigation.
    // UI clicks never have to reread a possibly different terminal value.
    pub(super) fn capture_match_text(&mut self, term: &Terminal) {
        self.matched_text = self
            .selected
            .and_then(|i| self.matches.get(i))
            .and_then(|hit| extract(term, hit));
    }

    pub(super) fn current_match_text(&self, term: &Terminal) -> Option<MatchText> {
        let text = self.matched_text.as_ref()?;
        if term.synchronized_output() {
            return None;
        }
        if term.current_seqno() != self.match_seqno {
            let hit = self.matches.get(self.selected?)?;
            if hit_rows(term, hit)?.any(|line| line.current_seqno() > self.match_seqno) {
                return None;
            }
        }
        Some(text.clone())
    }
}

fn extract(term: &Terminal, hit: &Match) -> Option<MatchText> {
    let mut text = String::new();
    for (line, (start, right)) in hit_rows(term, hit)?.zip(&hit.spans) {
        for cell in line.visible_cells() {
            if cell.cell_index() >= *right {
                break;
            }
            if cell.cell_index() < start.col {
                continue;
            }
            let value = visible_text(&cell);
            if value.len() > MAX_COPY_BYTES - text.len() {
                return Some(MatchText::TooLong);
            }
            text.push_str(value);
        }
    }
    (!text.is_empty()).then(|| MatchText::Complete(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::create;
    use tokio::sync::mpsc;
    use wezterm_term::TerminalSize;

    fn terminal() -> Terminal {
        let (tx, _) = mpsc::unbounded_channel();
        create(
            TerminalSize {
                cols: 8,
                rows: 3,
                ..Default::default()
            },
            tx,
        )
    }

    fn copied(search: &Search, term: &Terminal) -> Option<Arc<str>> {
        let MatchText::Complete(text) = search.current_match_text(term)? else {
            return None;
        };
        Some(text)
    }

    #[test]
    fn regex_and_literals_copy_the_original_spelling_and_omit_soft_wraps() {
        let mut term = terminal();
        term.advance_bytes("x: DéPLOY-雪-017!\r\n  déploy-雪-123!\r\nend");
        let mut search = Search::default();
        search.configure_with_mode("déploy-雪-[0-9]+".into(), false, true, &term, 4);
        assert_eq!(copied(&search, &term).as_deref(), Some("DéPLOY-雪-017"));
        search.navigate(1, &term, 0);
        assert_eq!(copied(&search, &term).as_deref(), Some("déploy-雪-123"));
        search.configure("DÉPLOY-雪-017".into(), false, &term, 0);
        assert_eq!(copied(&search, &term).as_deref(), Some("DéPLOY-雪-017"));
        search.configure("not here".into(), false, &term, 0);
        assert!(copied(&search, &term).is_none());
    }

    #[test]
    fn copy_masks_concealed_text_and_drops_an_overwritten_hit_before_rescan() {
        let mut term = terminal();
        term.advance_bytes("a\x1b[8mhidden\x1b[28mz");
        let mut search = Search::default();
        search.configure_with_mode("a +z".into(), true, true, &term, 0);
        assert_eq!(copied(&search, &term).as_deref(), Some("a      z"));
        term.advance_bytes("\rX");
        assert!(copied(&search, &term).is_none());
        search.refresh(&term, 0);
        assert!(copied(&search, &term).is_none());
    }

    #[test]
    fn a_single_large_grapheme_never_copies_a_prefix() {
        let mut term = terminal();
        term.advance_bytes(format!("a{}", "\u{301}".repeat(MAX_COPY_BYTES / 2)));
        let mut search = Search::default();
        search.configure("a".into(), true, &term, 0);
        assert_eq!(search.current_match_text(&term), Some(MatchText::TooLong));
    }
}
