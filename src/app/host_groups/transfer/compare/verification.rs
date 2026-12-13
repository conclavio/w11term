use super::*;
use w11term::sftp::group_file_report::{FileBaseline, FileChange, Report as SavedReport};
use w11term::sftp::{local_preview_text, local_sha256, normalize_sha256};

pub enum Reference {
    Local(String, String),
    Text {
        name: String,
        text: Arc<str>,
        digest: String,
    },
    Saved(FileBaseline),
}

enum Input {
    Digest,
    Text,
    Saved(Scope),
}

pub(super) struct Scope {
    pub(super) path: String,
    pub(super) addresses: Vec<String>,
}

pub enum Action {
    Edit(String),
    Pick,
    PickText,
    ClearText,
    PickSaved,
    ClearSaved,
    Cancel,
    Loaded(Arc<()>, Result<Option<Reference>, String>),
}

#[derive(Default)]
pub(super) struct Verification {
    entry: String,
    normalized: Option<String>,
    origin: Option<String>,
    pub(super) local_text: Option<Arc<str>>,
    pub(super) local_row: Option<usize>,
    error: Option<String>,
    pub(super) saved: Option<FileBaseline>,
    pending: Option<(Arc<()>, InFlight)>,
}

impl Verification {
    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn expected(&self) -> Option<&str> {
        self.normalized.as_deref()
    }

    fn set(&mut self, text: String, origin: Option<String>) {
        self.normalized = normalize_sha256(&text).ok();
        self.entry = text;
        self.origin = origin;
        self.local_text = None;
        self.local_row = None;
        self.error = None;
    }

    fn hint(&self) -> Option<String> {
        if self.pending() {
            return Some("Reading a local comparison file…".into());
        }
        if let Some(error) = &self.error {
            return Some(error.clone());
        }
        if self.expected().is_none() && !self.entry.trim().is_empty() {
            return Some("Enter 64 hexadecimal digits to check the expected SHA-256.".into());
        }
        self.origin
            .as_ref()
            .map(|path| format!("Captured SHA-256 from {}", approval_text_preview(path, 180)))
    }

    pub(super) fn view(
        &self,
        mode: Mode,
        send: impl Fn(super::Action) -> Message + Copy + 'static,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let verify = move |event| send(super::Action::Verify(event));
        let pending = self.pending();
        if mode == Mode::Text {
            if pending {
                return context_label("Reading a local UTF-8 file…");
            }
            return self.error.as_ref().map_or_else(View::empty, context_label);
        }
        StackPanel::new().spacing(4.0).children((
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .children((
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .text("Expected SHA-256"),
                    TextBox::new()
                        .grid_column(1)
                        .min_width(0.0)
                        .automation_name("Expected SHA-256")
                        .placeholder_text("Optional digest")
                        .is_enabled(!pending)
                        .text(&self.entry)
                        .on_text_changed(ctx.callback(move |text| verify(Action::Edit(text)))),
                    Button::new()
                        .grid_column(2)
                        .on_click(ctx.callback(move |_| {
                            verify(if pending {
                                Action::Cancel
                            } else {
                                Action::Pick
                            })
                        }))
                        .content(if pending {
                            "Cancel local check"
                        } else {
                            "Choose local file…"
                        }),
                )),
            self.hint().map_or_else(View::empty, context_label),
        ))
    }

