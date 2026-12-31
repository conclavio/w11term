use super::*;
use std::{io::BufWriter, path::PathBuf};
pub(super) use title_tools::toolbar_button as comparison_button;
use w11term::diagnostic_history::Kind;

use super::resource_history::saved_view;
use w11term::ssh::health::saved as document;
pub(in crate::app) use w11term::ssh::health::saved::artifact_kind;

mod section_review;

const TITLE: &str = "Saved SSH Health snapshot";
const COMPARISON_TITLE: &str = "SSH Health snapshot comparison";
const EXPORT: &str = "Export comparison as Markdown…";
const SAVE_COMPARISON: &str = "Save reopenable SSH Health comparison…";
const CHANGES_ONLY: &str = "Changes only";

enum Source {
    Snapshot(PathBuf),
    Archive(PathBuf),
    Comparison {
        before: PathBuf,
        after: Option<PathBuf>,
    },
}

pub struct Loaded {
    source: Source,
    document: Arc<document::Document>,
}

impl Loaded {
    fn new(source: Source, document: document::Document) -> Box<Self> {
        Box::new(Self {
            source,
            document: Arc::new(document),
        })
    }

    fn live_comparison(&self) -> bool {
        matches!(self.source, Source::Comparison { after: None, .. })
    }
}

pub(super) enum ViewState {
    DockerUsage(saved_docker_usage::State),
    GroupHealth(group_saved::State),
    Handles(process_handles::review::State),
    History(saved_view::State),
    HistoryComparison(history_comparison::State),
    Log(inventory::saved_log::State),
    LogComparison(log_comparison::State),
    LogTimeline(log_timeline::State),
    OomComparison(oom_comparison::State),
    ProcessMemory(process_inspection::review::State),
    ProcessStorageHistory(process_storage_history::State),
    Loading {
        ticket: Arc<()>,
        comparison: bool,
    },
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        expanded: Vec<bool>,
        changes_only: bool,
    },
    Failed {
        error: String,
        comparison: bool,
    },
}

impl ViewState {
    fn ready(visit: Arc<()>, loaded: Box<Loaded>) -> Self {
        let expanded = vec![false; loaded.document.sections.len()];
        Self::Ready {
            visit,
            loaded,
            expanded,
            changes_only: false,
        }
    }

    pub(super) fn inspection_visit(&self) -> Option<&Arc<()>> {
        match self {
            Self::History(state) => state.recording_visit(),
            Self::ProcessMemory(state) => state.recording_visit(),
            Self::ProcessStorageHistory(state) => state.inspection_visit(),
            Self::DockerUsage(state) => state.captured_recording_visit(),
            _ => None,
        }
    }

    pub(super) fn back_message(&self, log_origin: Option<log_comparison::Origin>) -> Message {
        // A comparison can own a suspended recording. Return to that
        // recording before leaving its inspection or returning to Diagnostics.
        let back = match self {
            Self::HistoryComparison(state) => state.comparison_back(),
            Self::ProcessMemory(state) => state.comparison_back(),
            Self::ProcessStorageHistory(state) => state.comparison_back(),
            _ => None,
        };
        if let Some(back) = back {
            return back;
        }
        // The comparison keeps its own origin while inspecting a source
        // entry. Only step out of the view that is currently visible.
        if let Self::Log(state) = self
            && let Some(ticket) = state.return_ticket()
        {
            Message::Health(Action::ReturnFromSavedLog(ticket.clone()))
        } else if let Self::LogComparison(_) = self
            && let Some(origin) = log_origin
        {
            Message::Health(Action::LogComparison(
                log_comparison::Action::ReturnToSource(origin),
            ))
        } else if let Some(visit) = self.inspection_visit() {
            recording::message(recording::Action::ReturnFromInspection(visit.clone()))
        } else if let Self::Ready { visit, loaded, .. } = self
            && loaded.live_comparison()
        {
            Message::Health(Action::ReturnFromLiveComparison(visit.clone()))
        } else {
            Message::Diagnostics(diagnostics::Action::Open)
        }
    }

    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::DockerUsage(state) => state.pending(),
            Self::GroupHealth(state) => state.pending(),
            Self::Handles(state) => state.pending(),
            Self::History(state) => state.pending(),
            Self::HistoryComparison(state) => state.pending(),
            Self::Log(state) => state.pending(),
            Self::LogComparison(state) => state.pending(),
            Self::LogTimeline(state) => state.pending(),
            Self::OomComparison(state) => state.pending(),
            Self::ProcessMemory(state) => state.pending(),
            Self::ProcessStorageHistory(state) => state.pending(),
            Self::Loading { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        let comparison = match self {
            Self::DockerUsage(state) => return state.title(),
            Self::GroupHealth(state) => return state.title(),
            Self::Handles(state) => return state.title(),
            Self::History(state) => return state.title(),
            Self::HistoryComparison(_) => return history_comparison::TITLE,
            Self::Log(_) => return inventory::saved_log::TITLE,
            Self::LogComparison(_) => return log_comparison::TITLE,
            Self::LogTimeline(_) => return log_timeline::TITLE,
            Self::OomComparison(_) => return oom_comparison::TITLE,
            Self::ProcessMemory(state) => return state.title(),
            Self::ProcessStorageHistory(state) => return state.title(),
            Self::Loading { comparison, .. } | Self::Failed { comparison, .. } => *comparison,
            Self::Ready { loaded, .. } => loaded.document.after.is_some(),
        };
        if comparison { COMPARISON_TITLE } else { TITLE }
    }

