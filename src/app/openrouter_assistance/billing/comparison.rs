//! Compare recorded usage on adjacent local dates. Missing prices and counts
//! cannot establish a change, even if one of the two totals is zero.
use super::*;

#[derive(Clone, Copy)]
enum Reading {
    Missing,
    Partial(u64),
    Complete(u64),
}

impl Reading {
    fn measured(total: u64, covered: u64, replies: u64) -> Self {
        match covered {
            0 => Self::Missing,
            n if n == replies => Self::Complete(total),
            _ => Self::Partial(total),
        }
    }

    fn display(self, format: fn(u64) -> String) -> String {
        match self {
            Self::Missing => "—".into(),
            Self::Partial(value) => format!("{} (partial)", format(value)),
            Self::Complete(value) => format(value),
        }
    }
}

fn change_sign<T: Ord>(a: T, b: T) -> &'static str {
    match b.cmp(&a) {
        std::cmp::Ordering::Greater => "+",
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
    }
}

fn cells(label: &str, [before, after]: [Reading; 2], format: fn(u64) -> String) -> [String; 4] {
    let change = match (before, after) {
        (Reading::Complete(a), Reading::Complete(b)) => {
            let sign = change_sign(a, b);
            format!("{sign}{}", format(b.abs_diff(a)))
        }
        _ => "—".into(),
    };
    [
        label.into(),
        before.display(format),
        after.display(format),
        change,
    ]
}

fn token_rows(totals: [Totals; 2]) -> Vec<[String; 4]> {
    let count = |n: u64| n.to_string();
    let mut rows = vec![cells(
        "Tokens",
        totals.map(|t| Reading::measured(t.total_tokens, t.token_replies, t.replies)),
        count,
    )];
    // Component sums may include legacy or partial replies. They are usable
    // only on the side where every reply has a consistent breakdown.
    let parts = totals.map(|t| {
        if t.has_token_breakdown() {
            [
                Reading::Complete(t.prompt_tokens),
                Reading::Complete(t.completion_tokens),
            ]
        } else {
            [Reading::Missing; 2]
        }
    });
    if totals.iter().any(|t| t.has_token_breakdown()) {
        rows.push(cells("Input tokens", parts.map(|p| p[0]), count));
        rows.push(cells("Output tokens", parts.map(|p| p[1]), count));
    }
    if totals.iter().any(|t| t.replies > 1) {
        for (label, [previous, current]) in [
            ("Tokens per reply", totals.map(Totals::average_tokens)),
            ("Input per reply", totals.map(Totals::average_input_tokens)),
            (
                "Output per reply",
                totals.map(Totals::average_output_tokens),
            ),
        ] {
            if previous.is_none() && current.is_none() {
                continue;
            }
            let show =
                |m: Option<ledger::TokenMean>| m.map_or_else(|| "—".into(), |n| n.to_string());
            let change = match (previous, current) {
                (Some(a), Some(b)) => {
                    let sign = change_sign(a, b);
                    format!("{sign}{}", b.abs_diff(a))
                }
                _ => "—".into(),
            };
            rows.push([label.into(), show(previous), show(current), change]);
        }
    }
    rows
}

fn average_price(provider: Provider, totals: Totals) -> Reading {
    let (average, count) = match provider {
        Provider::OpenRouter => (totals.average_charge_nanos(), totals.priced_replies),
        Provider::OpenAI => (totals.average_estimate_nanos(), totals.estimated_replies),
        _ => return Reading::Missing,
    };
    average.map_or(Reading::Missing, |n| {
        Reading::measured(n, count, totals.replies)
    })
}

fn effective_rate_row(provider: Provider, [before, after]: [Totals; 2]) -> Option<[String; 4]> {
    let label = match provider {
        Provider::OpenRouter => "OpenRouter per 1M tokens",
        Provider::OpenAI => "OpenAI est. per 1M tokens",
        _ => return None,
    };
    let a = before.per_million_tokens_nanos(provider)?;
    let b = after.per_million_tokens_nanos(provider)?;
    if a == 0 && b == 0 {
        return None;
    }
    Some([
        label.into(),
        usd_total(a),
        usd_total(b),
        format!("{}{}", change_sign(a, b), usd_total(b.abs_diff(a))),
    ])
}

