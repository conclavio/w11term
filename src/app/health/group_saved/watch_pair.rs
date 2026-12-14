use super::{Action as GroupAction, WatchComparison, *};
use w11term::ssh::health::group::watch::evidence::HostHistoryComparison;
use w11term::ssh::health::group::watch::evidence::comparison::{
    ArchiveSide, HostEvidenceFilter, HostSort, WatchReview,
};

mod export;
mod history;
mod inspect;
mod policy;
pub use export::Export;
pub use history::journal::Request as JournalRequest;
pub use inspect::Action as InspectAction;
use inspect::Inspection;
pub use policy::Action as ComparisonAction;

pub enum Source {
    Pair([PathBuf; 2]),
    Archive(PathBuf),
    Documents([Arc<WatchDocument>; 2], Option<NamedPolicy>),
}

impl Source {
    pub(super) fn open(&self) -> anyhow::Result<WatchComparison> {
        match self {
            Self::Pair([before, after]) => WatchComparison::open(before, after),
            Self::Archive(file) => WatchComparison::open_archive(file),
            Self::Documents(documents, policy) => {
                WatchComparison::from_documents_with_policy(documents.clone(), policy.clone())
            }
        }
    }
}

pub enum HostFilterAction {
    Search(String),
    Evidence(HostEvidenceFilter),
    Sort(HostSort),
    ShowPeaks(bool),
}

pub struct WatchPair {
    comparison: Arc<WatchComparison>,
    rows: Arc<[usize]>,
    rows_revision: u64,
    host_query: String,
    evidence_filter: HostEvidenceFilter,
    host_sort: HostSort,
    show_peaks: bool,
    inspection: Inspection,
    policy: policy::State,
}

// Short filtered lists sit below a variable-height policy summary. Mount all
// their actions so keyboard and accessibility navigation can reach them even
// when the viewport still reflects the previous filter.
const INLINE_HOSTS: usize = 8;

fn host_rows(revision: u64, rows: Arc<[usize]>, render: impl Fn(usize) -> View + 'static) -> View {
    if rows.len() <= INLINE_HOSTS {
        return StackPanel::new()
            .keyed_children(rows.iter().map(|&host| KeyedView::new(host, render(host))));
    }
    let keys = Arc::clone(&rows);
    ItemsRepeater::new()
        .virtual_source(VirtualSource::new(
            revision,
            rows.len(),
            move |index| keys[index],
            move |index| render(rows[index]),
        ))
        .into()
}

impl WatchPair {
    pub(super) fn new(comparison: WatchComparison) -> Self {
        let rows = (0..comparison.hosts().len()).collect();
        Self {
            comparison: Arc::new(comparison),
            rows,
            rows_revision: 0,
            host_query: String::new(),
            evidence_filter: HostEvidenceFilter::default(),
            host_sort: HostSort::default(),
            show_peaks: false,
            inspection: Inspection::default(),
            policy: policy::State::default(),
        }
    }

    pub(super) fn filter_hosts(&mut self, action: HostFilterAction) {
        match action {
            HostFilterAction::Search(query) if query != self.host_query => self.host_query = query,
            HostFilterAction::Evidence(filter) if filter != self.evidence_filter => {
                self.evidence_filter = filter;
            }
            HostFilterAction::Sort(sort) if sort != self.host_sort => self.host_sort = sort,
            HostFilterAction::ShowPeaks(enabled) if enabled != self.show_peaks => {
                self.show_peaks = enabled;
                self.rows_revision = self.rows_revision.wrapping_add(1);
                return;
            }
            _ => return,
        }
        self.refresh_rows();
    }

    fn refresh_rows(&mut self) {
        self.rows = self
            .active_comparison()
            .selected_host_indices(&self.host_query, self.evidence_filter, self.host_sort)
            .into();
        self.rows_revision = self.rows_revision.wrapping_add(1);
    }

    pub(super) fn comparison(&self) -> Arc<WatchComparison> {
        Arc::clone(self.active_comparison())
    }

    fn active_comparison(&self) -> &Arc<WatchComparison> {
        self.policy
            .override_comparison
            .as_ref()
            .unwrap_or(&self.comparison)
    }

    pub(super) fn inspected_watch(&mut self, visit: &Arc<()>) -> Option<&mut Watch> {
        self.inspection.watch_mut(visit)
    }

    pub(super) fn host_history_report(
        &self,
        visit: &Arc<()>,
    ) -> Option<Arc<HostHistoryComparison>> {
        self.inspection.host_history_report(visit)
    }

