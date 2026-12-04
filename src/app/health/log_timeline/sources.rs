use super::*;
use anyhow::{Context, Result};
use std::{os::windows::fs::MetadataExt, path::Path};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::bookmarks::{Store, portable::Imported},
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

pub enum Action {
    Expand(Arc<()>, bool),
    Pick(Arc<()>, usize),
    Import(Arc<()>, usize),
    Finished(Arc<()>, Result<Option<Finished>, String>),
}

pub enum Finished {
    Relinked {
        report: Arc<Report>,
        has_bookmarks: bool,
    },
    Imported(Imported),
}

#[derive(Clone, Default)]
pub(super) struct Sources {
    expanded: bool,
    pending: Option<Arc<Pending>>,
    status: Option<String>,
    changed: bool,
    bookmarks: Vec<bool>,
}

struct Pending {
    ticket: Arc<()>,
    index: usize,
    cancel: TransferCancel,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn event(action: Action) -> Message {
    message(super::Action::Sources(action))
}

fn has_bookmarks(report: &Report, index: usize) -> bool {
    report.source_bookmark_path(index).is_some_and(|path| {
        path.symlink_metadata().is_ok_and(|info| {
            info.is_file() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
        })
    })
}

impl Sources {
    pub(super) fn saved(report: &Report, timeline: &Path) -> Self {
        let timeline = std::path::absolute(timeline).ok();
        let directory = timeline.as_deref().and_then(Path::parent);
        Self {
            // Restored bundles put the report, snapshots, and bookmarks together.
            // Opening a report need not query directories named by its source paths.
            bookmarks: report
                .files
                .iter()
                .enumerate()
                .map(|(index, source)| {
                    directory.is_some()
                        && source.path.parent() == directory
                        && has_bookmarks(report, index)
                })
                .collect(),
            ..Self::default()
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn changed(&self) -> bool {
        self.changed
    }

    fn can_import(&self, index: usize) -> bool {
        self.bookmarks.get(index).copied().unwrap_or_default()
    }

    fn start(
        &mut self,
        index: usize,
        status: &str,
        work: impl FnOnce(&TransferCancel) -> Result<Option<Finished>> + Send + 'static,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let ticket = Arc::new(());
        let cancel = TransferCancel::default();
        self.status = Some(status.into());
        self.pending = Some(Arc::new(Pending {
            ticket: ticket.clone(),
            index,
            cancel: cancel.clone(),
        }));
        let rejected = event(Action::Finished(
            ticket.clone(),
            Err("SSH log timeline source worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                event(Action::Finished(
                    ticket,
                    work(&cancel).map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        report: &Report,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let expansion = visit.clone();
        let rows = if self.expanded {
            let mut rows = Vec::new();
            if let Some(status) = &self.status {
                rows.push(KeyedView::new(
                    "relink-status",
                    caption(&visible(status, 1400)).text_wrapping(TextWrapping::Wrap),
                ));
            }
            for (index, source) in report.files.iter().enumerate() {
                let click = visit.clone();
                let label = visible(&source.path.to_string_lossy(), 280);
                let identity = source.endpoint.as_deref().zip(source.source.as_deref());
                let metadata = identity.map_or_else(View::empty, |(endpoint, source)| {
                    caption(&format!(
                        "{} · {}",
                        visible(endpoint, 140),
                        visible(source, 200)
                    ))
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
                });
                let button = if report.can_relink(index) {
                    Button::new()
                        .grid_column(1)
                        .automation_name(format!("Locate timeline source {}", index + 1))
                        .is_enabled(!self.busy())
                        .on_click(ctx.callback(move |_| event(Action::Pick(click.clone(), index))))
                        .content("Locate…")
                } else {
                    View::empty()
                };
                let import = if self.can_import(index) {
                    let visit = visit.clone();
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!(
                            "Import bookmarks for timeline source {}",
                            index + 1
                        ))
                        .is_enabled(!self.busy())
                        .on_click(
                            ctx.callback(move |_| event(Action::Import(visit.clone(), index))),
                        )
                        .content("Import bookmarks")
                } else {
                    View::empty()
                };
                rows.push(KeyedView::new(
                    format!("source-{index}"),
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(6.0)
                        .children((
                            StackPanel::new().spacing(2.0).children((
                                caption(&label).text_wrapping(TextWrapping::Wrap),
                                metadata,
                                import,
                            )),
                            button,
                        )),
                ));
            }
            rows
        } else {
            Vec::new()
        };
        Expander::new()
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .automation_name("Timeline sources")
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |open| event(Action::Expand(expansion.clone(), open))),
            )
            .slots([
                SlotView::new(ExpanderSlot::Header, caption("Timeline sources")),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(5.0).keyed_children(rows),
                ),
            ])
    }
}

impl TerminalApp {
    pub(super) fn health_timeline_source_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::LogTimeline(State::Ready(browser))) = &mut self.health.saved
        else {
            return;
        };
        if !matches!(browser.origin, Origin::Saved(_)) {
            return;
        }
        match action {
            Action::Expand(visit, expanded) if Arc::ptr_eq(&visit, &browser.visit) => {
                browser.sources.expanded = expanded;
            }
            Action::Pick(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.sources.busy()
                    && browser.report.can_relink(index) =>
            {
                let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
                    return;
                };
                let report = browser.report.clone();
                let previous = report.files[index].path.clone();
                browser.sources.start(
                    index,
                    "Locating SSH log snapshot…",
                    move |cancel| {
                        let picked = file_picker::pick(
                            owner,
                            file_picker::Purpose::RelinkLogTimelineSource(previous),
                        )?;
                        let Some(picked) = picked.filter(|_| !cancel.is_cancelled()) else {
                            return Ok(None);
                        };
                        let report = report
                            .relinked(index, picked.path, cancel)
                            .context("Could not relink SSH log snapshot")?;
                        let has_bookmarks = has_bookmarks(&report, index);
                        Ok(Some(Finished::Relinked {
                            report: Arc::new(report),
                            has_bookmarks,
                        }))
                    },
                    ctx,
                );
            }
            Action::Import(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.sources.busy()
                    && browser.sources.can_import(index) =>
            {
                let report = browser.report.clone();
                browser.sources.start(
                    index,
                    "Importing timeline bookmarks…",
                    move |cancel| {
                        let imported =
                            report.import_source_bookmarks(index, &Store::user()?, cancel)?;
                        Ok(Some(Finished::Imported(imported)))
                    },
                    ctx,
                );
            }
            Action::Finished(ticket, result) => {
                let Some(pending) = browser
                    .sources
                    .pending
                    .take_if(|pending| Arc::ptr_eq(&ticket, &pending.ticket))
                else {
                    return;
                };
                let index = pending.index;
                browser.sources.status = match result {
                    Ok(Some(Finished::Relinked {
                        report,
                        has_bookmarks,
                    })) => {
                        let path = &report.files[index].path;
                        browser.sources.changed |= browser.report.files[index].path != *path;
                        browser.sources.bookmarks[index] = has_bookmarks;
                        let status = format!("SSH log snapshot linked · {}", path.display());
                        browser.report = report;
                        browser.refresh_filter();
                        Some(status)
                    }
                    Ok(Some(Finished::Imported(imported))) => Some(format!(
                        "Imported {} · Already matched {} · Local labels kept {}",
                        imported.added, imported.unchanged, imported.conflicts
                    )),
                    Ok(None) => None,
                    Err(error) => Some(error),
                };
            }
            _ => {}
        }
    }
}
