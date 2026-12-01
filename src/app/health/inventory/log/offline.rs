use super::*;
use crate::app::health::log_comparison;
use chrono::{DateTime, Local, Utc};
use std::{fs::File, num::NonZeroUsize, path::PathBuf};
use w11term::{
    diagnostic_history::Kind as DiagnosticKind,
    options::LogLocation,
    ssh::health::log_snapshot::{
        Clock, Header, JOURNAL_BOOT_PREFIX, JOURNAL_SEVERITY_PREFIX, Scope,
        file::{open_snapshot_file, reopen_snapshot_source},
    },
};
pub(in crate::app::health) const TITLE: &str = "Saved SSH log snapshot";

pub struct Loaded {
    path: PathBuf,
    header: Header,
    snapshot: Snapshot,
    entry: Option<disk::ResolvedEntry>,
}

pub(in crate::app::health) struct Entry {
    pub(in crate::app::health) path: PathBuf,
    pub(in crate::app::health) source: Arc<File>,
    pub(in crate::app::health) header: Header,
    pub(in crate::app::health) number: usize,
}

impl Loaded {
    fn open(
        path: PathBuf,
        location: Option<LogLocation>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let (file, header) = open_snapshot_file(&path)?;
        Self::index(path, file, header, location, cancel)
    }

    fn inspect(entry: Entry, cancel: &TransferCancel) -> anyhow::Result<Self> {
        let file = reopen_snapshot_source(&entry.source)?;
        let line =
            NonZeroUsize::new(entry.number).context("The compared entry has no line number")?;
        Self::index(
            entry.path,
            file,
            entry.header,
            Some(LogLocation::Line(line)),
            cancel,
        )
    }

    fn index(
        path: PathBuf,
        file: File,
        header: Header,
        location: Option<LogLocation>,
        cancel: &TransferCancel,
    ) -> anyhow::Result<Self> {
        let (disk, entry) =
            disk::Snapshot::reopen(file, header.body_offset, header.dropped, location, cancel)?;
        let snapshot = Snapshot {
            lines: Lines::Indexed(Arc::new(disk)),
            first: header.dropped,
            shortened: header.shortened,
            from_follow: header.scope == Scope::Retained,
        };
        Ok(Self {
            path,
            header,
            snapshot,
            entry,
        })
    }
}

pub(in crate::app::health) struct State {
    phase: Phase,
    comparison: Option<(Arc<()>, Box<log_comparison::Browser>)>,
}

enum Phase {
    Loading(Pending),
    Ready(Box<Ready>),
    Failed(String),
}

struct Ready {
    path: PathBuf,
    header: Header,
    document: Document,
    opened_timestamp: Option<DateTime<Utc>>,
}

impl State {
    pub(super) fn copy_entry(&mut self, visit: &Arc<()>) {
        if let Phase::Ready(ready) = &mut self.phase {
            ready.document.copy_entry(
                visit,
                &ready.header.endpoint,
                &ready.header.source,
                Some(&ready.path),
            );
        }
    }

