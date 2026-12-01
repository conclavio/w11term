use super::*;
use anyhow::Context;
use w11term::sftp::TransferCancel;

pub enum Action {
    Expand(Arc<()>, bool),
    Pick(Arc<()>, usize),
    Loaded(Arc<()>, Result<Option<Arc<Report>>, String>),
}

#[derive(Clone, Default)]
pub(super) struct Relink {
    expanded: bool,
    pending: Option<Arc<Pending>>,
    status: Option<String>,
    changed: bool,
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
    message(super::Action::Relink(action))
}

impl Relink {
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn changed(&self) -> bool {
        self.changed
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
                rows.push(KeyedView::new(
                    format!("source-{index}"),
                    Grid::new()
                        .columns([GridLength::Star(1.0), GridLength::Auto])
                        .column_spacing(6.0)
                        .children((
                            StackPanel::new().spacing(2.0).children((
                                caption(&label).text_wrapping(TextWrapping::Wrap),
                                metadata,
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
    pub(super) fn health_timeline_relink_action(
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
                browser.relink.expanded = expanded;
            }
            Action::Pick(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.relink.busy()
                    && browser.report.can_relink(index) =>
            {
                let Some(owner) = self.keyboard.hwnd().map(|hwnd| hwnd.0 as usize) else {
                    return;
                };
                let report = browser.report.clone();
                let ticket = Arc::new(());
                let cancel = TransferCancel::default();
                let previous = report.files[index].path.clone();
                browser.relink.status = Some("Locating SSH log snapshot…".into());
                browser.relink.pending = Some(Arc::new(Pending {
                    ticket: ticket.clone(),
                    index,
                    cancel: cancel.clone(),
                }));
                let rejected = event(Action::Loaded(
                    ticket.clone(),
                    Err("SSH log snapshot worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let locate = || -> anyhow::Result<_> {
                            let picked = file_picker::pick(
                                owner,
                                file_picker::Purpose::RelinkLogTimelineSource(previous),
                            )?;
                            let Some(picked) = picked.filter(|_| !cancel.is_cancelled()) else {
                                return Ok(None);
                            };
                            let report = report
                                .relinked(index, picked.path, &cancel)
                                .context("Could not relink SSH log snapshot")?;
                            Ok(Some(Arc::new(report)))
                        };
                        event(Action::Loaded(
                            ticket,
                            locate().map_err(|error| format!("{error:#}")),
                        ))
                    },
                    rejected,
                );
            }
            Action::Loaded(ticket, result) => {
                let Some(pending) = browser
                    .relink
                    .pending
                    .take_if(|pending| Arc::ptr_eq(&ticket, &pending.ticket))
                else {
                    return;
                };
                let index = pending.index;
                browser.relink.status = match result {
                    Ok(Some(report)) => {
                        let path = &report.files[index].path;
                        browser.relink.changed |= browser.report.files[index].path != *path;
                        let status = format!("SSH log snapshot linked · {}", path.display());
                        browser.report = report;
                        Some(status)
                    }
                    Ok(None) => None,
                    Err(error) => Some(error),
                };
            }
            _ => {}
        }
    }
}