    pub(super) fn inspect(
        &mut self,
        action: InspectAction,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Option<Arc<()>> {
        let unavailable = match &action {
            InspectAction::Open(_, request) => {
                self.policy.waiting.is_some()
                    || match request {
                        inspect::Request::Watch(side, inspect::Target::Repeat) => {
                            !export_idle || !self.active_comparison().has_embedded_baseline(*side)
                        }
                        inspect::Request::HostHistory(_) | inspect::Request::Chart(_) => {
                            !export_idle
                        }
                        _ => false,
                    }
            }
            InspectAction::InspectHistoryRound(..) => !export_idle || self.policy.waiting.is_some(),
            _ => false,
        };
        if unavailable {
            return None;
        }
        let comparison = self.comparison();
        self.inspection.update(action, visit, &comparison, ctx)
    }

    pub(super) fn inspection_view(
        &self,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(View, &'static str, Callback<()>)> {
        self.inspection
            .view(self.active_comparison(), export_idle, app, ctx)
    }

    pub(super) fn actions(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let export_idle = export_idle && self.policy.waiting.is_none();
        let expected = Arc::clone(visit);
        let revision = self.rows_revision;
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                self.policy.buttons(
                    visit,
                    export_idle,
                    self.active_comparison().shared_policy().is_some(),
                    ctx,
                ),
                export::button(
                    visit,
                    export_idle,
                    self.active_comparison().can_save_archive(),
                    ctx,
                ),
                saved::comparison_button(
                    "Review watch comparison with OpenRouter…",
                    "\u{e8f2}",
                    export_idle && self.can_review(),
                    ctx.callback(move |_| {
                        Message::Health(super::super::Action::GroupSaved(GroupAction::WatchReview(
                            Arc::clone(&expected),
                            revision,
                        )))
                    }),
                ),
            ))
    }

    fn can_review(&self) -> bool {
        self.inspection.can_open() && self.policy.waiting.is_none() && !self.rows.is_empty()
    }

    pub(super) fn reviewed_chart(
        &self,
        source: &std::sync::Weak<WatchComparison>,
    ) -> Option<WatchPoint> {
        if self.policy.waiting.is_some()
            || !source.ptr_eq(&Arc::downgrade(self.active_comparison()))
        {
            return None;
        }
        self.inspection.chart().map(history::Pair::point)
    }

    pub(super) fn reading(&self, point: WatchPoint, withheld: [bool; 2]) -> Option<String> {
        let chart = self.inspection.chart()?;
        (chart.point() == point).then(|| chart.reading(withheld))
    }

    pub(super) fn accepts_link(&self, source: &std::sync::Weak<WatchComparison>) -> bool {
        self.inspection.can_open()
            && self.policy.waiting.is_none()
            && source.ptr_eq(&Arc::downgrade(self.active_comparison()))
    }

    pub(super) fn reviewed_link(
        &mut self,
        visit: &Arc<()>,
        location: WatchLocation,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let request = match location {
            WatchLocation::Chart(point) => inspect::Request::Chart(point),
            WatchLocation::Round(side, location) => {
                inspect::Request::Watch(side, inspect::Target::Inspect(Some(location.into())))
            }
            WatchLocation::History(host) => inspect::Request::HostHistory(host),
        };
        self.inspect(
            InspectAction::Open(visit.clone(), request),
            visit,
            true,
            ctx,
        );
    }

    pub(super) fn review_evidence(&self, revision: u64) -> Option<WatchReview> {
        (self.rows_revision == revision && self.can_review()).then(|| {
            self.active_comparison().watch_review(
                watch_evidence::HostSelection {
                    indices: &self.rows,
                    query: &self.host_query,
                    evidence: self.evidence_filter,
                    sort: self.host_sort,
                },
                self.show_peaks,
            )
        })
    }

