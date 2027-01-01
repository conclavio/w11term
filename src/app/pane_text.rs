use super::*;
use clipboard_paste::Origin;
use std::io::Write as _;
use text_export::Subject;
use w11term::{
    diagnostic_text::approval_text_preview,
    sftp::{ComparisonArchive, PaneTextSide as Side, TransferCancel, local_preview_text},
    terminal,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Use,
    UseFile,
    Compare,
    UseSelection,
    CompareSelection,
    Read { selection: bool },
    SaveVisible,
    SaveSelection,
    SaveReference,
    Clear,
}

impl Operation {
    pub(super) fn identity(self) -> &'static str {
        match self {
            Self::Use => "use_pane_text_reference",
            Self::UseFile => "use_file_as_pane_text_reference",
            Self::Compare => "compare_pane_text",
            Self::UseSelection => "use_selection_as_pane_text_reference",
            Self::CompareSelection => "compare_selected_pane_text",
            Self::Read { .. } => "open_pane_text_in_reader",
            Self::SaveVisible => "save_visible_pane_text",
            Self::SaveSelection => "save_selected_pane_text",
            Self::SaveReference => "save_pane_text_reference",
            Self::Clear => "clear_pane_text_reference",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    operation: Operation,
    origin: Option<Origin>,
    revision: u64,
}

impl Request {
    pub(super) fn identity(self) -> &'static str {
        self.operation.identity()
    }
}

pub(super) fn pane_label(pane: u64, name: &str) -> String {
    format!("Pane {pane} · {}", approval_text_preview(name, 120))
}

pub struct Capture {
    label: String,
    text: String,
}

pub(super) enum Refresh {
    Both(pane_picker::Pair),
    // This is the snapshot used to open the dialog, even if the user later
    // pins a different capture for the next comparison.
    Current(Origin, Arc<Capture>),
}

type Reader = Box<dyn FnOnce() -> anyhow::Result<ComparisonArchive> + Send>;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct ReferenceTarget {
    revision: u64,
    pinned: bool,
}

pub enum ExcerptAction {
    Pin,
    Compare,
}

pub(super) enum ExcerptResult {
    Pinned(String),
    Compare(Reader),
}

pub(super) const PIN_EXCERPT: &str = "Use as pane text reference";
pub(super) const COMPARE_EXCERPT: &str = "Compare with pane text reference";

pub(super) fn excerpt_items(target: Option<ReferenceTarget>) -> [MenuItem; 2] {
    named_excerpt_items(target, PIN_EXCERPT, COMPARE_EXCERPT)
}

pub(super) fn named_excerpt_items(
    target: Option<ReferenceTarget>,
    pin: &'static str,
    compare: &'static str,
) -> [MenuItem; 2] {
    [
        if target.is_some() {
            MenuItem::item(pin, pin)
        } else {
            MenuItem::disabled(pin, pin)
        },
        if target.is_some_and(|t| t.pinned) {
            MenuItem::item(compare, compare)
        } else {
            MenuItem::disabled(compare, compare)
        },
    ]
}

pub(super) fn readable(frame: &terminal::Snapshot, connection: u64) -> bool {
    frame.connection_generation == connection && frame.prompt.is_none()
}

impl Refresh {
    pub(super) fn recapture(&self, app: &TerminalApp) -> Option<Reader> {
        match self {
            Self::Both(pair) => Some(Box::new(pair.recapture(app)?)),
            Self::Current(origin, reference) => {
                if app.paste_origin()? != *origin {
                    return None;
                }
                let (frame, label) = app.comparison_viewport(*origin)?;
                let reference = reference.clone();
                Some(Box::new(move || {
                    Input::Viewport(frame).compare(label, reference)
                }))
            }
        }
    }
}

impl Capture {
    fn from_file(path: &std::path::Path) -> anyhow::Result<Self> {
        let text = local_preview_text(path, &TransferCancel::default())?;
        anyhow::ensure!(
            !text.trim().is_empty(),
            "The file contains no visible text."
        );
        // The reference and its exported label need neither the parent path
        // nor an open handle after the user has selected the file.
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Ok(Self {
            label: format!("File · {}", approval_text_preview(&name, 120)),
            text,
        })
    }
}

#[derive(Default)]
pub(super) struct State {
    reference: Option<Arc<Capture>>,
    revision: u64,
    pending: bool,
}

