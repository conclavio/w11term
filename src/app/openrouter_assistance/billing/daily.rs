//! Bar strips share a local date axis. A missing measurement has no bar,
//! while an explicitly reported zero keeps a thin baseline.
use super::*;

const HEIGHT: f64 = 36.0;

#[derive(Clone, Copy)]
enum Metric {
    Charged,
    Estimated,
    Tokens,
    Replies,
}

impl Metric {
    fn reading(self, t: Totals) -> Option<u64> {
        match self {
            Self::Charged => (t.priced_replies != 0).then_some(t.cost_usd_nanos),
            Self::Estimated => (t.estimated_replies != 0).then_some(t.estimated_usd_nanos),
            Self::Tokens => (t.token_replies != 0).then_some(t.total_tokens),
            Self::Replies => (t.replies != 0).then_some(t.replies),
        }
    }

    fn plot(self, days: &[(NaiveDate, Totals)], money_scale: u64) -> KeyedView {
        let (label, color) = match self {
            Self::Charged => ("OpenRouter charges", Color::rgb(86, 188, 240)),
            Self::Estimated => ("OpenAI estimates", Color::rgb(223, 175, 95)),
            Self::Tokens => ("Tokens", Color::rgb(105, 200, 163)),
            Self::Replies => ("Replies", Color::rgb(159, 168, 245)),
        };
        let peak = days
            .iter()
            .filter_map(|(_, t)| self.reading(*t))
            .max()
            .unwrap_or(0);
        let (scale, top) = match self {
            Self::Charged | Self::Estimated => (money_scale, usd(peak)),
            _ => (peak, peak.to_string()),
        };
        let cells = days.iter().enumerate().map(|(i, (day, totals))| {
            let hint = caption(&day.to_string(), *totals);
            let cell = Border::new()
                .grid_column(i as i32)
                .background(Color::rgb(48, 48, 52))
                .automation_name(&hint);
            let cell = if let Some(value) = self.reading(*totals) {
                let height = if value == 0 {
                    1.0
                } else {
                    (HEIGHT * value as f64 / scale.max(1) as f64).max(3.0)
                };
                cell.content(
                    Border::new()
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .height(height)
                        .background(color),
                )
            } else {
                cell.into()
            };
            KeyedView::new(day.to_string(), cell.tooltip_with(title_tools::below(hint)))
        });
        KeyedView::new(
            label,
            StackPanel::new().spacing(3.0).children((
                TextBlock::new()
                    .text(format!("{label} · Daily peak {top}"))
                    .text_wrapping(TextWrapping::Wrap),
                Border::new().height(HEIGHT).content(
                    Grid::new()
                        .columns((0..days.len()).map(|_| GridLength::STAR))
                        .column_spacing(2.0)
                        .keyed_children(cells),
                ),
            )),
        )
    }
}

fn selected(days: &[(NaiveDate, Totals)], chosen: Option<NaiveDate>) -> usize {
    days.iter()
        .position(|(day, _)| Some(*day) == chosen)
        .or_else(|| days.iter().rposition(|(_, t)| t.replies > 0))
        .unwrap_or(0)
}

fn money_scale(days: &[(NaiveDate, Totals)]) -> u64 {
    days.iter()
        .map(|(_, t)| t.cost_usd_nanos.max(t.estimated_usd_nanos))
        .max()
        .unwrap_or(0)
}

impl Panel {
    pub(super) fn chart(
        &self,
        report: &ledger::Report,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let ticket = self.ticket.clone();
        let title = "Daily usage";
        Expander::new()
            .automation_name(title)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(move |open| {
                message(super::super::Action::Billing(
                    id,
                    Action(ticket.clone(), Edit::Expand(open)),
                ))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(title)),
                SlotView::new(
                    ExpanderSlot::Content,
                    if self.expanded {
                        self.plots(report, id, ctx, idle)
                    } else {
                        View::empty()
                    },
                ),
            ])
    }

    fn plots(
        &self,
        report: &ledger::Report,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let days = &report.daily;
        let scale = money_scale(days);
        let mut fields = Vec::new();
        for metric in [
            Metric::Charged,
            Metric::Estimated,
            Metric::Tokens,
            Metric::Replies,
        ] {
            if metric.reading(report.totals).is_some() {
                fields.push(metric.plot(days, scale));
            }
        }
        fields.push(line("legend", "Oldest to newest · Dollar charts share a scale. A thin line means zero. A blank means no reading."));
        let index = selected(days, self.day);
        let (day, totals) = days[index];
        let dates = days.iter().map(|(d, _)| *d).collect::<Vec<_>>();
        let ticket = self.ticket.clone();
        fields.push(KeyedView::new(
            "details",
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(10.0)
                .children((
                    ComboBox::new()
                        .automation_name("Usage date")
                        .items_source(dates.iter().map(|d| d.to_string()).collect::<Vec<_>>())
                        .selected_index(Some(index))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            let date = index.and_then(|i| dates.get(i)).copied().unwrap_or(day);
                            message(super::super::Action::Billing(
                                id,
                                Action(ticket.clone(), Edit::Day(date)),
                            ))
                        })),
                    TextBlock::new()
                        .grid_column(1)
                        .text(if totals.replies == 0 {
                            "No replies recorded".to_string()
                        } else {
                            caption("Day", totals)
                        })
                        .text_wrapping(TextWrapping::Wrap)
                        .vertical_alignment(VerticalAlignment::Center),
                )),
        ));
        StackPanel::new().spacing(8.0).keyed_children(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charts_distinguish_free_unpriced_and_empty_days_and_share_one_dollar_scale() {
        let free = Totals {
            replies: 1,
            priced_replies: 1,
            ..Default::default()
        };
        let unknown = Totals {
            replies: 1,
            ..Default::default()
        };
        assert_eq!(Metric::Charged.reading(free), Some(0));
        assert_eq!(Metric::Charged.reading(unknown), None);
        assert_eq!(Metric::Tokens.reading(unknown), None);
        assert_eq!(Metric::Replies.reading(unknown), Some(1));
        assert_eq!(Metric::Replies.reading(Totals::default()), None);
        let start = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let next = start.succ_opt().unwrap();
        let last = next.succ_opt().unwrap();
        let day = Totals {
            replies: 2,
            cost_usd_nanos: 1,
            estimated_usd_nanos: u64::MAX,
            priced_replies: 1,
            estimated_replies: 1,
            ..Default::default()
        };
        let days = [(start, free), (next, day), (last, Totals::default())];
        assert_eq!(money_scale(&days), u64::MAX);
        assert_eq!(selected(&days, Some(last)), 2);
        assert_eq!(selected(&days, None), 1);
        assert_eq!(selected(&days, start.pred_opt()), 1);
    }
}
