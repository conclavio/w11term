use super::*;
use w11term::ssh::health::group::comparison::{BaselineMatch, VerdictChange};

pub struct VerdictPair {
    comparison: Arc<VerdictComparison>,
    rows: Arc<[usize]>,
    changes_only: bool,
}

impl VerdictPair {
    pub(super) fn new(comparison: VerdictComparison) -> Self {
        let rows = (0..comparison.hosts().len()).collect();
        Self {
            comparison: Arc::new(comparison),
            rows,
            changes_only: false,
        }
    }

    pub(super) fn changes_only(&mut self, enabled: bool) {
        if enabled == self.changes_only {
            return;
        }
        self.changes_only = enabled;
        self.rows = self
            .comparison
            .hosts()
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                (!enabled || row.change != VerdictChange::Unchanged).then_some(i)
            })
            .collect();
    }

    pub(super) fn view(
        &self,
        paths: &[PathBuf; 2],
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let checks = self.comparison.check_captions();
        let [before_baseline, after_baseline] = self.comparison.baseline_captions();
        let [before_limits, after_limits] = self.comparison.limit_captions();
        let [before, after] = std::array::from_fn(|index| {
            let label = &checks[index];
            let path = &paths[index];
            let name = path.file_name().unwrap_or(path.as_os_str());
            format!("{label} · {}", safe_text(&name.to_string_lossy()))
        });
        let visit = visit.clone();
        let comparison = Arc::clone(&self.comparison);
        let rows = Arc::clone(&self.rows);
        let keys = Arc::clone(&self.rows);
        StackPanel::new().spacing(8.0).children((
            caption(&before),
            caption(&after),
            caption(&self.comparison.comparability_caption()),
            caption(&before_baseline),
            if self.comparison.baseline_match == BaselineMatch::Different {
                caption(&after_baseline).into()
            } else {
                View::empty()
            },
            caption(&before_limits),
            if self.comparison.limits_match {
                View::empty()
            } else {
                caption(&after_limits).into()
            },
            CheckBox::new()
                .automation_name("Changes only")
                .is_checked(self.changes_only)
                .on_is_checked_changed(ctx.callback(move |enabled| {
                    Message::Health(super::super::Action::GroupSaved(Action::ChangesOnly(
                        visit.clone(),
                        enabled,
                    )))
                }))
                .content("Changes only"),
            caption(&format!(
                "Showing {} of {} hosts",
                self.rows.len(),
                self.comparison.hosts().len()
            )),
            ItemsRepeater::new().virtual_source(VirtualSource::new(
                u64::from(self.changes_only),
                rows.len(),
                move |i| keys[i],
                move |i| {
                    let host = &comparison.hosts()[rows[i]];
                    StackPanel::new()
                        .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                        .spacing(4.0)
                        .children((caption(&host.title()), caption(&host.caption())))
                },
            )),
        ))
    }
}