    pub(super) fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let export_idle = app.export.pending.is_none();
        let session = app.triage_session();
        if let Self::DockerUsage(state) = self {
            return state.view(app, export_idle, ctx);
        }
        if let Self::GroupHealth(state) = self {
            return state.view(app, ctx);
        }
        if let Self::Handles(state) = self {
            return state.view(export_idle, ctx);
        }
        if let Self::History(state) = self {
            return state.view(export_idle, app, ctx);
        }
        if let Self::HistoryComparison(state) = self {
            return state.view(export_idle, app, ctx);
        }
        if let Self::Log(state) = self {
            return state.view(export_idle, ctx);
        }
        if let Self::LogComparison(state) = self {
            return state.view(export_idle, app.health.log_comparison_origin, ctx);
        }
        if let Self::LogTimeline(state) = self {
            return state.view(export_idle, app, ctx);
        }
        if let Self::OomComparison(state) = self {
            return state.view(export_idle, ctx);
        }
        if let Self::ProcessMemory(state) = self {
            return state.view(export_idle, app.can_start_analysis(), session, ctx);
        }
        if let Self::ProcessStorageHistory(state) = self {
            return state.view(export_idle, app.can_start_analysis(), session, ctx);
        }
        let mut action = None;
        let mut back = None;
        let body = match self {
            Self::DockerUsage(_)
            | Self::GroupHealth(_)
            | Self::Handles(_)
            | Self::History(_)
            | Self::HistoryComparison(_)
            | Self::Log(_)
            | Self::LogComparison(_)
            | Self::LogTimeline(_)
            | Self::OomComparison(_)
            | Self::ProcessMemory(_)
            | Self::ProcessStorageHistory(_) => unreachable!(),
            Self::Loading { .. } => caption("Opening saved SSH Health data…").into(),
            Self::Failed { error, .. } => caption(&document::display(error)).into(),
            Self::Ready {
                visit,
                loaded,
                expanded,
                changes_only,
            } => {
                let document = &loaded.document;
                let mut rows = Vec::new();
                if let Source::Snapshot(path) = &loaded.source {
                    rows.push(KeyedView::new(
                        "snapshot",
                        metadata(&document.header, &path.to_string_lossy(), "", true),
                    ));
                } else if let (Some(comparison), Some(archive)) =
                    (&document.after, &document.archive)
                {
                    let [mut before_label, mut after_label] = archive.names();
                    match &loaded.source {
                        Source::Comparison { before, after } => {
                            before_label = before.to_string_lossy().into_owned();
                            if let Some(after) = after {
                                after_label = after.to_string_lossy().into_owned();
                            }
                        }
                        Source::Archive(path) => rows.push(KeyedView::new(
                            "comparison-file",
                            caption(&document::display(&path.to_string_lossy())),
                        )),
                        Source::Snapshot(_) => (),
                    }
                    if loaded.live_comparison() {
                        let return_visit = visit.clone();
                        back = Some((
                            "Return to SSH Health",
                            ctx.callback(move |_| {
                                Message::Health(Action::ReturnFromLiveComparison(
                                    return_visit.clone(),
                                ))
                            }),
                        ));
                    }
                    let save_visit = visit.clone();
                    let export_visit = visit.clone();
                    action = Some(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .children((
                                comparison_button(
                                    SAVE_COMPARISON,
                                    "\u{e74e}",
                                    export_idle,
                                    ctx.callback(move |_| {
                                        Message::Health(Action::SaveComparisonArchive(
                                            save_visit.clone(),
                                        ))
                                    }),
                                ),
                                comparison_button(
                                    EXPORT,
                                    "\u{e72d}",
                                    export_idle,
                                    ctx.callback(move |_| {
                                        Message::Health(Action::ExportSavedComparison(
                                            export_visit.clone(),
                                        ))
                                    }),
                                ),
                            )),
                    );
                    let filter_visit = visit.clone();
                    rows.extend([
                        KeyedView::new(
                            "changes-only",
                            CheckBox::new()
                                .automation_name(CHANGES_ONLY)
                                .is_checked(*changes_only)
                                .on_is_checked_changed(ctx.callback(move |checked| {
                                    Message::Health(Action::SavedChangesOnly(
                                        filter_visit.clone(),
                                        checked,
                                    ))
                                }))
                                .content(CHANGES_ONLY),
                        ),
                        KeyedView::new(
                            "before",
                            metadata(&document.header, &before_label, "Before · ", false),
                        ),
                        KeyedView::new(
                            "after",
                            metadata(&comparison.header, &after_label, "After · ", false),
                        ),
                    ]);
                    if !comparison.same_endpoint {
                        rows.push(KeyedView::new(
                            "endpoints",
                            caption("Different SSH endpoints"),
                        ));
                    }
                }
                let mut sections = document
                    .sections
                    .iter()
                    .enumerate()
                    .filter(|(_, section)| {
                        !*changes_only
                            || section.changes.as_ref().is_some_and(document::Changes::any)
                    })
                    .peekable();
                if sections.peek().is_none() {
                    rows.push(KeyedView::new(
                        "no-changes",
                        caption("No differences in the readings"),
                    ));
                }
                let follow_up = app.health_section_follow_up(visit);
                let can_review = export_idle && app.can_start_analysis();
                rows.extend(sections.map(|(index, section)| {
                    let visit = visit.clone();
                    let content = if expanded[index] {
                        let filtered = *changes_only;
                        let action = |route| {
                            let origin = visit.clone();
                            ctx.callback(move |_| {
                                Message::Health(Action::ReviewSavedSection(
                                    origin.clone(),
                                    index,
                                    filtered,
                                    route,
                                ))
                            })
                        };
                        let review = comparison_button(
                            &format!("Review {} section", section.title),
                            "\u{e8f2}",
                            can_review,
                            action(None),
                        );
                        let tools = if let Some((target, enabled)) = follow_up {
                            let attach = comparison_button(
                                &format!("Attach {} section to follow-up", section.title),
                                "\u{e723}",
                                can_review && enabled,
                                action(Some(target)),
                            );
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(4.0)
                                .children((attach, review))
                        } else {
                            review
                        };
                        StackPanel::new()
                            .spacing(4.0)
                            .children((tools, section_rows(section, filtered)))
                    } else {
                        View::empty()
                    };
                    KeyedView::new(
                        section.title,
                        Expander::new()
                            .automation_name(section.title)
                            .horizontal_alignment(HorizontalAlignment::Stretch)
                            .is_expanded(expanded[index])
                            .on_is_expanded_changed(ctx.callback(move |open| {
                                Message::Health(Action::SavedExpanded(visit.clone(), index, open))
                            }))
                            .slots([
                                SlotView::new(
                                    ExpanderSlot::Header,
                                    detail(section.title, &section.summary),
                                ),
                                SlotView::new(ExpanderSlot::Content, content),
                            ]),
                    )
                }));
                StackPanel::new().spacing(6.0).keyed_children(rows)
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        self.title(),
                        if self.title() == COMPARISON_TITLE {
                            "Close SSH Health snapshot comparison"
                        } else {
                            "Close saved SSH Health snapshot"
                        },
                        ctx.callback(|_| Message::Health(Action::Close)),
                        action,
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

fn changed_rows(section: &document::Section, changes_only: bool) -> Option<Arc<[usize]>> {
    section
        .changes
        .as_ref()
        .filter(|_| changes_only)
        .map(|changes| changes.rows.clone())
}

fn section_rows(section: &document::Section, changes_only: bool) -> View {
    let changed = changed_rows(section, changes_only);
    let data = section.rows.clone();
    let count = changed.as_ref().map_or(data.len(), |rows| rows.len());
    if count == 0 {
        return View::empty();
    }
    let row_index = move |index| changed.as_ref().map_or(index, |rows| rows[index]);
    ItemsRepeater::new()
        .virtual_source(VirtualSource::new(
            u64::from(changes_only),
            count,
            row_index.clone(),
            move |index| {
                let (label, reading) = &data[row_index(index)];
                detail(label, reading)
            },
        ))
        .into()
}

fn metadata(header: &document::Header, source: &str, prefix: &str, include_host: bool) -> View {
    let sample = if header.stale {
        "Stale · Sampled"
    } else {
        "Sampled"
    };
    let mut rows = vec![
        KeyedView::new("endpoint", caption(&format!("{prefix}{}", header.endpoint))),
        KeyedView::new("path", caption(&document::display(source))),
        KeyedView::new(
            "sample",
            caption(&format!("{prefix}{sample} {}", header.sampled_at)),
        ),
    ];
    if include_host {
        rows.push(KeyedView::new("host", caption(&header.host_summary)));
    }
    if let Some(previous) = &header.previous_sampled_at {
        rows.push(KeyedView::new(
            "previous",
            caption(&format!("{prefix}Previous sample {previous}")),
        ));
    }
    StackPanel::new().spacing(4.0).keyed_children(rows)
}

impl TerminalApp {
    pub(super) fn compare_live_health(
        &mut self,
        source: flame_graph::Connection,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() || self.health.baseline_picker.is_some() {
            return;
        }
        let Some((report, owner)) = self.freeze_health_reading(source).zip(self.keyboard.hwnd())
        else {
            return;
        };
        let owner = owner.0 as usize;
        let ticket = Arc::new(());
        self.health.baseline_error = None;
        self.health.baseline_picker = Some(ticket.clone());
        let rejected = Message::Health(Action::LiveComparisonLoaded(
            ticket.clone(),
            Err("SSH Health comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let load = || -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let Some(selection) =
                        file_picker::pick(owner, file_picker::Purpose::OpenHealthBaseline)?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let before = selection.path;
                    let document = document::Document::compare_with_live(&before, &report)?;
                    Ok(Some(Loaded::new(
                        Source::Comparison {
                            before,
                            after: None,
                        },
                        document,
                    )))
                };
                Message::Health(Action::LiveComparisonLoaded(
                    ticket,
                    load().map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    pub(super) fn live_health_comparison_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        if !self
            .health
            .baseline_picker
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
        {
            return;
        }
        self.health.baseline_picker = None;
        match result {
            Ok(Some(loaded)) => {
                if let Source::Comparison { before, .. } = &loaded.source {
                    self.remember_diagnostic(Kind::HealthSnapshot, [before.clone()], ctx);
                }
                self.health.pending = None;
                self.health.saved = Some(ViewState::ready(ticket, loaded));
            }
            Ok(None) => {}
            Err(error) => {
                self.health.baseline_error = Some(format!(
                    "Could not compare SSH Health · {}",
                    document::display(&error)
                ))
            }
        }
    }

    pub(super) fn return_from_live_comparison(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(ViewState::Ready {
            visit: current,
            loaded,
            ..
        }) = &self.health.saved
            && Arc::ptr_eq(current, visit)
            && loaded.live_comparison()
        {
            // A detached analysis tab has no SSH session. Return an explicit
            // Back action to the frozen reading's still-connected pane.
            if matches!(
                self.tabs.active().map(|tab| &tab.page),
                Some(Page::OpenRouter(_))
            ) && let Some(source) = self.health.connection
                && self
                    .history_log_session(source.pane, source.generation)
                    .is_some()
                && let Some(id) = self.tab_for_pane(source.pane)
                && self.incoming.is_none()
                && !self.existing_destination_blocked()
                && self.tabs.select(id)
            {
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            self.health.saved = None;
            self.health.refresh_live_sample();
        }
    }

    pub(in crate::app) fn open_saved_health_snapshot(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_health(Source::Snapshot(path), ctx);
    }

    pub(in crate::app) fn open_archived_health_comparison(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_health(Source::Archive(path), ctx);
    }

    pub(in crate::app) fn compare_saved_health_snapshots(
        &mut self,
        [before, after]: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_health(
            Source::Comparison {
                before,
                after: Some(after),
            },
            ctx,
        );
        true
    }

    fn begin_saved_health(&mut self, source: Source, ctx: &ComponentContext<Self>) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(ViewState::Loading {
            ticket: ticket.clone(),
            comparison: !matches!(source, Source::Snapshot(_)),
        });
        let rejected = Message::Health(Action::SavedLoaded(
            ticket.clone(),
            Err("SSH Health snapshot worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    let document = match &source {
                        Source::Snapshot(path) => document::Document::open(path),
                        Source::Archive(path) => document::Document::open_archive(path),
                        Source::Comparison {
                            before,
                            after: Some(after),
                        } => document::Document::compare(before, after),
                        Source::Comparison { after: None, .. } => {
                            Err(anyhow::anyhow!("An After SSH Health snapshot is required"))
                        }
                    };
                    document
                        .map(|document| Some(Loaded::new(source, document)))
                        .map_err(|error| format!("{error:#}"))
                };
                Message::Health(Action::SavedLoaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn health_snapshot_loaded(
        &mut self,
        ticket: Arc<()>,
        result: Result<Option<Box<Loaded>>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        self.diagnostic_control.finish(&ticket, &result);
        let Some(ViewState::Loading {
            ticket: pending,
            comparison,
        }) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(pending, &ticket) {
            return;
        }
        let comparison = *comparison;
        self.health.saved = Some(match result {
            Ok(Some(loaded)) => {
                match &loaded.source {
                    Source::Snapshot(path) => {
                        self.remember_diagnostic(Kind::HealthSnapshot, [path.clone()], ctx);
                    }
                    Source::Archive(path) => {
                        self.remember_diagnostic(Kind::HealthComparison, [path.clone()], ctx);
                    }
                    Source::Comparison { before, after } => {
                        self.remember_diagnostic(Kind::HealthSnapshot, [before.clone()], ctx);
                        if let Some(after) = after {
                            self.remember_diagnostic(Kind::HealthSnapshot, [after.clone()], ctx);
                            self.remember_diagnostic_comparison(
                                Kind::HealthSnapshot,
                                [vec![before.clone()], vec![after.clone()]],
                                ctx,
                            );
                        }
                    }
                }
                ViewState::ready(ticket, loaded)
            }
            Ok(None) => ViewState::Failed {
                error: "Opening saved SSH Health data was canceled.".into(),
                comparison,
            },
            Err(error) => ViewState::Failed { error, comparison },
        });
    }

    fn health_comparison_document(&self, visit: &Arc<()>) -> Option<&Arc<document::Document>> {
        let Some(ViewState::Ready {
            visit: current,
            loaded,
            ..
        }) = &self.health.saved
        else {
            return None;
        };
        (self.health.open && Arc::ptr_eq(current, visit)).then_some(&loaded.document)
    }

    pub(super) fn save_health_comparison_archive(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(archive) = self
            .health_comparison_document(visit)
            .and_then(|document| document.archive.clone())
        else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::SshHealthComparisonArchive,
            move |file| archive.write(BufWriter::new(file)),
            ctx,
        );
    }

    pub(super) fn export_saved_health_comparison(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(document) = self.health_comparison_document(visit).cloned() else {
            return;
        };
        if document.archive.is_none() {
            return;
        }
        self.begin_text_export(
            text_export::Subject::SshHealthComparison,
            move |file| document.write_comparison_markdown(BufWriter::new(file), false),
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_back_uses_the_visible_comparisons_origin_even_if_capture_failed() {
        use log_comparison::{Action::ReturnToSource, Origin, State};
        let comparison = ViewState::LogComparison(State::Failed("Journal unavailable".into()));
        for origin in [
            Origin::ServiceRuns,
            Origin::HealthPeaks,
            Origin::Triage {
                borrowed_health: true,
            },
            Origin::DockerSamples,
            Origin::WatchRounds,
        ] {
            assert!(matches!(
                comparison.back_message(Some(origin)),
                Message::Health(Action::LogComparison(ReturnToSource(actual))) if actual == origin
            ));
        }
        assert!(matches!(
            comparison.back_message(None),
            Message::Diagnostics(diagnostics::Action::Open)
        ));
        let other = ViewState::Failed {
            error: String::new(),
            comparison: false,
        };
        assert!(matches!(
            other.back_message(Some(Origin::ServiceRuns)),
            Message::Diagnostics(diagnostics::Action::Open)
        ));
    }
}
