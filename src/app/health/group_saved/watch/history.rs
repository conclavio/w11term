use super::{Action as SavedAction, Watch, *};
use w11term::ssh::health::group::watch::evidence::HostHistory;

pub(in crate::app::health::group_saved) mod plot;
use plot::Metric;

pub enum Action {
    Open(String),
    Metric(Metric),
    Round(usize),
    Back,
}

pub(super) struct Selection {
    endpoint: String,
    metric: Metric,
}

impl Watch {
    fn host_history(&self, endpoint: &str) -> Option<HostHistory<'_>> {
        let evidence = self.document.evidence();
        match &self.policy_review {
            Some(review) => {
                let (name, rounds) = review.history_rounds()?;
                HostHistory::from_rounds(&evidence.summary, name, rounds, endpoint).ok()
            }
            None => evidence.host_history(endpoint).ok(),
        }
    }

    pub(in crate::app::health::group_saved) fn update_history(&mut self, action: Action) {
        match action {
            Action::Open(endpoint) => {
                if let Some(history) = self.host_history(&endpoint) {
                    let metric = Metric::initial(&history);
                    self.journal_comparison.cancel_service_scan();
                    self.history = Some(Selection { endpoint, metric });
                }
            }
            Action::Metric(metric) => {
                if let Some(history) = &mut self.history {
                    history.metric = metric;
                }
            }
            Action::Round(index) => {
                let Some(host) = self
                    .history
                    .as_ref()
                    .and_then(|selection| self.host_history(&selection.endpoint))
                    .and_then(|history| history.rounds.get(index)?.host_index)
                else {
                    return;
                };
                self.history = None;
                self.journal_comparison.clear_services();
                if let Some(review) = &mut self.policy_review {
                    review.inspect_history_round(index, host);
                } else {
                    self.select(index);
                    if let Some((_, verdict)) = &mut self.selected {
                        verdict.filter(0);
                        verdict.show_host_first(host);
                    }
                }
            }
            Action::Back => self.history = None,
        }
    }

    pub(super) fn history_view(
        &self,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let selection = self.history.as_ref()?;
        let history = self.host_history(&selection.endpoint)?;
        let back = visit.clone();
        let metric_visit = visit.clone();
        let metric = ComboBox::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name("SSH Health history metric")
            .items_source(Metric::ALL.map(Metric::label))
            .selected_index(Some(selection.metric.index()))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| Metric::ALL.get(index))
                    .map_or(Message::ControlIdle, |metric| {
                        message(&metric_visit, Action::Metric(*metric))
                    })
            }));
        let rows = history.rounds.iter().enumerate().map(|(index, round)| {
            let status = round.caption();
            let row = if let Some(host) = round.host {
                let visit = visit.clone();
                StackPanel::new().spacing(4.0).children((
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .automation_name(format!("Inspect watch round {}", round.round))
                        .on_click(ctx.callback(move |_| message(&visit, Action::Round(index))))
                        .content(caption(&status)),
                    caption(&host.detail()),
                ))
            } else {
                caption(&status).into()
            };
            KeyedView::new(index, row)
        });
        Some(
            StackPanel::new().spacing(8.0).children((
                TextBlock::new()
                    .text("SSH Health watch host history")
                    .font_size(24.0),
                caption(&history.title()),
                caption(&format!("Policy · {}", safe_text(history.policy))),
                caption(&format!(
                    "{} of {} rounds recorded",
                    history.rounds.len(),
                    history.samples_requested
                )),
                Button::new()
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .on_click(ctx.callback(move |_| message(&back, Action::Back)))
                    .content("Back to watch round"),
                metric,
                plot::view(&history, selection.metric),
                StackPanel::new().spacing(10.0).keyed_children(rows),
            )),
        )
    }
}

fn message(visit: &Arc<()>, action: Action) -> Message {
    Message::Health(super::super::super::Action::GroupSaved(
        SavedAction::WatchHostHistory(visit.clone(), action),
    ))
}