    pub(super) fn view(
        &self,
        source: &Source,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let comparison = self.comparison();
        let [before, after] = comparison.captions();
        let [before_time, after_time] = comparison.timing_captions();
        let [before_file, after_file] = comparison.source_labels().map(safe_text);
        let archive = match source {
            Source::Pair(_) | Source::Documents(..) => View::empty(),
            Source::Archive(path) => caption(&safe_text(&path.to_string_lossy())).into(),
        };
        let policy = comparison
            .policy_captions()
            .into_iter()
            .enumerate()
            .map(|(index, line)| KeyedView::new(index, caption(&line)));
        let enabled = self.inspection.can_open() && self.policy.waiting.is_none();
        let sender = ctx.sender();
        let sides = [ArchiveSide::Before, ArchiveSide::After];
        let [before_button, after_button] =
            sides.map(|side| inspect::button(side, None, visit, enabled, &sender));
        let repeat = inspect::repeat_menu(&comparison, visit, enabled && export_idle, &sender);
        let inspect_visit = visit.clone();
        let show_peaks = self.show_peaks;
        StackPanel::new().spacing(8.0).children((
            archive,
            caption(&format!("{before} · {before_file}")),
            caption(&before_time),
            caption(&format!("{after} · {after_file}")),
            caption(&after_time),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((before_button, after_button, repeat)),
            StackPanel::new().spacing(4.0).keyed_children(policy),
            self.policy.status(),
            caption(&comparison.repeat_gate().caption()),
            caption(&comparison.regression_gate().caption()),
            self.host_filters(visit, ctx),
            host_rows(
                self.rows_revision,
                Arc::clone(&self.rows),
                move |host_index| {
                    let host = &comparison.hosts()[host_index];
                    let [before, after] = host.captions();
                    let title = host.title();
                    let history_visit = inspect_visit.clone();
                    let buttons = host.breached().then(|| {
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(6.0)
                            .children(sides.map(|side| {
                                host.breach_location(side)
                                    .map_or_else(View::empty, |target| {
                                        inspect::button(
                                            side,
                                            Some((target, &title)),
                                            &inspect_visit,
                                            enabled,
                                            &sender,
                                        )
                                    })
                            }))
                    });
                    let peaks = if show_peaks {
                        StackPanel::new().spacing(2.0).keyed_children(
                            sides
                                .into_iter()
                                .flat_map(|side| {
                                    host.peak_lines(side).map(move |line| (side, line))
                                })
                                .enumerate()
                                .map(|(key, (side, line))| {
                                    KeyedView::new(
                                        key,
                                        inspect::peak_button(
                                            side,
                                            line,
                                            &title,
                                            &inspect_visit,
                                            enabled,
                                            &sender,
                                        ),
                                    )
                                }),
                        )
                    } else {
                        View::empty()
                    };
                    StackPanel::new()
                        .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                        .spacing(4.0)
                        .children((
                            caption(&title),
                            caption(&host.verdict_caption()),
                            caption(&before),
                            caption(&after),
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .automation_name(format!("Compare watch history for {title}"))
                                .is_enabled(enabled && export_idle)
                                .on_click(sender.callback(move |_| {
                                    inspect::message(InspectAction::Open(
                                        history_visit.clone(),
                                        inspect::Request::HostHistory(host_index),
                                    ))
                                }))
                                .content("Compare host history…"),
                            buttons.unwrap_or_else(View::empty),
                            peaks,
                        ))
                },
            ),
        ))
    }

    fn host_filters(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        let filter = move |action| {
            Message::Health(super::super::Action::GroupSaved(
                GroupAction::WatchHostFilter(visit.clone(), action),
            ))
        };
        let search = filter.clone();
        let sort = filter.clone();
        let evidence = filter.clone();
        let total = self.active_comparison().hosts().len();
        StackPanel::new().spacing(6.0).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBox::new()
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .automation_name("Find watch comparison hosts")
                        .placeholder_text("Search by host name or SSH address")
                        .text(&self.host_query)
                        .on_text_changed(
                            ctx.callback(move |query| search(HostFilterAction::Search(query))),
                        ),
                    StackPanel::new().grid_column(1).spacing(4.0).children((
                        caption("Host order"),
                        ComboBox::new()
                            .automation_name("Sort watch comparison hosts")
                            .items_source(HostSort::OPTIONS.map(HostSort::label))
                            .selected_index(
                                HostSort::OPTIONS
                                    .iter()
                                    .position(|option| *option == self.host_sort),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| HostSort::OPTIONS.get(index))
                                    .map_or(Message::ControlIdle, |order| {
                                        sort(HostFilterAction::Sort(*order))
                                    })
                            })),
                    )),
                )),
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(4.0).children((
                        caption("Host evidence"),
                        ComboBox::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .automation_name("Filter watch host evidence")
                            .items_source(
                                HostEvidenceFilter::OPTIONS.map(HostEvidenceFilter::label),
                            )
                            .selected_index(
                                HostEvidenceFilter::OPTIONS
                                    .iter()
                                    .position(|filter| *filter == self.evidence_filter),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| HostEvidenceFilter::OPTIONS.get(index))
                                    .map_or(Message::ControlIdle, |filter| {
                                        evidence(HostFilterAction::Evidence(*filter))
                                    })
                            })),
                    )),
                    CheckBox::new()
                        .grid_column(1)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .automation_name("Show peak increases")
                        .is_checked(self.show_peaks)
                        .on_is_checked_changed(
                            ctx.callback(move |enabled| {
                                filter(HostFilterAction::ShowPeaks(enabled))
                            }),
                        )
                        .content(caption("Show peak increases")),
                )),
            caption(&format!("Showing {} of {total} hosts", self.rows.len())),
            if self.rows.is_empty() && total > 0 {
                caption("No hosts match these filters").into()
            } else {
                View::empty()
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn small_results_mount_original_hosts_in_filter_order_but_large_fleets_stay_lazy() {
        let mounted = Rc::new(RefCell::new(Vec::new()));
        let build = |rows: Vec<usize>| {
            let log = Rc::clone(&mounted);
            let _view = host_rows(3, rows.into(), move |host| {
                log.borrow_mut().push(host);
                View::empty()
            });
            mounted.take()
        };
        assert_eq!(build(vec![31, 5, 8]), [31, 5, 8]);
        assert!(build(vec![]).is_empty());
        assert_eq!(build((0..INLINE_HOSTS).collect()).len(), INLINE_HOSTS);
        assert!(build((0..=INLINE_HOSTS).collect()).is_empty());
    }
}