fn rows(reports: [&ledger::Report; 2]) -> Vec<[String; 4]> {
    let count = |n: u64| n.to_string();
    let totals = reports.map(|r| r.totals);
    let mut rows = vec![cells(
        "Replies",
        totals.map(|t| Reading::Complete(t.replies)),
        count,
    )];
    for (provider, label) in [
        (Provider::OpenRouter, "OpenRouter charged"),
        (Provider::OpenAI, "OpenAI estimated"),
    ] {
        let usage = reports.map(|r| r.provider(provider));
        if usage.iter().any(|t| t.replies != 0) {
            let prices = usage.map(|t| {
                if provider == Provider::OpenRouter {
                    Reading::measured(t.cost_usd_nanos, t.priced_replies, t.replies)
                } else {
                    Reading::measured(t.estimated_usd_nanos, t.estimated_replies, t.replies)
                }
            });
            rows.push(cells(label, prices, usd));
            let means = usage.map(|t| average_price(provider, t));
            if means.iter().any(|m| !matches!(m, Reading::Missing)) {
                let label = if provider == Provider::OpenRouter {
                    "OpenRouter per reply"
                } else {
                    "OpenAI est. per reply"
                };
                rows.push(cells(label, means, usd));
            }
            if let Some(row) = effective_rate_row(provider, usage) {
                rows.push(row);
            }
        }
    }
    if totals.iter().any(|t| t.unpriced_replies() > 0) {
        rows.push(cells(
            "Unpriced replies",
            totals.map(|t| Reading::Complete(t.unpriced_replies())),
            count,
        ));
    }
    rows.extend(token_rows(totals));
    if totals.iter().any(|t| t.unmetered_replies() > 0) {
        rows.push(cells(
            "Missing token totals",
            totals.map(|t| Reading::Complete(t.unmetered_replies())),
            count,
        ));
    }
    rows
}

fn range(report: &ledger::Report) -> String {
    match (report.from, report.through) {
        (Some(from), Some(through)) if from == through => from.to_string(),
        (Some(from), Some(through)) => format!("{from} to {through}"),
        _ => String::new(),
    }
}

fn signed(change: ledger::AmountChange) -> String {
    let sign = if change.negative {
        "−"
    } else if change.nanos == 0 {
        ""
    } else {
        "+"
    };
    format!("{sign}{}", usd_total(change.nanos))
}

fn explanation(provider: Provider, before: Totals, after: Totals) -> Option<String> {
    let change = after.spend_change_from(before, provider)?;
    if change.total.nanos == 0 && change.reply_count.nanos == 0 {
        return None;
    }
    let label = match provider {
        Provider::OpenRouter => "OpenRouter charges",
        Provider::OpenAI => "OpenAI estimates",
        _ => return None,
    };
    Some(format!(
        "{label} {} · {} → {} replies\nReply count at the previous average {} · Change in average cost {}",
        signed(change.total),
        before.replies,
        after.replies,
        signed(change.reply_count),
        signed(change.average_cost),
    ))
}

fn table(previous: &ledger::Report, selected: &ledger::Report) -> View {
    let widths = [1.55, 1.0, 1.0, 1.0];
    let columns = ["Recorded usage", "Previous", "Selected", "Change"].map(str::to_owned);
    let mut fields = vec![KeyedView::new(
        "header",
        daily::table_row(columns, true, widths),
    )];
    for cells in rows([previous, selected]) {
        fields.push(KeyedView::new(
            cells[0].clone(),
            daily::table_row(cells, false, widths),
        ));
    }
    let details = |provider| {
        explanation(
            provider,
            previous.provider(provider),
            selected.provider(provider),
        )
        .map_or_else(View::empty, |text| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
                .into()
        })
    };
    StackPanel::new().spacing(8.0).children((
        TextBlock::new()
            .text(format!("Previous · {}\nSelected · {}", range(previous), range(selected)))
            .text_wrapping(TextWrapping::Wrap),
        details(Provider::OpenRouter),
        details(Provider::OpenAI),
        StackPanel::new().spacing(1.0).keyed_children(fields),
        TextBlock::new().font_size(12.0)
            .text("Change is selected minus previous. A dash means a value is unavailable. Price averages include free replies and exclude unknown prices. Cost per 1M tokens blends input, output, caching and fees. Tokens per reply require complete counts. Partial values omit missing data. Today is still in progress.")
            .text_wrapping(TextWrapping::Wrap),
    ))
}

