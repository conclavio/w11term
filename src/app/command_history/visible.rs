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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceAction {
    Set(clipboard_paste::Origin, CommandLink, Option<OutputCapture>),
    Compare(clipboard_paste::Origin, CommandLink, OutputCapture),
    Clear(OutputCapture),
}

impl ReferenceAction {
    pub(in crate::app) fn label(self) -> &'static str {
        match self {
            Self::Set(..) => "Use command output in view as reference",
            Self::Compare(..) => "Compare command in view with reference",
            Self::Clear(_) => "Clear command output reference",
        }
    }

    pub(in crate::app) fn identity(self) -> &'static str {
        match self {
            Self::Set(..) => "use_command_output_in_view_as_reference",
            Self::Compare(..) => "compare_command_in_view_with_reference",
            Self::Clear(_) => "clear_command_output_reference",
        }
    }

    fn choices(
        selection: Option<(clipboard_paste::Origin, CommandLink)>,
        reference: Option<OutputCapture>,
        available: bool,
    ) -> impl Iterator<Item = Self> {
        let target = selection.filter(|(origin, link)| {
            origin.connection == link.generation
                && Some(OutputCapture {
                    pane: origin.pane,
                    link: *link,
                }) != reference
        });
        [
            target.map(|(origin, link)| Self::Set(origin, link, reference)),
            target
                .zip(reference)
                .filter(|_| available)
                .map(|((origin, link), earlier)| Self::Compare(origin, link, earlier)),
            reference.map(Self::Clear),
        ]
        .into_iter()
        .flatten()
    }
}

impl TerminalApp {
    pub(in crate::app) fn command_reference_actions(
        &self,
        origin: Option<clipboard_paste::Origin>,
        frame: Option<&Snapshot>,
    ) -> impl Iterator<Item = ReferenceAction> + use<> {
        let selection = origin.zip(frame).and_then(|(origin, frame)| {
            let link = frame.command_in_view()?;
            frame.command_for_link(link)?.output.as_ref().ok()?;
            Some((origin, link))
        });
        let available = self
            .history_reference
            .is_some_and(|capture| self.capture_output(capture).is_some());
        ReferenceAction::choices(selection, self.history_reference, available)
    }

    pub(in crate::app) fn apply_command_reference(
        &mut self,
        request: ReferenceAction,
        ctx: &ComponentContext<Self>,
    ) {
        let origin = self.paste_origin();
        let frame = origin.and_then(|origin| self.history_frame(origin.pane));
        if !self.can_open_window_dialog()
            || !self
                .command_reference_actions(origin, frame.as_deref())
                .any(|choice| choice == request)
        {
            self.export.status =
                Some("The command or reference changed. Choose the action again.".into());
            return;
        }
        match request {
            ReferenceAction::Set(origin, link, _) => {
                self.history_reference = Some(OutputCapture {
                    pane: origin.pane,
                    link,
                });
                self.export.status = Some(format!(
                    "Command output reference · Pane {} · Capture {}",
                    origin.pane, link.id
                ));
            }
            ReferenceAction::Clear(_) => {
                self.history_reference = None;
                self.export.status = Some("Cleared the command output reference.".into());
            }
            ReferenceAction::Compare(origin, link, reference) => {
                self.compare_from_pane(
                    reference,
                    OutputCapture {
                        pane: origin.pane,
                        link,
                    },
                    ctx,
                );
            }
        }
    }
}

impl RunComparison {
    pub(in crate::app) fn identity(self) -> &'static str {
        if self.successful {
            "compare_visible_previous_success"
        } else {
            "compare_visible_previous_run"
        }
    }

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
        self.start_history_comparison(page, reference, selected, false, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_actions_require_distinct_captures_and_keep_expired_references_clearable() {
        use ReferenceAction::{Clear, Compare, Set};
        let origin = clipboard_paste::Origin {
            pane: 1,
            group: 7,
            connection: 12,
        };
        let link = CommandLink {
            generation: 12,
            id: 4,
        };
        let selection = Some((origin, link));
        let same = OutputCapture { pane: 1, link };
        let other = OutputCapture { pane: 2, link };
        let choices = |reference, retained| {
            ReferenceAction::choices(selection, reference, retained).collect::<Vec<_>>()
        };
        assert_eq!(choices(None, false), [Set(origin, link, None)]);
        assert_eq!(choices(Some(same), true), [Clear(same)]);
        assert_eq!(
            choices(Some(other), true),
            [
                Set(origin, link, Some(other)),
                Compare(origin, link, other),
                Clear(other)
            ]
        );
        assert_eq!(
            choices(Some(other), false),
            [Set(origin, link, Some(other)), Clear(other)]
        );
        let changed = clipboard_paste::Origin {
            connection: 13,
            ..origin
        };
        assert_eq!(
            ReferenceAction::choices(Some((changed, link)), Some(other), true).collect::<Vec<_>>(),
            [Clear(other)]
        );
    }

    #[test]
    fn insert_in_view_requires_the_visible_capture_to_have_a_reviewable_line() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        let frame = |term: &wezterm_term::Terminal| {
            let mut frame = Snapshot::capture(term, None, 0, 0, String::new(), 0);
            frame.connection_generation = 7;
            frame
        };
        let mode = InView::InsertCommand;
        assert_eq!(mode.target(&frame(&term)), None);
        term.advance_bytes(b"\x1b]133;C;cmdline_url=report%20--all\x07down\x1b]133;D;3\x07\r\n");
        let current = frame(&term);
        let link = mode.target(&current).unwrap();
        assert_eq!(
            w11term::session::ClipboardPaste::recall_line(&current, link),
            Some("report --all")
        );
        for command in ["", "one%0Atwo", "a%E2%80%8Bb"] {
            term.advance_bytes(
                format!("\x1b]133;C;cmdline_url={command}\x07another\x1b]133;D;0\x07\r\n")
                    .as_bytes(),
            );
            let next = frame(&term);
            assert_ne!(next.command_in_view().unwrap().id, link.id);
            assert!(mode.target(&next).is_none());
        }
        term.advance_bytes(b"\x1b[?1049h");
        assert!(mode.target(&frame(&term)).is_none());
    }

    #[test]
    fn collecting_in_view_follows_the_visible_completion_and_connection() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        let target = |term: &wezterm_term::Terminal, generation| {
            let mut frame = Snapshot::capture(term, None, 0, 0, String::new(), 0);
            frame.connection_generation = generation;
            InView::Collect.target(&frame)
        };
        assert_eq!(target(&term, 7), None);
        term.advance_bytes(b"\x1b]133;C;cmdline_url=check\x07down\x1b]133;D;3\x07\r\n");
        let first = target(&term, 7).unwrap();
        assert_eq!(first.generation, 7);
        assert_ne!(target(&term, 8), Some(first));
        term.advance_bytes(b"\x1b]133;C;cmdline_url=check\x07up\x1b]133;D;0\x07\r\n");
        assert_ne!(target(&term, 7).unwrap().id, first.id);
        term.advance_bytes(b"\x1b[?1049h");
        assert!(target(&term, 7).is_none());
    }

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
