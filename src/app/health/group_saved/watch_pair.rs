use super::{Action as GroupAction, WatchComparison, *};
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

pub struct WatchPair {
    comparison: Arc<WatchComparison>,
    rows: Arc<[usize]>,
    breaches_only: bool,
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
            breaches_only: false,
            show_peaks: false,
            inspection: Inspection::default(),
            policy: policy::State::default(),
        }
    }

    pub(super) fn breaches_only(&mut self, enabled: bool) {
        if enabled == self.breaches_only {
            return;
        }
        self.breaches_only = enabled;
        self.refresh_rows();
    }

    fn refresh_rows(&mut self) {
        self.rows = self
            .active_comparison()
            .hosts()
            .iter()
            .enumerate()
            .filter_map(|(index, host)| (!self.breaches_only || host.breached()).then_some(index))
            .collect();
    }

    pub(super) fn show_peaks(&mut self, enabled: bool) {
        self.show_peaks = enabled;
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
        let visit = visit.clone();
        let inspect_visit = visit.clone();
        let peaks_visit = visit.clone();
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
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                .column_spacing(8.0)
                .children((
                    CheckBox::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name("Hosts with breaches only")
                        .is_checked(self.breaches_only)
                        .on_is_checked_changed(ctx.callback(move |enabled| {
                            Message::Health(super::super::Action::GroupSaved(
                                GroupAction::WatchBreachesOnly(visit.clone(), enabled),
                            ))
                        }))
                        .content(caption("Hosts with breaches only")),
                    CheckBox::new()
                        .grid_column(1)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name("Show peak increases")
                        .is_checked(show_peaks)
                        .on_is_checked_changed(ctx.callback(move |enabled| {
                            Message::Health(super::super::Action::GroupSaved(
                                GroupAction::WatchShowPeaks(peaks_visit.clone(), enabled),
                            ))
                        }))
                        .content(caption("Show peak increases")),
                )),
            caption(&format!(
                "Showing {} of {} hosts",
                self.rows.len(),
                comparison.hosts().len()
            )),
            ItemsRepeater::new().virtual_source(VirtualSource::new(
                (self.policy.revision << 2)
                    | u64::from(self.breaches_only)
                    | (u64::from(show_peaks) << 1),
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