impl State {
    pub(super) fn actions(
        &self,
        origin: Option<Origin>,
        available: bool,
        selected: bool,
    ) -> [(Request, &'static str, bool); 10] {
        let ready = available && origin.is_some() && !self.pending;
        [
            (Operation::Use, "Use visible pane text as reference", ready),
            (
                Operation::Compare,
                "Compare visible pane text with reference",
                ready && self.reference.is_some(),
            ),
            (
                Operation::Clear,
                "Clear pane text reference",
                self.pending || self.reference.is_some(),
            ),
            (
                Operation::UseSelection,
                "Use selection as pane text reference",
                ready && selected,
            ),
            (
                Operation::CompareSelection,
                "Compare selection with pane text reference",
                ready && selected && self.reference.is_some(),
            ),
            (
                Operation::UseFile,
                "Use local file as pane text reference…",
                ready,
            ),
            (
                Operation::Read {
                    selection: selected,
                },
                "Open pane text in reader",
                ready,
            ),
            (Operation::SaveVisible, "Save visible pane text…", ready),
            (
                Operation::SaveSelection,
                "Save selection as text…",
                ready && selected,
            ),
            (
                Operation::SaveReference,
                "Save pane text reference…",
                available && !self.pending && self.reference.is_some(),
            ),
        ]
        .map(|(operation, label, enabled)| {
            (
                Request {
                    operation,
                    origin,
                    revision: self.revision,
                },
                label,
                enabled,
            )
        })
    }

    fn begin(&mut self) -> u64 {
        self.revision += 1;
        self.pending = true;
        self.revision
    }

    pub(super) fn selection_request(
        &self,
        origin: Origin,
        key: w11term::copy_mode::CopyKey,
    ) -> Result<Request, &'static str> {
        use w11term::copy_mode::CopyKey;
        if self.pending {
            return Err("Waiting for the pane text reference. Try again.");
        }
        let operation = match key {
            CopyKey::PinText => Operation::UseSelection,
            CopyKey::SaveText => Operation::SaveSelection,
            CopyKey::CompareText if self.reference.is_some() => Operation::CompareSelection,
            CopyKey::CompareText => {
                return Err("No pane text reference. Press p to pin this selection first.");
            }
            _ => return Err("Choose a selection action."),
        };
        Ok(Request {
            operation,
            origin: Some(origin),
            revision: self.revision,
        })
    }

    pub(super) fn excerpt_target(&self) -> Option<ReferenceTarget> {
        (!self.pending).then_some(ReferenceTarget {
            revision: self.revision,
            pinned: self.reference.is_some(),
        })
    }

    // A menu can outlive the reference it offered, especially during a rescan.
    pub(super) fn apply_excerpt(
        &mut self,
        target: Option<ReferenceTarget>,
        action: ExcerptAction,
        label: String,
        text: String,
    ) -> Result<ExcerptResult, &'static str> {
        if target.is_none() || self.excerpt_target() != target {
            return Err("Pane text reference changed. Try again.");
        }
        if text.len() > w11term::sftp::TEXT_PREVIEW_MAX_BYTES {
            return Err("Text exceeds the 256 KiB comparison limit.");
        }
        if text.trim().is_empty() {
            return Err("No visible text to compare.");
        }
        let current = Capture { label, text };
        match action {
            ExcerptAction::Pin => {
                self.revision += 1;
                Ok(ExcerptResult::Pinned(self.replace(current)))
            }
            ExcerptAction::Compare => {
                let reference = self
                    .reference
                    .clone()
                    .ok_or("Set a pane text reference first.")?;
                Ok(ExcerptResult::Compare(Box::new(move || {
                    current.compare(reference)
                })))
            }
        }
    }

    fn clear(&mut self) {
        self.revision += 1;
        self.pending = false;
        self.reference = None;
    }

    pub(super) fn pin_snapshot(
        &mut self,
        archive: &ComparisonArchive,
        side: Side,
        saved: bool,
    ) -> Result<String, &'static str> {
        let (label, text) = archive.pane_reference(side, saved)?;
        // A slower capture started before this choice must not overwrite it.
        self.revision += 1;
        self.pending = false;
        Ok(self.replace(Capture {
            label,
            text: text.to_owned(),
        }))
    }

    fn replace(&mut self, capture: Capture) -> String {
        let status = format!("Pane text reference set · {}", capture.label);
        self.reference = Some(Arc::new(capture));
        status
    }

    pub(super) fn finish(
        &mut self,
        revision: u64,
        capture: Result<Option<Capture>, String>,
    ) -> Option<String> {
        if revision != self.revision || !self.pending {
            return None;
        }
        self.pending = false;
        self.revision += 1;
        Some(match capture {
            Ok(Some(capture)) => self.replace(capture),
            Ok(None) => return None,
            Err(error) => format!("Could not set pane text reference. {error}"),
        })
    }
}