impl Panel {
    pub(super) fn comparison(
        &self,
        previous: &ledger::Report,
        selected: &ledger::Report,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let ticket = self.ticket.clone();
        let title = match previous.daily.len() {
            1 => "Compare with previous day".to_owned(),
            n => format!("Compare with previous {n} days"),
        };
        Expander::new()
            .automation_name(&title)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.comparing)
            .on_is_expanded_changed(ctx.callback(move |open| {
                message(super::super::Action::Billing(
                    id,
                    Action(ticket.clone(), Edit::Compare(open)),
                ))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(title)),
                SlotView::new(
                    ExpanderSlot::Content,
                    if self.comparing {
                        table(previous, selected)
                    } else {
                        View::empty()
                    },
                ),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explain_offsetting_changes_but_skip_incomplete_and_unchanged_prices() {
        let before = Totals {
            replies: 1,
            priced_replies: 1,
            cost_usd_nanos: 400_000_000,
            ..Default::default()
        };
        let after = Totals {
            replies: 2,
            priced_replies: 2,
            ..before
        };
        let text = explanation(Provider::OpenRouter, before, after).unwrap();
        assert!(text.contains("OpenRouter charges $0.00 · 1 → 2 replies"));
        assert!(text.contains("previous average +$0.40") && text.ends_with("average cost −$0.40"));
        assert!(explanation(Provider::OpenRouter, before, before).is_none());
        assert!(
            explanation(
                Provider::OpenRouter,
                Totals {
                    replies: 2,
                    ..before
                },
                after
            )
            .is_none()
        );
    }

    #[test]
    fn compare_effective_prices_only_with_two_usable_periods() {
        let before = Totals {
            replies: 2,
            priced_replies: 2,
            token_replies: 2,
            total_tokens: 100_000,
            cost_usd_nanos: 100_000_000,
            ..Default::default()
        };
        let after = Totals {
            total_tokens: 200_000,
            ..before
        };
        let free = Totals {
            cost_usd_nanos: 0,
            ..after
        };
        let row = |a, b| effective_rate_row(Provider::OpenRouter, [a, b]);
        assert_eq!(
            row(before, after).unwrap(),
            ["OpenRouter per 1M tokens", "$1.00", "$0.50", "−$0.50"]
        );
        assert_eq!(row(free, before).unwrap()[3], "+$1.00");
        assert_eq!(row(free, free), None);
        assert_eq!(
            row(
                Totals {
                    priced_replies: 1,
                    ..before
                },
                after
            ),
            None
        );
        assert_eq!(
            row(
                before,
                Totals {
                    token_replies: 1,
                    ..after
                }
            ),
            None
        );
        assert_eq!(effective_rate_row(Provider::OpenAI, [before, after]), None);
    }

    #[test]
    fn per_reply_changes_need_complete_prices_in_each_provider_period() {
        let row = |n, amount| {
            average_price(
                Provider::OpenRouter,
                Totals {
                    replies: 4,
                    priced_replies: n,
                    cost_usd_nanos: amount,
                    ..Default::default()
                },
            )
        };
        assert_eq!(
            cells("avg", [row(4, 0), row(4, 100_000_000)], usd),
            ["avg", "$0.00", "$0.025", "+$0.025"]
        );
        assert_eq!(
            cells("avg", [row(2, 0), row(4, 100_000_000)], usd),
            ["avg", "$0.00 (partial)", "$0.025", "—"]
        );
        assert_eq!(
            cells("avg", [row(0, 0), row(4, 1)], usd),
            ["avg", "—", "—", "—"]
        );
    }

    #[test]
    fn input_and_output_changes_require_complete_counts_on_both_sides() {
        let full = |input, output| Totals {
            replies: 1,
            token_replies: 1,
            split_replies: 1,
            prompt_tokens: input,
            completion_tokens: output,
            total_tokens: input + output,
            ..Default::default()
        };
        let before = full(80, 20);
        let after = full(120, 0);
        let rows = token_rows([before, after]);
        assert_eq!(rows[0], ["Tokens", "100", "120", "+20"]);
        assert_eq!(rows[1], ["Input tokens", "80", "120", "+40"]);
        assert_eq!(rows[2], ["Output tokens", "20", "0", "−20"]);
        let old = Totals {
            split_replies: 0,
            ..before
        };
        let rows = token_rows([old, after]);
        assert_eq!(rows[0], ["Tokens", "100", "120", "+20"]);
        assert_eq!(rows[1], ["Input tokens", "—", "120", "—"]);
        assert_eq!(rows[2], ["Output tokens", "—", "0", "—"]);
        assert_eq!(token_rows([old, Totals::default()]).len(), 1);
    }

    #[test]
    fn token_averages_can_fall_as_totals_rise_and_require_complete_periods() {
        let a = Totals {
            replies: 1,
            token_replies: 1,
            split_replies: 1,
            total_tokens: 120,
            prompt_tokens: 100,
            completion_tokens: 20,
            ..Default::default()
        };
        let b = Totals {
            replies: 2,
            token_replies: 2,
            split_replies: 2,
            total_tokens: 201,
            prompt_tokens: 160,
            completion_tokens: 41,
            ..Default::default()
        };
        assert_eq!(token_rows([a, a]).len(), 3);
        let rows = token_rows([a, b]);
        assert_eq!(rows[3], ["Tokens per reply", "120.00", "100.50", "−19.50"]);
        assert_eq!(rows[4], ["Input per reply", "100.00", "80.00", "−20.00"]);
        assert_eq!(rows[5], ["Output per reply", "20.00", "20.50", "+0.50"]);
        let old = Totals {
            split_replies: 0,
            ..a
        };
        let rows = token_rows([old, b]);
        assert_eq!(rows[4], ["Input per reply", "—", "80.00", "—"]);
        let partial = Totals { replies: 3, ..b };
        let rows = token_rows([a, partial]);
        assert_eq!(rows[3], ["Tokens per reply", "120.00", "—", "—"]);
        assert_eq!(token_rows([partial, partial]).len(), 1);
    }

    #[test]
    fn differences_are_exact_and_require_two_complete_readings() {
        use Reading::{Complete, Missing};
        assert_eq!(
            cells("cost", [Complete(1), Complete(0)], usd),
            ["cost", "$0.000000001", "$0.00", "−$0.000000001"]
        );
        assert_eq!(
            cells("cost", [Missing, Complete(0)], usd),
            ["cost", "—", "$0.00", "—"]
        );
        assert_eq!(
            cells("cost", [Complete(0), Reading::measured(5, 1, 2)], usd),
            ["cost", "$0.00", "$0.000000005 (partial)", "—"]
        );
        assert_eq!(
            cells("tokens", [Complete(0), Complete(u64::MAX)], |n| n
                .to_string())[3],
            format!("+{}", u64::MAX)
        );
        assert_eq!(
            cells("tokens", [Reading::measured(0, 0, 1), Complete(0)], |n| n
                .to_string())[3],
            "—"
        );
    }

    #[test]
    fn changing_period_retires_comparison_callbacks_and_refresh_preserves_expansion() {
        let mut panel = Panel::default();
        panel.loaded(Ledger::default(), None);
        let period = |choice| Edit::Period(Period::ALL.iter().position(|&p| p == choice));
        panel.apply(Action(panel.ticket.clone(), period(Period::Last7Days)));
        panel.apply(Action(panel.ticket.clone(), Edit::Compare(true)));
        panel.loaded(Ledger::default(), None);
        assert!(panel.comparing);
        let ticket = panel.ticket.clone();
        panel.apply(Action(panel.ticket.clone(), period(Period::Today)));
        panel.apply(Action(ticket, Edit::Compare(true)));
        assert!(!panel.comparing);
    }
}
