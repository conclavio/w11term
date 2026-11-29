use super::*;
use std::{io::BufWriter, path::PathBuf};
use w11term::diagnostic_history::Kind;

mod document;
pub(in crate::app) use document::recognizes;

const TITLE: &str = "Saved SSH Health snapshot";
const COMPARISON_TITLE: &str = "SSH Health snapshot comparison";
const EXPORT: &str = "Export comparison as Markdown…";
const CHANGES_ONLY: &str = "Changes only";

enum Source {
    Snapshot(PathBuf),
    Comparison([PathBuf; 2]),
}

pub struct Loaded {
    source: Source,
    document: Arc<document::Document>,
}

pub(super) enum ViewState {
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
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading { ticket, .. } => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        let comparison = match self {
            Self::Loading { comparison, .. } | Self::Failed { comparison, .. } => *comparison,
            Self::Ready { loaded, .. } => loaded.document.after.is_some(),
        };
        if comparison { COMPARISON_TITLE } else { TITLE }
    }

    pub(super) fn view(&self, export_idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let mut action = None;
        let body = match self {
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
                match &loaded.source {
                    Source::Snapshot(path) => rows.push(KeyedView::new(
                        "snapshot",
                        metadata(&document.header, path, "", true),
                    )),
                    Source::Comparison([before, after]) => {
                        let export_visit = visit.clone();
                        action = Some(
                            title_tools::button(EXPORT)
                                .width(32.0)
                                .height(32.0)
                                .is_enabled(export_idle)
                                .on_click(ctx.callback(move |_| {
                                    Message::Health(Action::ExportSavedComparison(
                                        export_visit.clone(),
                                    ))
                                }))
                                .content(
                                    FontIcon::new()
                                        .glyph("\u{e74e}")
                                        .tooltip_with(title_tools::below(EXPORT)),
                                ),
                        );
                        let comparison = document.after.as_ref().expect("comparison header");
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
                                metadata(&document.header, before, "Before · ", false),
                            ),
                            KeyedView::new(
                                "after",
                                metadata(&comparison.header, after, "After · ", false),
                            ),
                        ]);
                        if !comparison.same_endpoint {
                            rows.push(KeyedView::new(
                                "endpoints",
                                caption("Different SSH endpoints"),
                            ));
                        }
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
                        caption("No differences in the saved readings"),
                    ));
                }
                rows.extend(sections.map(|(index, section)| {
                    let visit = visit.clone();
                    let content = if expanded[index] {
                        section_rows(section, *changes_only)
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
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

fn section_rows(section: &document::Section, changes_only: bool) -> View {
    let changed = section
        .changes
        .as_ref()
        .filter(|_| changes_only)
        .map(|changes| changes.rows.clone());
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

fn metadata(
    header: &document::Header,
    path: &std::path::Path,
    prefix: &str,
    include_host: bool,
) -> View {
    let sample = if header.stale {
        "Stale · Sampled"
    } else {
        "Sampled"
    };
    let mut rows = vec![
        KeyedView::new("endpoint", caption(&format!("{prefix}{}", header.endpoint))),
        KeyedView::new("path", caption(&document::display(&path.to_string_lossy()))),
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
    pub(in crate::app) fn open_saved_health_snapshot(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.begin_saved_health(Source::Snapshot(path), ctx);
    }

    pub(in crate::app) fn compare_saved_health_snapshots(
        &mut self,
        paths: [PathBuf; 2],
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.health.snapshot_ticket().is_some() {
            return false;
        }
        self.begin_saved_health(Source::Comparison(paths), ctx);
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
            comparison: matches!(source, Source::Comparison(_)),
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
                        Source::Comparison([before, after]) => {
                            document::Document::compare(before, after)
                        }
                    };
                    document
                        .map(|document| {
                            Some(Box::new(Loaded {
                                source,
                                document: Arc::new(document),
                            }))
                        })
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
                    Source::Comparison(paths) => {
                        for path in paths {
                            self.remember_diagnostic(Kind::HealthSnapshot, [path.clone()], ctx);
                        }
                        self.remember_diagnostic_comparison(
                            Kind::HealthSnapshot,
                            paths.clone().map(|path| vec![path]),
                            ctx,
                        );
                    }
                }
                let expanded = vec![false; loaded.document.sections.len()];
                ViewState::Ready {
                    visit: ticket,
                    loaded,
                    expanded,
                    changes_only: false,
                }
            }
            Ok(None) => ViewState::Failed {
                error: "Opening saved SSH Health data was canceled.".into(),
                comparison,
            },
            Err(error) => ViewState::Failed { error, comparison },
        });
    }

    pub(super) fn export_saved_health_comparison(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(ViewState::Ready {
            visit: current,
            loaded,
            ..
        }) = &self.health.saved
        else {
            return;
        };
        if !self.health.open || !Arc::ptr_eq(current, visit) {
            return;
        }
        let Source::Comparison(paths) = &loaded.source else {
            return;
        };
        let document = loaded.document.clone();
        let names = paths.each_ref().map(|path| {
            path.file_name()
                .map(|name| document::display(&name.to_string_lossy()))
                .unwrap_or_else(|| "Unnamed snapshot".into())
        });
        self.begin_text_export(
            text_export::Subject::SshHealthComparison,
            move |file| {
                document.write_comparison_markdown(
                    names.each_ref().map(String::as_str),
                    BufWriter::new(file),
                )
            },
            ctx,
        );
    }
}
