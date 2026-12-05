use super::{WatchComparison, *};
use std::io;

pub enum Source {
    Pair([PathBuf; 2]),
    Archive(PathBuf),
}

impl Source {
    pub(super) fn open(&self) -> anyhow::Result<WatchComparison> {
        match self {
            Self::Pair([before, after]) => WatchComparison::open(before, after),
            Self::Archive(file) => WatchComparison::open_archive(file),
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
}

impl WatchPair {
    pub(super) fn new(comparison: WatchComparison) -> Self {
        let rows = (0..comparison.hosts().len()).collect();
        Self {
            comparison: Arc::new(comparison),
            rows,
            breaches_only: false,
        }
    }

    pub(super) fn breaches_only(&mut self, enabled: bool) {
        if enabled == self.breaches_only {
            return;
        }
        self.breaches_only = enabled;
        self.rows = self
            .comparison
            .hosts()
            .iter()
            .enumerate()
            .filter_map(|(index, host)| (!enabled || host.breached()).then_some(index))
            .collect();
    }

    pub(super) fn comparison(&self) -> Arc<WatchComparison> {
        self.comparison.clone()
    }

    pub(super) fn actions(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let archive = visit.clone();
        let markdown = visit.clone();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                super::super::saved::comparison_button(
                    "Export comparison as Markdown…",
                    "\u{e72d}",
                    export_idle,
                    ctx.callback(move |_| {
                        Message::Health(super::super::Action::GroupSaved(Action::WatchExport(
                            markdown.clone(),
                            Export::Markdown,
                        )))
                    }),
                ),
                if self.comparison.can_save_archive() {
                    super::super::saved::comparison_button(
                        "Save watch comparison…",
                        "\u{e74e}",
                        export_idle,
                        ctx.callback(move |_| {
                            Message::Health(super::super::Action::GroupSaved(Action::WatchExport(
                                archive.clone(),
                                Export::Archive,
                            )))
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
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let [before, after] = self.comparison.captions();
        let [before_time, after_time] = self.comparison.timing_captions();
        let [before_file, after_file] = self.comparison.source_labels().map(safe_text);
        let archive = match source {
            Source::Pair(_) => View::empty(),
            Source::Archive(path) => caption(&safe_text(&path.to_string_lossy())).into(),
        };
        let policy = self
            .comparison
            .policy_captions()
            .into_iter()
            .enumerate()
            .map(|(index, line)| KeyedView::new(index, caption(&line)));
        let visit = visit.clone();
        let comparison = Arc::clone(&self.comparison);
        let rows = Arc::clone(&self.rows);
        let keys = Arc::clone(&self.rows);
        StackPanel::new().spacing(8.0).children((
            archive,
            caption(&format!("{before} · {before_file}")),
            caption(&before_time),
            caption(&format!("{after} · {after_file}")),
            caption(&after_time),
            StackPanel::new().spacing(4.0).keyed_children(policy),
            CheckBox::new()
                .automation_name("Hosts with breaches only")
                .is_checked(self.breaches_only)
                .on_is_checked_changed(ctx.callback(move |enabled| {
                    Message::Health(super::super::Action::GroupSaved(Action::WatchBreachesOnly(
                        visit.clone(),
                        enabled,
                    )))
                }))
                .content("Hosts with breaches only"),
            caption(&format!(
                "Showing {} of {} hosts",
                self.rows.len(),
                self.comparison.hosts().len()
            )),
            ItemsRepeater::new().virtual_source(VirtualSource::new(
                u64::from(self.breaches_only),
                rows.len(),
                move |index| keys[index],
                move |index| {
                    let host = &comparison.hosts()[rows[index]];
                    let [before, after] = host.captions();
                    StackPanel::new()
                        .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                        .spacing(4.0)
                        .children((caption(&host.title()), caption(&before), caption(&after)))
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
