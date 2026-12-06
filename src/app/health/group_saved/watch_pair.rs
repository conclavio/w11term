use super::{Action as GroupAction, WatchComparison, *};
use crate::app::profile_query::Query;
use std::io;
use w11term::ssh::health::group::watch::evidence::HostHistoryComparison;
use w11term::ssh::health::group::watch::evidence::comparison::ArchiveSide;

mod history;
mod inspect;
mod policy;
pub use inspect::Action as InspectAction;
use inspect::Inspection;
pub use policy::Action as PolicyAction;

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

#[derive(Clone, Copy)]
pub enum Export {
    Archive,
    Markdown,
}

pub enum HostFilterAction {
    Search(String),
    Breaches(BreachFilter),
    ShowPeaks(bool),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BreachFilter {
    #[default]
    All,
    Any,
    AfterOnly,
    BeforeOnly,
    Both,
    NoneObserved,
}

impl BreachFilter {
    const OPTIONS: [Self; 6] = [
        Self::All,
        Self::Any,
        Self::AfterOnly,
        Self::BeforeOnly,
        Self::Both,
        Self::NoneObserved,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All hosts",
            Self::Any => "Any observed breach",
            Self::AfterOnly => "Breaches in After only",
            Self::BeforeOnly => "Breaches in Before only",
            Self::Both => "Breaches in both watches",
            Self::NoneObserved => "No observed breach",
        }
    }

    fn includes(self, [before, after]: [bool; 2]) -> bool {
        match self {
            Self::All => true,
            Self::Any => before || after,
            Self::AfterOnly => !before && after,
            Self::BeforeOnly => before && !after,
            Self::Both => before && after,
            Self::NoneObserved => !before && !after,
        }
    }
}

pub struct WatchPair {
    comparison: Arc<WatchComparison>,
    rows: Arc<[usize]>,
    rows_revision: u64,
    host_query: String,
    breach_filter: BreachFilter,
    show_peaks: bool,
    inspection: Inspection,
    policy: policy::State,
}

impl WatchPair {
    pub(super) fn new(comparison: WatchComparison) -> Self {
        let rows = (0..comparison.hosts().len()).collect();
        Self {
            comparison: Arc::new(comparison),
            rows,
            rows_revision: 0,
            host_query: String::new(),
            breach_filter: BreachFilter::default(),
            show_peaks: false,
            inspection: Inspection::default(),
            policy: policy::State::default(),
        }
    }

    pub(super) fn filter_hosts(&mut self, action: HostFilterAction) {
        match action {
            HostFilterAction::Search(query) if query != self.host_query => self.host_query = query,
            HostFilterAction::Breaches(filter) if filter != self.breach_filter => {
                self.breach_filter = filter;
            }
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
        let query = Query::new(&self.host_query);
        let sides = [ArchiveSide::Before, ArchiveSide::After];
        self.rows = self
            .active_comparison()
            .hosts()
            .iter()
            .enumerate()
            .filter_map(|(index, host)| {
                (query.rank(host.name(), host.endpoint()).is_some()
                    && self
                        .breach_filter
                        .includes(sides.map(|side| host.breach_location(side).is_some())))
                .then_some(index)
            })
            .collect();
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
                        inspect::Request::HostHistory(_) => !export_idle,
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
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(View, &'static str, Callback<()>)> {
        self.inspection
            .view(self.active_comparison(), export_idle, ctx)
    }

    pub(super) fn actions(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let archive = visit.clone();
        let markdown = visit.clone();
        let export_idle = export_idle && self.policy.waiting.is_none();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                self.policy.buttons(
                    visit,
                    export_idle,
                    self.active_comparison().shared_policy().is_some(),
                    ctx,
                ),
                super::super::saved::comparison_button(
                    "Export comparison as Markdown…",
                    "\u{e72d}",
                    export_idle,
                    ctx.callback(move |_| {
                        Message::Health(super::super::Action::GroupSaved(GroupAction::WatchExport(
                            markdown.clone(),
                            Export::Markdown,
                        )))
                    }),
                ),
                if self.active_comparison().can_save_archive() {
                    super::super::saved::comparison_button(
                        "Save watch comparison…",
                        "\u{e74e}",
                        export_idle,
                        ctx.callback(move |_| {
                            Message::Health(super::super::Action::GroupSaved(
                                GroupAction::WatchExport(archive.clone(), Export::Archive),
                            ))
                        }),
                    )
                } else {
                    View::empty()
                },
            ))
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
        let rows = Arc::clone(&self.rows);
        let keys = Arc::clone(&self.rows);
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
            self.host_filters(visit, ctx),
            ItemsRepeater::new().virtual_source(VirtualSource::new(
                self.rows_revision,
                rows.len(),
                move |index| keys[index],
                move |index| {
                    let host_index = rows[index];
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
            )),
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
        let breaches = filter.clone();
        let total = self.active_comparison().hosts().len();
        StackPanel::new().spacing(6.0).children((
            TextBox::new()
                .automation_name("Find watch comparison hosts")
                .placeholder_text("Search by host name or SSH address")
                .text(&self.host_query)
                .on_text_changed(
                    ctx.callback(move |query| search(HostFilterAction::Search(query))),
                ),
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .column_spacing(8.0)
                .children((
                    StackPanel::new().spacing(4.0).children((
                        caption("Observed breaches"),
                        ComboBox::new()
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .automation_name("Filter observed watch breaches")
                            .items_source(BreachFilter::OPTIONS.map(BreachFilter::label))
                            .selected_index(
                                BreachFilter::OPTIONS
                                    .iter()
                                    .position(|filter| *filter == self.breach_filter),
                            )
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| BreachFilter::OPTIONS.get(index))
                                    .map_or(Message::ControlIdle, |filter| {
                                        breaches(HostFilterAction::Breaches(*filter))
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

pub(super) fn export(
    comparison: Arc<WatchComparison>,
    format: Export,
    app: &mut TerminalApp,
    ctx: &ComponentContext<TerminalApp>,
) {
    let subject = match format {
        Export::Archive if comparison.can_save_archive() => {
            text_export::Subject::SshGroupHealthWatchComparisonArchive
        }
        Export::Archive => return,
        Export::Markdown => text_export::Subject::SshGroupHealthWatchComparisonMarkdown,
    };
    app.begin_text_export(
        subject,
        move |file| match format {
            Export::Archive => comparison.write_archive(file).map_err(io::Error::other),
            Export::Markdown => comparison.write_markdown(file),
        },
        ctx,
    );
}

#[cfg(test)]
mod tests {
    use super::BreachFilter::{self, AfterOnly, All, Any, BeforeOnly, Both, NoneObserved};

    #[test]
    fn breach_filters_partition_the_two_sides_by_observed_results() {
        for (observed, expected) in [
            ([false, false], &[All, NoneObserved][..]),
            ([true, false], &[All, Any, BeforeOnly][..]),
            ([false, true], &[All, Any, AfterOnly][..]),
            ([true, true], &[All, Any, Both][..]),
        ] {
            let filters: Vec<_> = BreachFilter::OPTIONS
                .into_iter()
                .filter(|filter| filter.includes(observed))
                .collect();
            assert_eq!(filters.as_slice(), expected, "{observed:?}");
        }
    }
}