    fn load(
        &mut self,
        id: TabId,
        revision: u64,
        owner: Option<usize>,
        input: Input,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(owner) = owner else {
            self.error = Some("The window is unavailable.".into());
            return;
        };
        let token = Arc::new(());
        let cancel = TransferCancel::default();
        self.error = None;
        self.pending = Some((token.clone(), InFlight(cancel.clone())));
        let done = move |result| {
            message(
                id,
                revision,
                super::Action::Verify(Action::Loaded(token.clone(), result)),
            )
        };
        let rejected = done(Err("The local file reader is unavailable.".into()));
        ctx.spawn_background_with_rejection(
            move |stop| {
                let read = || -> anyhow::Result<Option<Reference>> {
                    if stop.is_cancelled() || cancel.is_cancelled() {
                        return Ok(None);
                    }
                    let purpose = if matches!(input, Input::Saved(_)) {
                        file_picker::Purpose::OpenGroupFileBaseline
                    } else {
                        file_picker::Purpose::CompareLocalFile
                    };
                    let Some(selected) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if stop.is_cancelled() || cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if let Input::Saved(scope) = input {
                        let report = SavedReport::open(&selected.path)?;
                        return Ok(Some(Reference::Saved(
                            report.into_baseline(&scope.path, &scope.addresses)?,
                        )));
                    }
                    if matches!(input, Input::Text) {
                        let text: Arc<str> = local_preview_text(&selected.path, &cancel)?.into();
                        let digest = capture::text_digest(&text);
                        let name = selected
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        return Ok(Some(Reference::Text { name, text, digest }));
                    }
                    let digest = local_sha256(&selected.path, &cancel)?;
                    Ok(Some(Reference::Local(
                        digest,
                        selected.path.display().to_string(),
                    )))
                };
                done(read().map_err(|error| format!("Could not check the local file · {error:#}")))
            },
            rejected,
        );
    }

