use super::{Action as ViewerAction, Loaded, Outcome, Panel, message, sample_count, text};
use crate::app::*;
use w11term::cpu_profile::HotspotSort;

pub(super) mod paths;

const MAX_ROWS: usize = 100;

pub enum Action {
    Open,
    Back,
    Query(String),
    Apply,
    Sort(HotspotSort),
    Select(u64, usize),
    Inspect(u64, usize),
    ViewPaths(u64, usize),
    Path(paths::Action),
}

struct Row {
    frame: usize,
    self_samples: u64,
    self_percent: f64,
    inclusive_samples: u64,
    inclusive_percent: f64,
}

pub struct Results {
    query: String,
    sort: HotspotSort,
    matching_symbols: usize,
    matching_samples: u64,
    matching_percent: f64,
    rows: Vec<Row>,
}

#[derive(Default)]
pub(super) struct ViewState {
    pub open: bool,
    query: String,
    results: Option<Results>,
    selected: Option<usize>,
    revision: u64,
    paths: Option<paths::ViewState>,
}

impl ViewState {
    pub(super) fn back_action(&self) -> Action {
        if self.paths.is_some() {
            Action::Path(paths::Action::Back)
        } else {
            Action::Back
        }
    }

    pub(super) fn set_results(&mut self, results: Results) {
        self.revision = self.revision.wrapping_add(1);
        self.selected = results.rows.first().map(|row| row.frame);
        self.results = Some(results);
    }

    pub(super) fn set_paths(&mut self, paths: paths::ViewState) {
        self.paths = Some(paths);
    }

    pub(super) fn fields(
        &self,
        graph: &Loaded,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        if let Some(paths) = &self.paths {
            return paths.fields(graph, idle, ctx);
        }
        let source = graph.ticket.clone();
        let event = move |action| message(ViewerAction::Hotspots(source.clone(), action));
        let send = |make_action: fn() -> Action| {
            let event = event.clone();
            ctx.callback(move |_| event(make_action()))
        };
        let sort = self.results.as_ref().map(|results| results.sort);
        let rank_button = |order, label| {
            let event = event.clone();
            Button::new()
                .is_enabled(idle && sort.is_some_and(|sort| sort != order))
                .on_click(ctx.callback(move |_| event(Action::Sort(order))))
                .content(label)
        };
        let mut fields = vec![
            KeyedView::new(
                "hotspot-back",
                Button::new()
                    .is_enabled(idle)
                    .on_click(send(|| Action::Back))
                    .content("Back to flame graph"),
            ),
            text("hotspot-heading", "CPU hotspots"),
            KeyedView::new(
                "hotspot-source",
                TextBlock::new()
                    .text(graph.file_name())
                    .text_trimming(TextTrimming::CharacterEllipsis),
            ),
            KeyedView::new(
                "hotspot-sort",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        rank_button(HotspotSort::SelfSamples, "Rank by self samples"),
                        rank_button(HotspotSort::Inclusive, "Rank by inclusive samples"),
                    )),
            ),
            KeyedView::new(
                "hotspot-filter",
                Grid::new()
                    .columns([GridLength::Star(1.0), GridLength::Auto])
                    .column_spacing(6.0)
                    .children((
                        TextBox::new()
                            .automation_name("Filter hotspot symbols")
                            .placeholder_text("Filter symbols")
                            .is_enabled(idle)
                            .text(&self.query)
                            .on_text_changed({
                                let event = event.clone();
                                ctx.callback(move |query| event(Action::Query(query)))
                            }),
                        Button::new()
                            .grid_column(1)
                            .is_enabled(
                                idle && self
                                    .results
                                    .as_ref()
                                    .is_none_or(|results| results.query != self.query),
                            )
                            .on_click(send(|| Action::Apply))
                            .content("Apply hotspot filter"),
                    )),
            ),
        ];
        let Some(results) = &self.results else {
            return fields;
        };
        if results.rows.is_empty() {
            fields.push(text("hotspot-empty", "No symbols match the filter."));
            return fields;
        }
        fields.push(text(
            "hotspot-coverage",
            format!(
                "{} of {} symbols · {} ({:.1}% of capture)",
                results.rows.len(),
                results.matching_symbols,
                sample_count(results.matching_samples),
                results.matching_percent,
            ),
        ));
        let frames: Vec<_> = results.rows.iter().map(|row| row.frame).collect();
        let selected = frames
            .iter()
            .position(|&frame| Some(frame) == self.selected);
        let select_event = event.clone();
        let revision = self.revision;
        fields.push(KeyedView::new(
            // A reordered WinUI list can retain the old selected item when its
            // numeric selected index is unchanged. Mount each ranking separately.
            format!("hotspot-rows-{revision}"),
            ListView::new()
                .automation_name("CPU hotspot symbols")
                .max_height(300.0)
                .selected_index(selected)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|offset| frames.get(offset))
                        .map_or(Message::ControlIdle, |&frame| {
                            select_event(Action::Select(revision, frame))
                        })
                }))
                .collection_slot(
                    ListViewSlot::Items,
                    results.rows.iter().map(|row| {
                        let symbol: String = graph
                            .profile
                            .frame(row.frame)
                            .name
                            .chars()
                            .take(128)
                            .collect();
                        let label = format!(
                            "{symbol} · Self {} ({:.1}%) · Inclusive {} ({:.1}%)",
                            row.self_samples,
                            row.self_percent,
                            row.inclusive_samples,
                            row.inclusive_percent,
                        );
                        KeyedView::new(
                            row.frame.to_string(),
                            ListViewItem::new().automation_name(&label).content(
                                TextBlock::new()
                                    .text(label)
                                    .text_wrapping(TextWrapping::Wrap),
                            ),
                        )
                    }),
                ),
        ));
        let selected_frame = self.selected;
        let path_event = event.clone();
        fields.push(KeyedView::new(
            "hotspot-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(idle && selected.is_some())
                        .on_click(ctx.callback(move |_| {
                            selected_frame.map_or(Message::ControlIdle, |frame| {
                                event(Action::Inspect(revision, frame))
                            })
                        }))
                        .content("Show on flame graph"),
                    Button::new()
                        .is_enabled(idle && selected.is_some())
                        .on_click(ctx.callback(move |_| {
                            selected_frame.map_or(Message::ControlIdle, |frame| {
                                path_event(Action::ViewPaths(revision, frame))
                            })
                        }))
                        .content("View call paths"),
                )),
        ));
        fields
    }
}

