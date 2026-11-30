use super::*;
use std::{
    fs::{File, OpenOptions},
    io::BufReader,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use w11term::{
    diagnostic_history::Kind as DiagnosticKind,
    ssh::health::log_snapshot::{
        Clock, Header, JOURNAL_BOOT_PREFIX, JOURNAL_SEVERITY_PREFIX, MAX_BYTES, Scope,
    },
};
use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

pub(in crate::app::health) const TITLE: &str = "Saved SSH log snapshot";

pub struct Loaded {
    path: PathBuf,
    header: Header,
    snapshot: Snapshot,
}

impl Loaded {
    fn open(path: PathBuf, cancel: &TransferCancel) -> anyhow::Result<Self> {
        let (file, header) = open_snapshot_file(&path)?;
        let disk = disk::Snapshot::reopen(file, header.body_offset, cancel)?;
        anyhow::ensure!(
            header.dropped.checked_add(disk.len).is_some(),
            "The SSH log snapshot line count is out of range"
        );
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
        })
    }
}

pub(in crate::app::health) fn open_snapshot_file(path: &Path) -> anyhow::Result<(File, Header)> {
    // Allow renames while preventing changes to the file being read.
    let file = OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_DELETE).0)
        .open(path)
        .context("Opening the SSH log snapshot")?;
    let metadata = file.metadata()?;
    anyhow::ensure!(metadata.is_file(), "Choose a regular SSH log snapshot file");
    anyhow::ensure!(
        metadata.len() <= MAX_BYTES,
        "The SSH log snapshot exceeds its byte limit"
    );
    let header = Header::read(&mut BufReader::new(&file))?;
    Ok((file, header))
}

pub(in crate::app::health) struct State(Phase);

enum Phase {
    Loading(Pending),
    Ready(Box<Ready>),
    Failed(String),
}

struct Ready {
    path: PathBuf,
    header: Header,
    document: Document,
}

impl State {
    pub(super) fn export_source(&self) -> Option<(&Header, &Document)> {
        match &self.0 {
            Phase::Ready(ready) => Some((&ready.header, &ready.document)),
            _ => None,
        }
    }

    pub(in crate::app::health) fn pending(&self) -> Option<Arc<()>> {
        match &self.0 {
            Phase::Loading(pending) => Some(pending.ticket.clone()),
            _ => None,
        }
    }

    pub(in crate::app::health) fn can_search(&self) -> bool {
        matches!(&self.0, Phase::Ready(ready) if ready.document.can_search())
    }

    pub(in crate::app::health) fn update(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if let Phase::Ready(ready) = &mut self.0 {
            ready.document.update(visit, action, ctx);
        }
    }

    pub(in crate::app::health) fn view(
        &self,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let body = match &self.0 {
            Phase::Loading(_) => caption("Indexing SSH log snapshot…").into(),
            Phase::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Phase::Ready(ready) => ready.view(export_idle, ctx),
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().margin(10.0).content(diagnostics::header(
                    TITLE,
                    "Close saved SSH log snapshot",
                    ctx.callback(|_| Message::Health(crate::app::health::Action::Close)),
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
            Scope::Range(range) => super::super::history::range_caption(range),
        };
        let clock = match self.header.clock {
            Clock::Windows => "Saved timestamps · Exporting machine’s Windows time",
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
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.saved = Some(saved::ViewState::Log(State(Phase::Loading(Pending {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        }))));
        let rejected = loaded(
            ticket.clone(),
            Err("SSH log snapshot worker unavailable".into()),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    Loaded::open(path, &cancel)
                        .map(|snapshot| Some(Box::new(snapshot)))
                        .map_err(|error| format!("{error:#}"))
                };
                loaded(ticket, result)
            },
            rejected,
        );
    }

    pub(in crate::app::health) fn saved_health_log_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control.finish(&ticket, &result);
        if !matches!(&self.health.saved, Some(saved::ViewState::Log(State(Phase::Loading(pending))))
            if Arc::ptr_eq(&pending.ticket, &ticket))
        {
            return;
        }
        let phase = match result {
            Ok(Some(loaded)) => {
                let Loaded {
                    path,
                    header,
                    snapshot,
                } = *loaded;
                self.remember_diagnostic(DiagnosticKind::HealthLog, [path.clone()], ctx);
                Phase::Ready(Box::new(Ready {
                    path,
                    header,
                    document: Document::new(snapshot),
                }))
            }
            Ok(None) => Phase::Failed("Opening the SSH log snapshot was canceled".into()),
            Err(error) => Phase::Failed(error),
        };
        self.health.saved = Some(saved::ViewState::Log(State(phase)));
    }
}

fn loaded(ticket: Arc<()>, result: Result<Option<Box<Loaded>>, String>) -> Message {
    Message::Health(crate::app::health::Action::SavedLogLoaded(ticket, result))
}
