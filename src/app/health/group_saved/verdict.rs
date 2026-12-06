use super::{Action, *};
use w11term::ssh::health::{group::comparison::SavedCheck, saved::Outcome};

const FILTERS: [(&str, Option<Outcome>); 4] = [
    ("All hosts", None),
    ("Exceeded", Some(Outcome::Exceeded)),
    ("Inconclusive", Some(Outcome::Inconclusive)),
    ("Passed", Some(Outcome::Passed)),
];

pub struct Verdict {
    report: Arc<SavedCheck>,
    filter: usize,
    rows: Arc<[usize]>,
    first_host: Option<usize>,
}

impl Verdict {
    pub(super) fn new(report: SavedCheck) -> Self {
        Self::from_shared(Arc::new(report))
    }

    pub(super) fn from_shared(report: Arc<SavedCheck>) -> Self {
        Self {
            rows: (0..report.hosts().len()).collect(),
            filter: 0,
            report,
            first_host: None,
        }
    }

    pub(super) fn filter(&mut self, index: usize) {
        if index == self.filter || index >= FILTERS.len() {
            return;
        }
        self.filter = index;
        self.update_rows();
    }

    pub(super) fn show_host_first(&mut self, index: usize) {
        self.first_host = Some(index);
        self.update_rows();
    }

    pub(super) fn report(&self) -> &Arc<SavedCheck> {
        &self.report
    }

    pub(super) fn journal_rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows
            .iter()
            .copied()
            .filter(|&index| self.first_host.is_none_or(|focus| focus == index))
    }

    fn update_rows(&mut self) {
        let outcome = FILTERS[self.filter].1;
        let mut rows: Vec<_> = self
            .report
            .hosts()
            .iter()
            .enumerate()
            .filter_map(|(i, host)| {
                outcome
                    .is_none_or(|value| host.outcome == value)
                    .then_some(i)
            })
            .collect();
        if let Some(first) = self.first_host
            && let Some(position) = rows.iter().position(|row| *row == first)
        {
            rows[..=position].rotate_right(1);
        }
        self.rows = rows.into();
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        self.view_rows(visit, false, ctx)
    }

    pub(super) fn watch_view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        self.view_rows(visit, true, ctx)
    }

    fn view_rows(&self, visit: &Arc<()>, in_watch: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        let history_visit = visit.clone();
        let sender = ctx.sender();
        let report = Arc::clone(&self.report);
        let rows = Arc::clone(&self.rows);
        let keys = Arc::clone(&self.rows);
        let revision = self
            .first_host
            .map_or(0, |index| (index as u64 + 1) * FILTERS.len() as u64)
            + self.filter as u64;
        let hosts = ItemsRepeater::new().virtual_source(VirtualSource::new(
            revision,
            rows.len(),
            move |i| keys[i],
            move |i| {
                let host = &report.hosts()[rows[i]];
                StackPanel::new()
                    .margin(Thickness::new(0.0, 0.0, 0.0, 12.0))
                    .spacing(4.0)
                    .children((
                        caption(&host.title()),
                        caption(&host.detail()),
                        caption(&format!("Policy result · {}", host.outcome.label())),
                        caption(&host.checks_caption()),
                        if in_watch {
                            let visit = history_visit.clone();
                            let endpoint = host.endpoint().to_owned();
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .horizontal_alignment(HorizontalAlignment::Left)
                                .automation_name(format!("Show watch history for {}", host.title()))
                                .on_click(sender.callback(move |_| {
                                    Message::Health(super::super::Action::GroupSaved(
                                        Action::WatchHostHistory(
                                            visit.clone(),
                                            super::watch::HistoryAction::Open(endpoint.clone()),
                                        ),
                                    ))
                                }))
                                .content("Host history…")
                        } else {
                            View::empty()
                        },
                    ))
            },
        ));
        StackPanel::new().spacing(8.0).children((
            caption(&format!("Overall result · {}", self.report.outcome.label())),
            caption(&self.report.baseline_caption()),
            caption(&self.report.current_caption()),
            caption(&format!("Limits · {}", self.report.limits_caption())),
            ComboBox::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .automation_name("Filter checked hosts by outcome")
                .items_source(FILTERS.map(|(label, _)| label))
                .selected_index(Some(self.filter))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        Message::Health(super::super::Action::GroupSaved(Action::Filter(
                            visit.clone(),
                            index,
                        )))
                    })
                })),
            caption(&format!(
                "Showing {} of {} hosts",
                self.rows.len(),
                self.report.hosts().len()
            )),
            hosts,
        ))
    }
}