    pub(super) fn export_source(&self) -> Option<(&Header, &Document)> {
        match &self.phase {
            Phase::Ready(ready) => Some((&ready.header, &ready.document)),
            _ => None,
        }
    }

    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match &self.phase {
            Phase::Loading(pending) => Some(pending.ticket.clone()),
            _ => None,
        }
    }

    pub(in crate::app::health) fn can_search(&self) -> bool {
        matches!(&self.phase, Phase::Ready(ready) if ready.document.can_search())
    }

    pub(in crate::app::health) fn update(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if let Phase::Ready(ready) = &mut self.phase {
            ready.document.update(visit, action, ctx);
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let body = match &self.phase {
            Phase::Loading(_) => caption("Indexing SSH log snapshot…").into(),
            Phase::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Phase::Ready(ready) => ready.view(export_idle, ctx),
        };
        let back = self.comparison.as_ref().map(|(ticket, _)| {
            let ticket = ticket.clone();
            (
                "Return to SSH log comparison",
                ctx.callback(move |_| {
                    Message::Health(crate::app::health::Action::LogComparison(
                        log_comparison::Action::ReturnFromEntry(ticket.clone()),
                    ))
                }),
            )
        });
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        TITLE,
                        "Close saved SSH log snapshot",
                        ctx.callback(|_| Message::Health(crate::app::health::Action::Close)),
                        None,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl Ready {
    fn view(&self, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        use w11term::ssh::health::saved::display;
        let scope = match self.header.scope {
            Scope::Recent => caption("Recent entries"),
            Scope::Retained => caption("Retained live output"),
            Scope::SftpFile => caption(w11term::ssh::health::log_snapshot::SFTP_FILE_SCOPE),
            Scope::Range(range) => super::super::history::range_caption(range),
        };
        let clock = match self.header.clock {
            Clock::Windows => "Saved timestamps · Exporting machine’s Windows time",
            Clock::Original if self.header.scope == Scope::SftpFile => {
                "Saved timestamps · Original log timestamps"
            }
            Clock::Original => "Saved timestamps · Original server time",
        };
        let mut rows = vec![
            KeyedView::new("path", caption(&display(&self.path.to_string_lossy()))),
            KeyedView::new(
                "endpoint",
                caption(&format!("SSH {}", display(&self.header.endpoint))),
            ),
            KeyedView::new("source", caption(&display(&self.header.source))),
            KeyedView::new("scope", scope),
            KeyedView::new("clock", caption(clock)),
        ];
        if let Some(id) = &self.header.container_id {
            rows.push(KeyedView::new("container", caption(&format!("ID {id}"))));
        }
        if self.header.severity != JournalSeverity::All {
            rows.push(KeyedView::new(
                "journal-severity",
                caption(&format!(
                    "{JOURNAL_SEVERITY_PREFIX}{}",
                    self.header.severity.label()
                )),
            ));
        }
        if let Some(boot) = &self.header.boot {
            rows.push(KeyedView::new(
                "journal-boot",
                caption(&format!("{JOURNAL_BOOT_PREFIX}{}", boot.as_str())),
            ));
        }
        if let Some(line) = self.document.opened_entry {
            let number = self.header.dropped + line + 1;
            rows.push(KeyedView::new(
                "opened-entry",
                caption(&format!("Opened at line {number}")),
            ));
        }
        if let Some(timestamp) = self.opened_timestamp {
            rows.push(KeyedView::new(
                "opened-timestamp",
                caption(&format!(
                    "Opened at timestamp {}",
                    timestamp.with_timezone(&Local).to_rfc3339()
                )),
            ));
        }
        rows.extend(self.document.view(
            "SSH log snapshot",
            "No log entries in this snapshot",
            export_idle,
            ctx,
        ));
        StackPanel::new().spacing(5.0).keyed_children(rows)
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_health_log(
        &mut self,
        path: PathBuf,
        location: Option<LogLocation>,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        self.load_saved_health_log(
            None,
            move |cancel| Loaded::open(path, location, cancel),
            ctx,
        );
    }

    pub(in crate::app::health) fn inspect_saved_health_log(
        &mut self,
        browser: Box<log_comparison::Browser>,
        entry: Entry,
        ctx: &ComponentContext<Self>,
    ) {
        self.load_saved_health_log(
            Some(browser),
            move |cancel| Loaded::inspect(entry, cancel),
            ctx,
        );
    }

    fn load_saved_health_log(
        &mut self,
        comparison: Option<Box<log_comparison::Browser>>,
        load: impl FnOnce(&TransferCancel) -> anyhow::Result<Loaded> + Send + 'static,
        ctx: &ComponentContext<Self>,
    ) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.saved = Some(saved::ViewState::Log(State {
            phase: Phase::Loading(Pending {
                ticket: ticket.clone(),
                cancel: cancel.clone(),
            }),
            comparison: comparison.map(|browser| (ticket.clone(), browser)),
        }));
        let rejected = loaded(
            ticket.clone(),
            Err("SSH log snapshot worker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    load(&cancel)
                        .map(|snapshot| Some(Box::new(snapshot)))
                        .map_err(|error| format!("{error:#}"))
                };
                loaded(ticket, result)
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn return_to_log_comparison(&mut self, ticket: &Arc<()>) {
        if let Some(saved::ViewState::Log(state)) = &mut self.health.saved
            && state
                .comparison
                .as_ref()
                .is_some_and(|(current, _)| Arc::ptr_eq(current, ticket))
            && let Some((_, browser)) = state.comparison.take()
        {
            self.health.saved = Some(saved::ViewState::LogComparison(
                log_comparison::State::Ready(browser),
            ));
        }
    }

    pub(in crate::app::health) fn saved_health_log_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control
            .finish_with(&ticket, &result, |receipt, loaded| {
                if let Some(entry) = &loaded.entry {
                    receipt["line"] = (loaded.header.dropped + entry.index + 1).into();
                    if let Some(timestamp) = entry.timestamp {
                        receipt["timestamp"] = timestamp.with_timezone(&Local).to_rfc3339().into();
                    }
                }
            });
        let Some(saved::ViewState::Log(state)) = &mut self.health.saved else {
            return;
        };
        if !matches!(&state.phase, Phase::Loading(pending) if Arc::ptr_eq(&pending.ticket, &ticket))
        {
            return;
        }
        let mut remember = None;
        state.phase = match result {
            Ok(Some(loaded)) => {
                let Loaded {
                    path,
                    header,
                    snapshot,
                    entry,
                } = *loaded;
                if state.comparison.is_none() {
                    remember = Some(path.clone());
                }
                let mut document = Document::new(snapshot);
                document.opened_entry = entry.as_ref().map(|entry| entry.index);
                Phase::Ready(Box::new(Ready {
                    path,
                    header,
                    document,
                    opened_timestamp: entry.and_then(|entry| entry.timestamp),
                }))
            }
            Ok(None) => Phase::Failed("Opening the SSH log snapshot was canceled".into()),
            Err(error) => Phase::Failed(error),
        };
        if let Some(path) = remember {
            self.remember_diagnostic(DiagnosticKind::HealthLog, [path], ctx);
        }
    }
}

fn loaded(ticket: Arc<()>, result: Result<Option<Box<Loaded>>, String>) -> Message {
    Message::Health(crate::app::health::Action::SavedLogLoaded(ticket, result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[test]
    fn inspection_uses_the_original_file_and_accounts_for_dropped_lines() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("snapshot.txt");
        let mut file = File::create(&path)?;
        writeln!(
            file,
            "w11term SSH log snapshot\nSSH dev@example:22\nSystem journal\nRetained live output\nOriginal log timestamps\n2 earlier live lines dropped\n"
        )?;
        for number in 1..=100 {
            writeln!(file, "Captured entry {number}")?;
        }
        drop(file);
        let (source, header) = open_snapshot_file(&path)?;
        fs::rename(&path, directory.path().join("original.txt"))?;
        fs::write(&path, "Replacement contents")?;

        let loaded = Loaded::inspect(
            Entry {
                path,
                source: Arc::new(source),
                header,
                number: 42,
            },
            &TransferCancel::default(),
        )?;
        let entry = loaded.entry.context("Missing the compared entry")?;
        assert_eq!(entry.index, 39);
        assert!(entry.timestamp.is_none());
        let document = Document::new(loaded.snapshot);
        assert_eq!(document.first, 36);
        assert_eq!(document.line(39), Some("Captured entry 40"));
        assert_eq!(document.snapshot.len(), 100);
        Ok(())
    }
}
