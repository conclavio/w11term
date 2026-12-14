use super::*;

/// A palette choice is bound to both captures. Re-opening the palette can
/// discover a new pair, but a queued action must never switch to a new run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunComparison {
    origin: clipboard_paste::Origin,
    selected: CommandLink,
    previous: u64,
    successful: bool,
}

pub(super) fn previous_id(frame: &Snapshot, link: CommandLink, successful: bool) -> Option<u64> {
    frame
        .previous_command_run(link, successful)
        .filter(|entry| entry.output.is_ok())
        .map(|entry| entry.id)
}

impl RunComparison {
    pub(in crate::app) fn label(self) -> &'static str {
        if self.successful {
            "Compare command in view with previous successful run"
        } else {
            "Compare command in view with previous run"
        }
    }

    pub(in crate::app) fn choices(
        origin: clipboard_paste::Origin,
        frame: &Snapshot,
    ) -> impl Iterator<Item = Self> {
        let selected = frame.command_in_view().filter(|link| {
            link.generation == origin.connection
                && frame
                    .command_for_link(*link)
                    .is_some_and(|e| e.output.is_ok())
        });
        let previous = selected.and_then(|link| previous_id(frame, link, false));
        let success = selected.and_then(|link| previous_id(frame, link, true));
        [
            (false, previous),
            (true, success.filter(|id| Some(*id) != previous)),
        ]
        .into_iter()
        .filter_map(move |(successful, id)| {
            Some(Self {
                origin,
                selected: selected?,
                previous: id?,
                successful,
            })
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn compare_run_in_view(
        &mut self,
        target: RunComparison,
        ctx: &ComponentContext<Self>,
    ) {
        let pane = target.origin.pane;
        if self.paste_origin() != Some(target.origin)
            || !self.can_open_window_dialog()
            || !self.history_frame(pane).is_some_and(|frame| {
                RunComparison::choices(target.origin, &frame).any(|choice| choice == target)
            })
        {
            self.export.status = Some(
                "The command in view or its earlier run changed. Choose the comparison again."
                    .into(),
            );
            return;
        }
        let reference = OutputCapture {
            pane,
            link: CommandLink {
                generation: target.selected.generation,
                id: target.previous,
            },
        };
        self.compare_from_pane(
            reference,
            OutputCapture {
                pane,
                link: target.selected,
            },
            ctx,
        );
    }

    // Reuse an open history tab without replacing its filters, selected row
    // or an unfinished saved-command form underneath the comparison.
    fn compare_from_pane(
        &mut self,
        reference: OutputCapture,
        selected: OutputCapture,
        ctx: &ComponentContext<Self>,
    ) {
        let page = if let Some(id) = self.history_tab_for_pane(selected.pane) {
            self.tabs.select(id);
            self.sync_selection(ctx);
            self.activate(ctx);
            id
        } else if self.open_command_history(selected.pane, Some(selected.link), ctx)
            && let Some(id) = self.tabs.active_id()
        {
            id
        } else {
            return;
        };
        self.start_history_comparison(page, reference, selected, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_tracks_the_visible_run_and_only_distinct_retained_baselines() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        let origin = clipboard_paste::Origin {
            pane: 8,
            group: 2,
            connection: 4,
        };
        let choices = |term: &wezterm_term::Terminal| {
            let mut frame = Snapshot::capture(term, None, 0, 0, String::new(), 0);
            frame.connection_generation = origin.connection;
            let results = RunComparison::choices(origin, &frame).collect::<Vec<_>>();
            frame.connection_generation += 1;
            assert_eq!(RunComparison::choices(origin, &frame).count(), 0);
            results
        };
        let success = b"\x1b]133;C;cmdline_url=check\x07up\x1b]133;D;0\x07\r\n";
        let failure = b"\x1b]133;C;cmdline_url=check\x07down\x1b]133;D;1\x07\r\n";
        term.advance_bytes(success);
        assert!(choices(&term).is_empty());
        term.advance_bytes(failure);
        let earlier = choices(&term);
        assert_eq!(earlier.len(), 1);
        assert!(!earlier[0].successful);
        term.advance_bytes(failure);
        let pair = choices(&term);
        assert!(!pair.contains(&earlier[0]));
        assert_eq!(pair.len(), 2);
        assert_eq!((pair[0].previous, pair[1].previous), (2, 1));
        assert!(pair[1].successful);
        term.advance_bytes(b"\x1b[?1049h");
        assert!(choices(&term).is_empty());
    }
}
