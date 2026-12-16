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

    fn peak(self, days: &[(NaiveDate, Totals)]) -> Option<(u64, NaiveDate)> {
        // Compare the date second so a tie always opens the most recent reading.
        days.iter()
            .filter_map(|(day, totals)| Some((self.reading(*totals)?, *day)))
            .max()
    }

    fn plot(
        self,
        days: &[(NaiveDate, Totals)],
        money_scale: u64,
        selected: NaiveDate,
        link: impl FnOnce(&str, NaiveDate) -> View,
    ) -> Option<KeyedView> {
        let (peak, date) = self.peak(days)?;
        let (label, color) = match self {
            Self::Charged => ("OpenRouter charges", Color::rgb(86, 188, 240)),
            Self::Estimated => ("OpenAI estimates", Color::rgb(223, 175, 95)),
            Self::Tokens => ("Tokens", Color::rgb(105, 200, 163)),
            Self::Replies => ("Replies", Color::rgb(159, 168, 245)),
        };
        let (scale, top) = match self {
            Self::Charged | Self::Estimated => (money_scale, usd(peak)),
            _ => (peak, peak.to_string()),
        };
        let cells = days.iter().enumerate().map(|(i, (day, totals))| {
            let hint = if *day == selected {
                caption(&format!("{day} · Selected"), *totals)
            } else {
                caption(&day.to_string(), *totals)
            };
            let cell = Border::new()
                .grid_column(i as i32)
                .border_thickness(Thickness::new(0.0, 0.0, 0.0, 2.0))
                .border_brush(if *day == selected {
                    Color::rgb(234, 240, 247)
                } else {
                    Color::rgb(48, 48, 52)
                })
                .background(if *day == selected {
                    Color::rgb(75, 86, 99)
                } else {
                    Color::rgb(48, 48, 52)
                })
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
        Some(KeyedView::new(
            label,
            StackPanel::new().spacing(3.0).children((
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        TextBlock::new()
                            .text(format!("{label} · Daily peak {top}"))
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap),
                        link(label, date),
                    )),
                Grid::new()
                    .height(HEIGHT + 2.0)
                    .columns((0..days.len()).map(|_| GridLength::STAR))
                    .column_spacing(2.0)
                    .keyed_children(cells),
            )),
        ))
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

// A row belongs to a single provider. Report incomplete coverage explicitly
// so a free reply never turns an unpriced one into an apparent zero charge.
fn day_cells(provider: Provider, totals: Totals) -> [String; 4] {
    let tokens = match (totals.token_replies, totals.unmetered_replies()) {
        (0, _) => "Unknown".into(),
        (_, 0) => totals.total_tokens.to_string(),
        (_, missing) => format!("{} · {missing} missing", totals.total_tokens),
    };
    let mut cost = if totals.priced_replies != 0 {
        format!("Charged {}", usd(totals.cost_usd_nanos))
    } else if totals.estimated_replies != 0 {
        format!("Estimated {}", usd(totals.estimated_usd_nanos))
    } else {
        "Unpriced".into()
    };
    if (1..totals.replies).contains(&totals.unpriced_replies()) {
        let _ = write!(cost, " · {} unpriced", totals.unpriced_replies());
    }
    [
        provider.label().to_owned(),
        totals.replies.to_string(),
        tokens,
        cost,
    ]
}

fn row(cells: [String; 4], header: bool) -> View {
    table_row(cells, header, [1.3, 0.7, 1.2, 2.0])
}