    fn loaded(&mut self, token: Arc<()>, result: Result<Option<Reference>, String>) {
        if !self
            .pending
            .as_ref()
            .is_some_and(|(current, _)| Arc::ptr_eq(current, &token))
        {
            return;
        }
        self.pending = None;
        match result {
            Ok(Some(Reference::Local(digest, path))) => self.set(digest, Some(path)),
            Ok(Some(Reference::Text { name, text, digest })) => {
                self.set(digest, Some(name));
                self.local_text = Some(text);
            }
            Ok(Some(Reference::Saved(baseline))) => self.saved = Some(baseline),
            Ok(None) => {}
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn local_label(&self) -> Option<String> {
        self.local_text.as_ref()?;
        Some(format!(
            "Local reference · {}",
            approval_text_preview(self.origin.as_deref()?, 180)
        ))
    }
}

impl Report {
    pub(super) fn verify_action(
        &mut self,
        id: TabId,
        revision: u64,
        action: Action,
        owner: Option<usize>,
        scope: impl FnOnce() -> Scope,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let state = &mut self.verify;
        match action {
            Action::Edit(text) if !state.pending() && text != state.entry => state.set(text, None),
            Action::Pick if !state.pending() => state.load(id, revision, owner, Input::Digest, ctx),
            Action::PickText if !state.pending() => {
                state.load(id, revision, owner, Input::Text, ctx)
            }
            Action::ClearText if !state.pending() => state.set(String::new(), None),
            Action::PickSaved if !state.pending() => {
                state.load(id, revision, owner, Input::Saved(scope()), ctx)
            }
            Action::ClearSaved if !state.pending() => {
                state.saved = None;
                state.error = None;
            }
            Action::Cancel => state.pending = None,
            Action::Loaded(token, result) => state.loaded(token, result),
            _ => return,
        }
        if !self.show.available(self) {
            self.show = Show::All;
        }
    }

    pub(super) fn matches_expected(&self, row: usize) -> Option<bool> {
        Some(self.snapshot(row)?.sha256() == self.verify.expected()?)
    }

    pub(super) fn local_target(&self) -> Option<usize> {
        self.verify.local_text.as_ref()?;
        let differs = |&row: &usize| self.matches_expected(row) == Some(false);
        self.verify
            .local_row
            .filter(differs)
            .or_else(|| (0..self.rows.len()).find(differs))
    }

    pub(super) fn saved_change(&self, row: usize) -> Option<FileChange> {
        let previous = self.verify.saved.as_ref()?.files.get(row)?.as_ref();
        let current = self.snapshot(row).map(|file| (file.bytes(), file.sha256()));
        Some(FileChange::between(previous, current))
    }

    pub(super) fn saved_summary(&self) -> Option<String> {
        let saved = self.verify.saved.as_ref()?;
        let mut matched = 0;
        let mut changed = 0;
        for row in 0..self.rows.len() {
            match self.saved_change(row) {
                Some(FileChange::Same) => matched += 1,
                Some(FileChange::Changed) => changed += 1,
                _ => {}
            }
        }
        let gaps = self.rows.len() - matched - changed;
        let at = chrono::DateTime::parse_from_rfc3339(&saved.completed_at)
            .ok()?
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string();
        Some(format!(
            "Saved {at} · {matched} unchanged · {changed} changed · {gaps} unverified"
        ))
    }

    // Reports contain metadata only. A saved digest can identify bytes already
    // in this review, never a path to open or a host to contact.
    pub(super) fn saved_text(&self, row: usize) -> Option<Arc<str>> {
        let saved = self.verify.saved.as_ref()?.files.get(row)?.as_ref()?;
        if self.saved_change(row) != Some(FileChange::Changed) {
            return None;
        }
        let first = self
            .history
            .iter()
            .flat_map(|history| history.first.files.iter().flatten());
        self.versions
            .iter()
            .chain(first)
            .find(|file| file.bytes() == saved.bytes && file.sha256() == saved.sha256)
            .and_then(Snapshot::text)
            .or_else(|| {
                let local = self.verify.local_text.as_ref()?;
                (local.len() as u64 == saved.bytes && self.verify.expected()? == saved.sha256)
                    .then(|| local.clone())
            })
    }

    pub(super) fn describe_saved(&self, row: usize, label: &mut String) {
        label.push_str(match self.saved_change(row) {
            Some(FileChange::Same) => " · Matches saved file",
            Some(FileChange::Changed) => " · Differs from saved file",
            Some(FileChange::Lost) => " · Only readable in saved report",
            Some(FileChange::Recovered) => " · Only readable now",
            Some(FileChange::Unavailable) => " · Unavailable in both reports",
            None => return,
        });
    }

    pub(super) fn verified_summary(&self) -> Option<String> {
        self.verify.expected()?;
        let mut matched = 0;
        let mut different = 0;
        for row in 0..self.rows.len() {
            match self.matches_expected(row) {
                Some(true) => matched += 1,
                Some(false) => different += 1,
                None => {}
            }
        }
        let unavailable = self.rows.len() - matched - different;
        let reference = if self.verify.local_text.is_some() {
            "local file"
        } else {
            "expected"
        };
        Some(format!(
            "{matched} match {reference} · {different} different · {unavailable} unavailable"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_builds_can_all_differ_from_the_expected_digest() {
        let file = Snapshot::Hash {
            digest: "a".repeat(64).into(),
            bytes: 24,
        };
        let mut report =
            Report::from_reads(vec![Ok(file.clone()), Err("missing".into()), Ok(file)]);
        report.verify.set("b".repeat(64), None);
        assert_eq!(
            report.summary(),
            "0 match expected · 2 different · 1 unavailable"
        );
        report.show = Show::Mismatch;
        assert!(report.visible(0));
        assert!(!report.visible(1));
        report.verify.set(format!(" {} ", "A".repeat(64)), None);
        assert_eq!(
            report.summary(),
            "2 match expected · 0 different · 1 unavailable"
        );
        assert!(!report.visible(0));
        report.verify.set("invalid".into(), None);
        assert!(!Show::Mismatch.available(&report));
        assert!(report.verify.hint().is_some());
        assert_eq!(report.summary(), "2 readable files match · 1 unavailable");
    }

    #[test]
    fn text_reference_preserves_exact_bytes_and_stays_available_after_refresh() {
        let mut first = Report::from_reads(vec![
            Ok("ok\n".into()),
            Ok("ok\r\n".into()),
            Ok("\u{feff}ok\n".into()),
            Err("missing".into()),
        ]);
        let ticket = Arc::new(());
        first.verify.pending = Some((ticket.clone(), InFlight(TransferCancel::default())));
        let digest = first.snapshot(0).unwrap().sha256().into();
        first.verify.loaded(
            ticket,
            Ok(Some(Reference::Text {
                name: "reference.txt".into(),
                text: "ok\n".into(),
                digest,
            })),
        );
        assert_eq!(
            first.summary(),
            "1 match local file · 2 different · 1 unavailable"
        );
        assert_eq!(first.local_target(), Some(1));
        first.verify.local_row = Some(2);
        assert_eq!(first.local_target(), Some(2));
        first.show = Show::Mismatch;
        assert!(!first.visible(0) && first.visible(1) && first.visible(2) && !first.visible(3));
        let mut refreshed = Report::from_reads(vec![
            Ok("ok\r\n".into()),
            Ok("ok\r\n".into()),
            Err("missing".into()),
            Err("missing".into()),
        ]);
        refreshed.verify = std::mem::take(&mut first.verify);
        refreshed.restore_selection(&first);
        assert!(refreshed.pair.is_none());
        assert_eq!(refreshed.show, Show::Mismatch);
        assert_eq!(refreshed.local_target(), Some(0));
        assert_eq!(refreshed.verify.local_text.as_deref(), Some("ok\n"));
        refreshed.verify.set(String::new(), None);
        assert!(!Show::Mismatch.available(&refreshed));
        assert_eq!(refreshed.local_target(), None);
    }

    #[test]
    fn saved_text_uses_only_exact_bytes_already_in_the_review() {
        use w11term::sftp::group_file_report::Fingerprint;
        let saved = |text: &str| {
            Some(Fingerprint {
                bytes: text.len() as u64,
                sha256: capture::text_digest(text),
            })
        };
        let old = Report::from_reads(vec![Ok("old".into()); 5]);
        let mut report = Report::from_reads(vec![
            Ok("one".into()),
            Ok("two".into()),
            Ok("three".into()),
            Ok("four".into()),
            Ok("five".into()),
        ])
        .compare_to_first(Some(old.baseline()));
        report.verify.saved = Some(FileBaseline {
            completed_at: old.completed_at.to_string(),
            files: vec![
                saved("old"),
                saved("three"),
                saved("four\n"),
                saved("local"),
                saved("five"),
            ],
        });
        assert_eq!(report.saved_text(0).as_deref(), Some("old"));
        assert_eq!(report.saved_text(1).as_deref(), Some("three"));
        assert!(report.saved_text(2).is_none());
        assert!(report.saved_text(3).is_none());
        assert!(report.saved_text(4).is_none());
        report
            .verify
            .set(capture::text_digest("local"), Some("local.txt".into()));
        report.verify.local_text = Some("local".into());
        assert_eq!(report.saved_text(3).as_deref(), Some("local"));
        report.verify.saved.as_mut().unwrap().files[3]
            .as_mut()
            .unwrap()
            .bytes += 1;
        assert!(report.saved_text(3).is_none());
    }

    #[test]
    fn stale_and_cancelled_local_selections_leave_the_expectation_intact() {
        let mut verify = Verification::default();
        verify.set("a".repeat(64), None);
        let ticket = Arc::new(());
        verify.pending = Some((ticket.clone(), InFlight(TransferCancel::default())));
        verify.loaded(
            Arc::new(()),
            Ok(Some(Reference::Local("b".repeat(64), "stale.bin".into()))),
        );
        assert!(verify.pending());
        verify.loaded(ticket, Ok(None));
        assert!(!verify.pending());
        assert_eq!(verify.entry, "a".repeat(64));
        assert!(verify.origin.is_none());
    }
}