pub(super) fn update(
    panel: &mut Panel,
    source: Arc<()>,
    action: Action,
    ctx: &ComponentContext<TerminalApp>,
) {
    if panel.pending.is_some() {
        return;
    }
    let Some(graph) = panel.graph_input(&source) else {
        return;
    };
    let view = &mut graph.hotspots;
    if !view.open && !matches!(action, Action::Open) {
        return;
    }
    if let Some(paths) = &mut view.paths {
        match action {
            Action::Path(paths::Action::Back) => view.paths = None,
            Action::Path(action) => {
                if let Some(frame) = paths.apply(action) {
                    view.paths = None;
                    view.open = false;
                    graph.zoom(frame);
                }
            }
            _ => {}
        }
        return;
    }
    enum Work {
        Rank(HotspotSort, String),
        Paths { frame: usize, sort: HotspotSort },
    }
    let work = match action {
        Action::Open => {
            view.open = true;
            graph.hovered = None;
            if view.results.is_some() {
                return;
            }
            Work::Rank(HotspotSort::default(), view.query.clone())
        }
        Action::Back => {
            view.open = false;
            return;
        }
        Action::Query(query) => {
            view.query = query;
            return;
        }
        Action::Apply => {
            let sort = view
                .results
                .as_ref()
                .map(|results| results.sort)
                .unwrap_or_default();
            Work::Rank(sort, view.query.clone())
        }
        Action::Sort(sort) => {
            let Some(results) = view.results.as_ref().filter(|results| results.sort != sort) else {
                return;
            };
            Work::Rank(sort, results.query.clone())
        }
        Action::Select(revision, frame) => {
            if revision == view.revision
                && view
                    .results
                    .as_ref()
                    .is_some_and(|results| results.rows.iter().any(|row| row.frame == frame))
            {
                view.selected = Some(frame);
            }
            return;
        }
        Action::Inspect(revision, frame) => {
            if revision == view.revision && view.selected == Some(frame) {
                view.open = false;
                graph.zoom(frame);
            }
            return;
        }
        Action::ViewPaths(revision, frame)
            if revision == view.revision && view.selected == Some(frame) =>
        {
            let Some(results) = &view.results else { return };
            Work::Paths {
                frame,
                sort: results.sort,
            }
        }
        Action::ViewPaths(..) | Action::Path(_) => return,
    };
    let profile = graph.profile.clone();
    let ticket = panel.begin(match &work {
        Work::Rank(..) => "Ranking CPU hotspots…",
        Work::Paths { .. } => "Finding CPU call paths…",
    });
    let rejected = message(ViewerAction::Finished(
        ticket.clone(),
        Err("CPU hotspot worker unavailable".into()),
    ));
    ctx.spawn_background_with_rejection(
        move |scope| {
            let outcome = (!scope.is_cancelled()).then(|| match work {
                Work::Rank(sort, query) => {
                    let summary = profile.hotspots(&query, sort, MAX_ROWS);
                    let results = Results {
                        query,
                        sort,
                        matching_symbols: summary.matching_symbols,
                        matching_samples: summary.matching_samples,
                        matching_percent: summary.matching_percent,
                        rows: summary
                            .hotspots
                            .into_iter()
                            .map(|row| Row {
                                frame: row.representative_frame,
                                self_samples: row.self_samples,
                                self_percent: row.self_percent,
                                inclusive_samples: row.inclusive_samples,
                                inclusive_percent: row.inclusive_percent,
                            })
                            .collect(),
                    };
                    Outcome::Hotspots(source, results)
                }
                Work::Paths { frame, sort } => Outcome::HotspotPaths(
                    source,
                    paths::ViewState::new(frame, profile.symbol_call_paths(frame, sort)),
                ),
            });
            message(ViewerAction::Finished(ticket, Ok(outcome)))
        },
        rejected,
    );
}