enum Input {
    Viewport(Arc<terminal::Snapshot>),
    Selection(tokio::sync::oneshot::Receiver<Result<String, &'static str>>),
}

impl Input {
    fn read(
        self,
        viewport: fn(&terminal::Snapshot) -> Result<String, &'static str>,
    ) -> Result<String, String> {
        let text = match self {
            Self::Viewport(frame) => viewport(&frame)?,
            Self::Selection(reply) => reply
                .blocking_recv()
                .map_err(|_| "The pane closed before reading the selection.")??,
        };
        if text.is_empty() {
            return Err("The viewport contains no visible text.".into());
        }
        Ok(text)
    }

    fn capture(self, label: String) -> Result<Capture, String> {
        Ok(Capture {
            label,
            text: self.read(terminal::comparison_viewport)?,
        })
    }

    fn compare(self, label: String, reference: Arc<Capture>) -> anyhow::Result<ComparisonArchive> {
        self.capture(label)
            .map_err(anyhow::Error::msg)?
            .compare(reference)
    }
}

impl Capture {
    fn compare(self, reference: Arc<Capture>) -> anyhow::Result<ComparisonArchive> {
        ComparisonArchive::pane_text(
            (
                format!("Reference · {}", reference.label),
                reference.text.clone(),
            ),
            (format!("Current · {}", self.label), self.text),
        )
    }
}

impl TerminalApp {
    pub(super) fn comparison_viewport(
        &self,
        origin: Origin,
    ) -> Option<(Arc<terminal::Snapshot>, String)> {
        let id = self.tab_for_pane(origin.pane)?;
        let tab = self.tabs.get(id)?;
        let Page::Terminal(live) = &tab.page else {
            return None;
        };
        if self.tabs.group_id(id)? != origin.group || !live.find_available() {
            return None;
        }
        let frame = live.session.frames.load();
        if !readable(&frame, origin.connection) {
            return None;
        }
        let name = tab
            .pane_name()
            .map_or(tab.label.as_str(), |name| name.as_str());
        Some((frame, pane_label(origin.pane, name)))
    }

    fn choose_pane_reference_file(&mut self, ctx: &ComponentContext<Self>) {
        let Some(window) = crate::input::window() else {
            self.export.status = Some("The window is unavailable.".into());
            return;
        };
        let owner = window.0 as usize;
        let revision = self.pane_text.begin();
        self.export.status = None;
        ctx.spawn_background_with_rejection(
            move |stop| {
                let result = file_picker::pick(owner, file_picker::Purpose::CompareLocalFile)
                    .and_then(|picked| {
                        picked
                            .filter(|_| !stop.is_cancelled())
                            .map(|file| Capture::from_file(&file.path))
                            .transpose()
                    })
                    .map_err(|error| format!("{error:#}"));
                Message::PaneTextCaptured(revision, result)
            },
            Message::PaneTextCaptured(revision, Err("The file picker is unavailable.".into())),
        );
    }

    pub(super) fn finish_pane_reader(
        &mut self,
        origin: Origin,
        result: Result<Capture, String>,
        ctx: &ComponentContext<Self>,
    ) {
        // A delayed selection reply must never open over a different shell or login prompt.
        if self.paste_origin() != Some(origin)
            || !self.can_open_window_dialog()
            || self.comparison_viewport(origin).is_none()
        {
            return;
        }
        self.export.status = match result {
            Ok(capture) if Self::open_pane_reader(&capture.label, &capture.text, ctx) => None,
            Ok(_) => Some("Could not open the pane text reader.".into()),
            Err(error) => Some(format!("Could not read pane text. {error}")),
        };
    }

