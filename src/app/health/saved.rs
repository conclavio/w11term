use super::*;
use std::path::PathBuf;
use w11term::diagnostic_history::Kind;

mod document;
pub(in crate::app) use document::recognizes;

pub(in crate::app) const TITLE: &str = "Saved SSH Health snapshot";

pub struct Loaded {
    path: PathBuf,
    document: document::Document,
}

pub(super) enum ViewState {
    Loading(Arc<()>),
    Ready {
        visit: Arc<()>,
        loaded: Box<Loaded>,
        expanded: [bool; document::SECTIONS],
    },
    Failed(String),
}

impl ViewState {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let body = match self {
            Self::Loading(_) => caption("Opening SSH Health snapshot…").into(),
            Self::Failed(error) => caption(&document::display(error)).into(),
            Self::Ready {
                visit,
                loaded,
                expanded,
            } => {
                let document = &loaded.document;
                let date_prefix = if document.stale {
                    "Stale · Sampled"
                } else {
                    "Sampled"
                };
                let mut rows = vec![
                    KeyedView::new("endpoint", caption(&document.endpoint)),
                    KeyedView::new(
                        "file",
                        caption(&document::display(&loaded.path.to_string_lossy())),
                    ),
                    KeyedView::new(
                        "sample",
                        caption(&format!("{date_prefix} {}", document.sampled_at)),
                    ),
                    KeyedView::new("host", caption(&document.host_summary)),
                ];
                if let Some(previous) = &document.previous_sampled_at {
                    rows.push(KeyedView::new(
                        "baseline",
                        caption(&format!("Previous sample {previous}")),
                    ));
                }
                rows.extend(
                    document
                        .sections
                        .iter()
                        .enumerate()
                        .map(|(index, section)| {
                            let visit = visit.clone();
                            let content = if expanded[index] && !section.rows.is_empty() {
                                let data = section.rows.clone();
                                ItemsRepeater::new()
                                    .virtual_source(VirtualSource::new(
                                        0,
                                        data.len(),
                                        |index| index,
                                        move |index| {
                                            let (label, reading) = &data[index];
                                            detail(label, reading)
                                        },
                                    ))
                                    .into()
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
                                        Message::Health(Action::SavedExpanded(
                                            visit.clone(),
                                            index,
                                            open,
                                        ))
                                    }))
                                    .slots([
                                        SlotView::new(
                                            ExpanderSlot::Header,
                                            detail(section.title, &section.summary),
                                        ),
                                        SlotView::new(ExpanderSlot::Content, content),
                                    ]),
                            )
                        }),
                );
                StackPanel::new().spacing(6.0).keyed_children(rows)
            }
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().margin(10.0).content(diagnostics::header(
                    TITLE,
                    "Close saved SSH Health snapshot",
                    ctx.callback(|_| Message::Health(Action::Close)),
                    ctx,
                )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_health_snapshot(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        let ticket = Arc::new(());
        self.health.open = true;
        self.health.saved = Some(ViewState::Loading(ticket.clone()));
        let rejected = Message::Health(Action::SavedLoaded(
            ticket.clone(),
            Err("SSH Health snapshot worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = if scope.is_cancelled() {
                    Ok(None)
                } else {
                    document::Document::open(&path)
                        .map(|document| Some(Box::new(Loaded { path, document })))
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
        if !matches!(&self.health.saved, Some(ViewState::Loading(pending)) if Arc::ptr_eq(pending, &ticket))
        {
            return;
        }
        self.health.saved = Some(match result {
            Ok(Some(loaded)) => {
                self.remember_diagnostic(Kind::HealthSnapshot, [loaded.path.clone()], ctx);
                ViewState::Ready {
                    visit: ticket,
                    loaded,
                    expanded: [false; document::SECTIONS],
                }
            }
            Ok(None) => ViewState::Failed("Opening the SSH Health snapshot was canceled.".into()),
            Err(error) => ViewState::Failed(error),
        });
    }
}
