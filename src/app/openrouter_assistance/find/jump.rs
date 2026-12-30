//! Take a Find occurrence into the normal conversation, including its code tools.
use super::*;
use std::{cell::Cell, rc::Rc};

pub(in super::super) struct ReplyJump {
    sequence: u64,
    turn_count: usize,
    revision: Arc<()>,
    phrase: String,
    scope: Scope,
    hit: Hit,
    turn: usize,
    byte: usize,
    anchor: ElementRef<Grid>,
    shown: Rc<Cell<bool>>,
}

// Find normalizes both CRLF and CR to LF. Only CRLF changes byte counts.
fn source_byte(text: &str, normalized: usize) -> Option<usize> {
    let mut byte = normalized;
    for (at, _) in text.match_indices("\r\n") {
        if at >= byte {
            break;
        }
        byte += 1;
    }
    (byte < text.len() && text.is_char_boundary(byte)).then_some(byte)
}

impl ReplyJump {
    pub(in super::super) fn position(&self) -> (usize, &ElementRef<Grid>) {
        (self.byte, &self.anchor)
    }

    pub(in super::super) fn plain(&self, text: &str) -> View {
        let mut start = 0;
        let pieces = file_drawer::markdown::text_pieces(text).map(|piece| {
            let offset = start;
            start += piece.len();
            let block = selectable_text(piece, "");
            let block = if (offset..start).contains(&self.byte) {
                Grid::new().element_ref(&self.anchor).children((block,))
            } else {
                block
            };
            KeyedView::new(offset, block)
        });
        StackPanel::new().keyed_children(pieces)
    }
}

impl PageState {
    pub(super) fn show_reply_match(&mut self, panel: &Panel, hit: Hit) -> bool {
        let Some((Part::Reply(number), text)) = self.fields().nth(hit.index()) else {
            return false;
        };
        let Some(byte) = source_byte(text, hit.span().start) else {
            return false;
        };
        let turn = number - 1;
        let anchor = ElementRef::default();
        self.cancel_earlier_jump();
        if number < self.turns.len() {
            // The history expander is mounted again even when it was open
            // before Find. Its child cannot scroll into view until layout.
            self.queue_earlier_match(anchor.clone());
        }
        // Rebuild only this answer. Normal replies need no extra controls
        // for navigation and keep their cached code actions.
        self.turns[turn].formatted.take();
        self.anchors.matched = Some(ReplyJump {
            sequence: self.sequence,
            // Keep only the query and destination. Release the results,
            // read-only Markdown and the old search input with the panel.
            turn_count: self.turns.len(),
            revision: panel.search.revision.clone(),
            phrase: panel.search.phrase.clone(),
            scope: panel.scope,
            hit,
            turn,
            byte,
            anchor,
            shown: Rc::default(),
        });
        true
    }

    fn previous_search(&self) -> Option<&ReplyJump> {
        self.anchors.matched.as_ref().filter(|jump| {
            self.conversation_visible()
                && jump.sequence == self.sequence
                && jump.turn_count == self.turns.len()
        })
    }

    pub(super) fn restore_reply_search(&mut self, revision: &Arc<()>) {
        let Some(previous) = self
            .previous_search()
            .filter(|jump| Arc::ptr_eq(&jump.revision, revision))
        else {
            return;
        };
        let mut panel = Box::new(Panel {
            scope: previous.scope,
            ..Default::default()
        });
        panel.refresh(self, previous.phrase.clone());
        let Some(at) = panel
            .search
            .hits
            .iter()
            .position(|hit| *hit == previous.hit)
        else {
            self.anchors.matched = None;
            return;
        };
        panel.search.at = at;
        self.sequence += 1;
        self.review = None;
        self.anchors.matched = None;
        self.cancel_earlier_jump();
        self.find = Some(panel);
    }

    pub(in super::super) fn back_to_search_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some(previous) = self.previous_search() else {
            return View::empty();
        };
        let revision = previous.revision.clone();
        let name = "Back to search results";
        title_tools::button(name)
            .on_click(ctx.callback(move |_| event(id, Action::BackToResults(revision.clone()))))
            .content(
                FontIcon::new()
                    .glyph("\u{e72b}")
                    .tooltip_with(title_tools::below(name)),
            )
    }

    pub(in super::super) fn reply_jump(&self, turn: usize) -> Option<&ReplyJump> {
        self.anchors
            .matched
            .as_ref()
            .filter(|jump| jump.turn == turn && jump.sequence == self.sequence && !jump.shown.get())
    }

    pub(in super::super) fn reveal_reply_match(&self, ctx: &mut ViewContext<TerminalApp>) {
        let Some(jump) = &self.anchors.matched else {
            return;
        };
        if jump.turn + 1 != self.turns.len()
            || !self.conversation_visible()
            || self.reply_jump(jump.turn).is_none()
        {
            return;
        }
        let target = jump.anchor.clone();
        let shown = jump.shown.clone();
        ctx.use_effect("reveal match in reply", target.clone(), move || {
            // Opening another tab and coming back must not repeat the jump.
            if !shown.replace(true) {
                let _ = target.request_bring_into_view();
            }
            None
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_offsets_keep_the_right_copy_after_mixed_line_endings() {
        let text = "雪\r\nrun\rrun\r\nrun";
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        for ((at, _), (original, _)) in normalized
            .match_indices("run")
            .zip(text.match_indices("run"))
        {
            assert_eq!(source_byte(text, at), Some(original));
        }
        assert_eq!(source_byte(text, 1), None);
        assert_eq!(source_byte(text, normalized.len()), None);
    }
}
