use super::{GroupAction, WatchPair, *};
use crate::app::title_tools;
use std::io;
use w11term::ssh::health::group::watch::evidence::comparison::HostSelection;

const MENU: &str = "Export watch comparison";
const FULL: &str = "Export full comparison as Markdown…";
const SHOWN: &str = "Export shown hosts as Markdown…";
const ARCHIVE: &str = "Save watch comparison…";

#[derive(Clone, Copy)]
pub enum Export {
    Archive,
    Markdown,
    ShownHosts,
}

pub(super) fn button(
    visit: &Arc<()>,
    enabled: bool,
    can_save_archive: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<ExportMenu>(MenuInput {
        visit: visit.clone(),
        enabled,
        can_save_archive,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    visit: Arc<()>,
    enabled: bool,
    can_save_archive: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled
            && self.can_save_archive == other.can_save_archive
            && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let mut items = vec![MenuItem::item("full", FULL), MenuItem::item("shown", SHOWN)];
        if input.can_save_archive {
            items.extend([
                MenuItem::separator("reopenable"),
                MenuItem::item("archive", ARCHIVE),
            ]);
        }
        title_tools::button(MENU)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e72d}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    let format = match label.as_str() {
                        FULL => Export::Markdown,
                        SHOWN => Export::ShownHosts,
                        ARCHIVE => Export::Archive,
                        _ => return Message::ControlIdle,
                    };
                    Message::Health(super::super::super::Action::GroupSaved(
                        GroupAction::WatchExport(visit.clone(), format),
                    ))
                }),
            ))
    }
}

pub(in crate::app::health::group_saved) struct ExportRequest {
    comparison: Arc<WatchComparison>,
    report: Report,
}

enum Report {
    Archive,
    Markdown,
    ShownHosts {
        rows: Arc<[usize]>,
        query: String,
        evidence: HostEvidenceFilter,
        sort: HostSort,
    },
}

impl WatchPair {
    pub(in crate::app::health::group_saved) fn export_request(
        &self,
        format: Export,
    ) -> Option<ExportRequest> {
        if self.policy.waiting.is_some() {
            return None;
        }
        let comparison = self.comparison();
        let report = match format {
            Export::Archive if comparison.can_save_archive() => Report::Archive,
            Export::Archive => return None,
            Export::Markdown => Report::Markdown,
            Export::ShownHosts => Report::ShownHosts {
                rows: Arc::clone(&self.rows),
                query: self.host_query.clone(),
                evidence: self.evidence_filter,
                sort: self.host_sort,
            },
        };
        Some(ExportRequest { comparison, report })
    }
}

impl ExportRequest {
    pub(in crate::app::health::group_saved) fn start(
        self,
        app: &mut TerminalApp,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let subject = match &self.report {
            Report::Archive => text_export::Subject::SshGroupHealthWatchComparisonArchive,
            Report::Markdown => text_export::Subject::SshGroupHealthWatchComparisonMarkdown,
            Report::ShownHosts { .. } => {
                text_export::Subject::SshGroupHealthWatchShownHostsMarkdown
            }
        };
        app.begin_text_export(
            subject,
            move |file| match self.report {
                Report::Archive => self
                    .comparison
                    .write_archive(file)
                    .map_err(io::Error::other),
                Report::Markdown => self.comparison.write_markdown(file),
                Report::ShownHosts {
                    rows,
                    query,
                    evidence,
                    sort,
                } => self.comparison.write_shown_hosts_markdown(
                    file,
                    HostSelection {
                        indices: &rows,
                        query: &query,
                        evidence,
                        sort,
                    },
                ),
            },
            ctx,
        );
    }
}