pub(super) fn table_row(cells: [String; 4], header: bool, widths: [f64; 4]) -> View {
    let cell = |column: i32| {
        let block = TextBlock::new()
            .grid_column(column)
            .text(&cells[column as usize])
            .horizontal_alignment(if column == 0 {
                HorizontalAlignment::Stretch
            } else {
                HorizontalAlignment::Right
            })
            .text_wrapping(TextWrapping::Wrap);
        if header {
            block
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(Color::rgb(181, 201, 222))
        } else {
            block
        }
    };
    Border::new()
        .background(if header {
            Color::rgb(42, 47, 54)
        } else {
            Color::rgb(35, 37, 41)
        })
        .padding(Thickness::xy(8.0, 5.0))
        .content(
            Grid::new()
                .columns(widths.map(GridLength::Star))
                .column_spacing(8.0)
                .children((cell(0), cell(1), cell(2), cell(3))),
        )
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
        let index = selected(days, self.day);
        let (day, totals) = days[index];
        let peak_link = |label: &str, date: NaiveDate| {
            let ticket = self.ticket.clone();
            HyperlinkButton::new()
                .grid_column(1)
                .automation_name(format!("Show {label} peak on {date}"))
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    message(super::super::Action::Billing(
                        id,
                        Action(ticket.clone(), Edit::Day(date)),
                    ))
                }))
                .content(date.to_string().as_str())
        };
        let mut fields = Vec::new();
        for metric in [
            Metric::Charged,
            Metric::Estimated,
            Metric::Tokens,
            Metric::Replies,
        ] {
            fields.extend(metric.plot(days, scale, day, peak_link));
        }
        fields.push(line("legend", "Oldest to newest · Choose a peak date to see that day below. Dollar charts share a scale. A thin bar means zero. A blank means no reading."));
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
        if totals.replies != 0 {
            let header = ["Provider", "Replies", "Tokens", "Cost"].map(str::to_owned);
            let rows = Provider::ALL.into_iter().filter_map(|provider| {
                let totals = report
                    .day_provider(day, provider)
                    .filter(|t| t.replies != 0)?;
                let detail = row(day_cells(provider, totals), false)
                    .tooltip_with(title_tools::below(provider_caption(provider, totals)));
                Some(KeyedView::new(provider.label(), detail))
            });
            fields.push(KeyedView::new(
                "providers",
                StackPanel::new().spacing(1.0).keyed_children(
                    std::iter::once(KeyedView::new("header", row(header, true))).chain(rows),
                ),
            ));
        }
        StackPanel::new().spacing(8.0).keyed_children(fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_use_each_metrics_latest_measured_maximum_including_free_days() {
        let first = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let second = first.succ_opt().unwrap();
        let third = second.succ_opt().unwrap();
        let free = Totals {
            replies: 1,
            priced_replies: 1,
            ..Default::default()
        };
        let paid = Totals {
            cost_usd_nanos: 42,
            ..free
        };
        let direct = Totals {
            replies: 1,
            estimated_replies: 1,
            estimated_usd_nanos: 100,
            ..Default::default()
        };
        let days = [(first, paid), (second, free), (third, direct)];
        assert_eq!(Metric::Charged.peak(&days), Some((42, first)));
        assert_eq!(Metric::Estimated.peak(&days), Some((100, third)));
        assert_eq!(Metric::Replies.peak(&days), Some((1, third)));
        assert_eq!(Metric::Charged.peak(&days[1..]), Some((0, second)));
        assert_eq!(Metric::Tokens.peak(&days), None);
        assert_eq!(Metric::Replies.peak(&[]), None);
    }

    #[test]
    fn daily_rows_distinguish_missing_readings_from_free_or_estimated_usage() {
        let partial = Totals {
            replies: 3,
            priced_replies: 1,
            token_replies: 2,
            total_tokens: 512,
            ..Default::default()
        };
        assert_eq!(
            day_cells(Provider::OpenRouter, partial),
            [
                "OpenRouter",
                "3",
                "512 · 1 missing",
                "Charged $0.00 · 2 unpriced"
            ]
        );
        let unpriced = Totals {
            replies: 1,
            ..Default::default()
        };
        assert_eq!(
            day_cells(Provider::WebUI, unpriced),
            ["Open WebUI", "1", "Unknown", "Unpriced"]
        );
        let estimate = Totals {
            estimated_replies: 1,
            estimated_usd_nanos: 1234,
            token_replies: 1,
            total_tokens: 22,
            ..unpriced
        };
        assert_eq!(
            day_cells(Provider::OpenAI, estimate),
            ["OpenAI", "1", "22", "Estimated $0.000001234"]
        );
    }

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
