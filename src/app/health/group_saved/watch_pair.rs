use super::{WatchComparison, *};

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

    pub(super) fn view(
        &self,
        paths: &[PathBuf; 2],
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let [before, after] = self.comparison.captions();
        let [before_time, after_time] = self.comparison.timing_captions();
        let [before_file, after_file] = paths.each_ref().map(|path| {
            safe_text(
                &path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy(),
            )
        });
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