    pub(super) fn capture_pane_text_action(
        &mut self,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if request.revision != self.pane_text.revision {
            return;
        }
        if request.operation == Operation::Clear {
            self.pane_text.clear();
            self.export.status = Some("Pane text reference cleared".into());
            return;
        }
        if self.pane_text.pending || !self.can_open_window_dialog() || self.export.pending.is_some()
        {
            return;
        }
        if request.operation == Operation::SaveReference {
            if let Some(reference) = self.pane_text.reference.clone() {
                self.begin_text_export(
                    Subject::PaneReference,
                    move |file| file.write_all(reference.text.as_bytes()),
                    ctx,
                );
            }
            return;
        }
        let Some(origin) = request
            .origin
            .filter(|origin| Some(*origin) == self.paste_origin())
        else {
            return;
        };
        let Some(app_tab) = self.tabs.active() else {
            return;
        };
        let Page::Terminal(tab) = &app_tab.page else {
            return;
        };
        let frame = tab.session.frames.load();
        if !readable(&frame, origin.connection) || !tab.find_available() {
            return;
        }
        if request.operation == Operation::UseFile {
            return self.choose_pane_reference_file(ctx);
        }
        let name = app_tab
            .pane_name()
            .map_or(app_tab.label.as_str(), |name| name.as_str());
        let label = pane_label(origin.pane, name);
        let (label, input) = if matches!(
            request.operation,
            Operation::UseSelection
                | Operation::CompareSelection
                | Operation::SaveSelection
                | Operation::Read { selection: true }
        ) {
            let trim = self
                .appearance
                .read()
                .unwrap()
                .interaction
                .trim_block_selection;
            let Some(target) = self
                .terminal_selection(tab, &frame)
                .and_then(|selection| selection.comparison_target(&frame, trim))
            else {
                self.export.status =
                    Some("The selection is no longer available. Select the text again.".into());
                return;
            };
            let target = if request.operation == Operation::SaveSelection {
                target.for_text_file()
            } else {
                target
            };
            let (reply, result) = tokio::sync::oneshot::channel();
            if tab
                .session
                .input
                .send(Command::CompareSelection(Box::new(target), reply))
                .is_err()
            {
                self.export.status = Some("The pane closed before reading the selection.".into());
                return;
            }
            if !matches!(request.operation, Operation::Read { .. }) {
                self.close_copy_mode();
            }
            (format!("Selection · {label}"), Input::Selection(result))
        } else {
            (label, Input::Viewport(frame))
        };
        self.export.status = None;
        match request.operation {
            Operation::Read { .. } => {
                ctx.spawn_background_with_rejection(
                    move |_| Message::PaneReaderCaptured(origin, input.capture(label)),
                    Message::PaneReaderCaptured(
                        origin,
                        Err("The text reader is unavailable.".into()),
                    ),
                );
            }
            Operation::Use | Operation::UseSelection => {
                let revision = self.pane_text.begin();
                ctx.spawn_background_with_rejection(
                    move |_| Message::PaneTextCaptured(revision, input.capture(label).map(Some)),
                    Message::PaneTextCaptured(
                        revision,
                        Err("The text reader is unavailable.".into()),
                    ),
                );
            }
            Operation::Compare | Operation::CompareSelection => {
                let Some(reference) = self.pane_text.reference.clone() else {
                    return;
                };
                let refresh = matches!(input, Input::Viewport(_))
                    .then(|| Refresh::Current(origin, reference.clone()));
                self.inspect_pane_text(refresh, move || input.compare(label, reference), ctx);
            }
            Operation::SaveVisible | Operation::SaveSelection => {
                let subject = match input {
                    Input::Viewport(_) => Subject::PaneText(origin.pane),
                    Input::Selection(_) => Subject::PaneSelection(origin.pane),
                };
                self.capture_text_export(
                    subject,
                    move || input.read(terminal::export_viewport),
                    ctx,
                );
            }
            Operation::Clear | Operation::UseFile | Operation::SaveReference => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Capture {
        Capture {
            label: "Pane 7".into(),
            text: "before".into(),
        }
    }

    #[test]
    fn refresh_requires_the_original_login_and_an_unprotected_frame() {
        use w11term::prompts::{Prompt, Question};
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let term = terminal::create(
            TerminalSize {
                cols: 24,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        let mut frame = terminal::Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        frame.connection_generation = 42;
        assert!(readable(&frame, 42));
        assert!(!readable(&frame, 41));
        frame.prompt = Some(Prompt {
            id: 1,
            question: Question::IdentityPassphrase {
                identity: "test".into(),
                retry: false,
            },
        });
        assert!(!readable(&frame, 42));
    }

    #[test]
    fn reader_binds_the_chosen_scope_without_changing_the_reference() {
        let mut state = State::default();
        state.replace(sample());
        let origin = Origin {
            pane: 1,
            group: 2,
            connection: 3,
        };
        let offered = |origin, selection| {
            state
                .actions(origin, true, selection)
                .into_iter()
                .find(|(_, label, _)| *label == "Open pane text in reader")
                .unwrap()
        };
        let (viewport, _, ready) = offered(Some(origin), false);
        assert!(ready);
        assert_eq!(viewport.operation, Operation::Read { selection: false });
        let (selection, _, ready) = offered(Some(origin), true);
        assert!(ready);
        assert_eq!(selection.operation, Operation::Read { selection: true });
        assert_eq!(selection.identity(), viewport.identity());
        assert!(!offered(None, false).2);
        let (reply, result) = tokio::sync::oneshot::channel();
        reply.send(Err("Selection expired")).unwrap();
        assert_eq!(
            Input::Selection(result)
                .capture("Selection".into())
                .err()
                .as_deref(),
            Some("Selection expired")
        );
        assert_eq!(state.reference.unwrap().text, sample().text);
    }

    #[test]
    fn text_file_commands_track_selection_and_allow_an_independent_saved_reference() {
        let mut state = State::default();
        let origin = Origin {
            pane: 5,
            group: 7,
            connection: 2,
        };
        let enabled = |state: &State, origin, selected, operation| {
            state
                .actions(origin, true, selected)
                .into_iter()
                .find(|(request, _, _)| request.operation == operation)
                .unwrap()
                .2
        };
        assert!(!enabled(&state, None, false, Operation::SaveVisible));
        assert!(enabled(&state, Some(origin), false, Operation::SaveVisible));
        assert!(!enabled(
            &state,
            Some(origin),
            false,
            Operation::SaveSelection
        ));
        assert!(enabled(
            &state,
            Some(origin),
            true,
            Operation::SaveSelection
        ));
        assert!(!enabled(
            &state,
            Some(origin),
            true,
            Operation::SaveReference
        ));
        state.replace(sample());
        assert!(enabled(&state, None, false, Operation::SaveReference));
        state.begin();
        assert!(!enabled(&state, None, false, Operation::SaveReference));
    }

    #[test]
    fn search_excerpts_require_the_offered_reference_and_freeze_both_sides() {
        use ExcerptAction::{Compare, Pin};
        let mut state = State::default();
        let initial = state.excerpt_target();
        assert!(
            state
                .apply_excerpt(initial, Compare, "a".into(), "first".into())
                .is_err()
        );
        state
            .apply_excerpt(initial, Pin, "a".into(), "first\r\nsecond".into())
            .unwrap();
        let pinned = state.excerpt_target();
        for action in [Compare, Pin] {
            assert!(
                state
                    .apply_excerpt(initial, action, "b".into(), "late".into())
                    .is_err()
            );
        }
        for invalid in [
            " \n".to_string(),
            "x".repeat(w11term::sftp::TEXT_PREVIEW_MAX_BYTES + 1),
        ] {
            assert!(
                state
                    .apply_excerpt(pinned, Pin, "b".into(), invalid)
                    .is_err()
            );
        }
        let ExcerptResult::Compare(read) = state
            .apply_excerpt(pinned, Compare, "b".into(), "third".into())
            .unwrap()
        else {
            panic!("expected comparison")
        };
        state.clear();
        assert!(
            state
                .apply_excerpt(pinned, Pin, "c".into(), "late".into())
                .is_err()
        );
        state.begin();
        assert!(
            state
                .apply_excerpt(state.excerpt_target(), Pin, "c".into(), "pending".into())
                .is_err()
        );
        let archive = read().unwrap();
        assert_eq!(
            archive.pane_reference(Side::Before, false).unwrap(),
            ("a".into(), "first\r\nsecond")
        );
        assert_eq!(
            archive.pane_reference(Side::After, false).unwrap(),
            ("b".into(), "third")
        );
    }

    #[test]
    fn pinning_either_side_keeps_exact_text_and_invalidates_a_pending_capture() {
        let comparison = ComparisonArchive::pane_text(
            ("Reference · Saved · Pane 3".into(), "first\r\n  ".into()),
            ("Current · Selection · Pane 4".into(), "二\n".into()),
        )
        .unwrap();
        let mut state = State::default();
        let pending = state.begin();
        state.pin_snapshot(&comparison, Side::Before, true).unwrap();
        assert!(state.finish(pending, Ok(Some(sample()))).is_none());
        let pinned = state.reference.as_ref().unwrap();
        assert_eq!(pinned.label, "Saved · Pane 3");
        assert_eq!(pinned.text, "first\r\n  ");
        let prior = state.revision;
        state.pin_snapshot(&comparison, Side::After, false).unwrap();
        assert_ne!(state.revision, prior);
        let pinned = state.reference.as_ref().unwrap();
        assert_eq!(pinned.label, "Selection · Pane 4");
        assert_eq!(pinned.text, "二\n");
    }

    #[test]
    fn imported_labels_are_bounded_and_invalid_sources_leave_the_reference_alone() {
        let before = ("first".into(), "  \r\n".into());
        let after = (
            format!("Current · path\\name\n\u{202e}{}", "x".repeat(500)),
            "test".into(),
        );
        let files = ComparisonArchive::new(before.clone(), after.clone()).unwrap();
        let comparison = ComparisonArchive::pane_text(before, after).unwrap();
        let mut state = State::default();
        let status = state.pin_snapshot(&comparison, Side::After, true).unwrap();
        assert!(status.contains("Saved · path\\name\\n\\u{202e}"));
        assert!(status.ends_with('…'));
        let prior = state.revision;
        assert!(state.pin_snapshot(&files, Side::After, true).is_err());
        assert!(state.pin_snapshot(&comparison, Side::Before, true).is_err());
        assert_eq!(state.revision, prior);
        assert_eq!(state.reference.as_ref().unwrap().text, "test");
    }

    #[test]
    fn clearing_a_pending_reference_prevents_a_late_capture_from_restoring_it() {
        let mut state = State::default();
        let revision = state.begin();
        assert!(state.actions(None, false, false)[2].2);
        state.clear();
        assert!(state.finish(revision, Ok(Some(sample()))).is_none());
        assert!(state.reference.is_none());
        assert!(!state.actions(None, false, false)[2].2);
    }

    #[test]
    fn rejected_replacements_keep_the_last_reference_and_invalidate_old_requests() {
        let mut state = State::default();
        let initial = state.begin();
        state.finish(initial, Ok(Some(sample()))).unwrap();
        let picking = state.begin();
        assert!(state.finish(picking, Ok(None)).is_none());
        assert!(!state.pending);
        assert_eq!(state.reference.as_ref().unwrap().text, "before");
        let previous = state.revision;
        let next = state.begin();
        assert!(
            state
                .finish(next, Err("empty".into()))
                .unwrap()
                .contains("empty")
        );
        assert_ne!(state.revision, previous);
        assert_eq!(state.reference.as_ref().unwrap().text, "before");
        assert!(state.finish(next, Ok(Some(sample()))).is_none());
        state.clear();
        assert!(state.reference.is_none());
    }

    #[test]
    fn local_reference_is_a_bounded_snapshot_with_only_the_base_name() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("作業 log.txt");
        std::fs::write(&path, "sample\r\n  \n").unwrap();
        let captured = Capture::from_file(&path).unwrap();
        std::fs::write(&path, "newer text").unwrap();
        assert_eq!(captured.text, "sample\r\n  \n");
        assert_eq!(captured.label, "File · 作業 log.txt");
        for bytes in [b"  \r\n".as_slice(), b"bad\0data", &[0xff]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(Capture::from_file(&path).is_err());
        }
        let limit = w11term::sftp::TEXT_PREVIEW_MAX_BYTES;
        std::fs::write(&path, vec![b'x'; limit]).unwrap();
        assert_eq!(Capture::from_file(&path).unwrap().text.len(), limit);
        std::fs::write(&path, vec![b'x'; limit + 1]).unwrap();
        assert!(Capture::from_file(&path).is_err());
        assert!(Capture::from_file(folder.path()).is_err());
    }
}
