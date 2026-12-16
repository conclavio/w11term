//! Read the same protected snapshot as Model settings without invoking a GUI.
use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde::Serialize;
use std::io::Write;
use w11term::openrouter::ledger::{
    self, Period, Provider, Totals,
    budget::{Setting, Target},
};

pub(super) const VERB: &str = "analysis-usage";
pub(super) const HELP: &str = "w11term-cli analysis-usage [--period PERIOD] [--provider NAME] [--daily] [--compare]
w11term-cli analysis-usage --from YYYY-MM-DD --through YYYY-MM-DD [--provider NAME] [--daily] [--compare]
w11term-cli analysis-usage --budget [USD] [--daily]
Read this Windows user's local totals by provider. The default is since reset.
Filter totals, days and comparisons with --provider openrouter, openai, compatible or webui.
The monthly budget covers all providers and cannot be filtered.
Choose since-reset, today, last-7-days, last-30-days, this-month or last-month.
Periods use local calendar dates. The last 7 and 30 days include today.
Use --from and --through together for an inclusive range of local dates.
Add --daily to a dated period for daily totals by provider, oldest first.
Use --compare with a dated period for the preceding equal number of days.
spend_changes separates reply_count_effect_usd at the previous average from
average_cost_effect_usd at the selected count for fully priced providers in both periods.
Both periods must fit in the last 90 local dates.
Use --budget for this month against the saved reminder or enter a one-time USD amount.
Budget days_remaining includes today. remaining_per_day_usd divides the balance evenly
through month end, rounded down to nanodollars (null for a positive amount below one).
Older undated replies count only in since-reset.
Reported charges and OpenAI estimates are separate. No GUI or network required.
average_charged_usd and average_estimated_usd each use only replies with that price.
Free replies count. average_tokens, average_input_tokens and average_output_tokens
are per reply, rounded to hundredths, and require complete counts for that metric.
A missing average or a positive one that rounds to zero is null.
charged_per_million_tokens_usd and estimated_per_million_tokens_usd blend the
recorded costs over total tokens. Each requires a positive token total and
complete coverage by that price type and token counts. Otherwise it is null.";

fn dollars(n: u128) -> String {
    format!("{}.{:09}", n / 1_000_000_000, n % 1_000_000_000)
}

fn spend_changes(previous: &ledger::Report, selected: &ledger::Report) -> Vec<serde_json::Value> {
    let signed = |change: ledger::AmountChange| {
        let sign = if change.negative { "-" } else { "" };
        format!("{sign}{}", dollars(change.nanos))
    };
    [Provider::OpenRouter, Provider::OpenAI]
        .into_iter()
        .filter_map(|provider| {
            let before = previous.provider(provider);
            let after = selected.provider(provider);
            let change = after.spend_change_from(before, provider)?;
            Some(serde_json::json!({
                "provider": provider,
                "basis": if provider == Provider::OpenRouter { "charged" } else { "estimated" },
                "previous_replies": before.replies,
                "selected_replies": after.replies,
                "change_usd": signed(change.total),
                "reply_count_effect_usd": signed(change.reply_count),
                "average_cost_effect_usd": signed(change.average_cost),
            }))
        })
        .collect()
}

fn budget(target: Target, totals: Totals, through: NaiveDate) -> serde_json::Value {
    let progress = target.compare(totals);
    let pace = progress.daily_pace(through);
    serde_json::json!({
        "target_usd": dollars(target.nanos().into()),
        "counted_usd": dollars(progress.counted),
        "remaining_usd": dollars(progress.remaining.into()),
        "days_remaining": pace.days_remaining,
        "remaining_per_day_usd": pace.per_day.map(|n| dollars(n.into())),
        "over_usd": dollars(progress.over),
        "reached": progress.reached,
        "unpriced_replies": totals.unpriced_replies(),
    })
}

#[derive(Serialize)]
struct Summary {
    #[serde(flatten)]
    totals: Totals,
    unpriced_replies: u64,
    unmetered_replies: u64,
    charged_usd: Option<String>,
    estimated_usd: Option<String>,
    average_charged_usd: Option<String>,
    average_estimated_usd: Option<String>,
    charged_per_million_tokens_usd: Option<String>,
    estimated_per_million_tokens_usd: Option<String>,
    average_tokens: Option<String>,
    average_input_tokens: Option<String>,
    average_output_tokens: Option<String>,
}

impl From<Totals> for Summary {
    fn from(totals: Totals) -> Self {
        // Decimal strings are exact even in clients that decode numbers as
        // doubles. Keep missing prices distinct from confirmed free requests.
        Self {
            totals,
            unpriced_replies: totals.unpriced_replies(),
            unmetered_replies: totals.unmetered_replies(),
            charged_usd: (totals.priced_replies > 0).then(|| dollars(totals.cost_usd_nanos.into())),
            estimated_usd: (totals.estimated_replies > 0)
                .then(|| dollars(totals.estimated_usd_nanos.into())),
            average_charged_usd: totals.average_charge_nanos().map(|n| dollars(n.into())),
            average_estimated_usd: totals.average_estimate_nanos().map(|n| dollars(n.into())),
            charged_per_million_tokens_usd: totals
                .per_million_tokens_nanos(Provider::OpenRouter)
                .map(dollars),
            estimated_per_million_tokens_usd: totals
                .per_million_tokens_nanos(Provider::OpenAI)
                .map(dollars),
            average_tokens: totals.average_tokens().map(|n| n.to_string()),
            average_input_tokens: totals.average_input_tokens().map(|n| n.to_string()),
            average_output_tokens: totals.average_output_tokens().map(|n| n.to_string()),
        }
    }
}

#[derive(Serialize)]
struct Breakdown {
    provider: Provider,
    #[serde(flatten)]
    summary: Summary,
}

#[derive(Serialize)]
struct Daily {
    date: String,
    #[serde(flatten)]
    summary: Summary,
    providers: Vec<Breakdown>,
}

fn breakdown(selected: Option<Provider>, totals: impl Fn(Provider) -> Totals) -> Vec<Breakdown> {
    Provider::ALL
        .into_iter()
        .filter(|provider| selected.is_none_or(|p| p == *provider))
        .map(|provider| Breakdown {
            provider,
            summary: totals(provider).into(),
        })
        .collect()
}

fn daily_rows(report: &ledger::Report, selected: Option<Provider>) -> Vec<Daily> {
    report
        .daily
        .iter()
        .map(|&(date, totals)| Daily {
            date: date.to_string(),
            summary: totals.into(),
            providers: breakdown(selected, |provider| {
                report
                    .day_provider(date, provider)
                    .expect("date comes from the selected report")
            }),
        })
        .collect()
}

fn report_fields(
    report: &ledger::Report,
    dated: bool,
    daily: bool,
    selected: Option<Provider>,
) -> Result<serde_json::Value> {
    let mut fields = serde_json::json!({
        "totals": Summary::from(report.totals),
        "providers": breakdown(selected, |provider| report.provider(provider)),
    });
    if dated {
        fields["from"] = report.from.map(|day| day.to_string()).into();
        fields["through"] = report.through.map(|day| day.to_string()).into();
    }
    if daily {
        fields["daily"] = serde_json::to_value(daily_rows(report, selected))?;
    }
    Ok(fields)
}

fn local_date(flag: &str, text: &str) -> Result<NaiveDate> {
    ledger::parse_local_date(text)
        .with_context(|| format!("Use a valid YYYY-MM-DD date for {flag}"))
}

enum Window {
    Named(Period),
    Custom(NaiveDate, NaiveDate),
}

pub(super) fn run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let mut selected = None;
    let mut rest = Vec::new();
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        if flag != "--provider" {
            rest.push(flag.clone());
            continue;
        }
        if rest.last().is_some_and(|previous| {
            matches!(previous.as_str(), "--period" | "--from" | "--through")
        }) {
            bail!("Expected analysis-usage option value before --provider");
        }
        if selected.is_some() {
            bail!("Expected analysis-usage with only one --provider");
        }
        selected = Some(match iter.next().map(String::as_str) {
            Some("openrouter") => Provider::OpenRouter,
            Some("openai") => Provider::OpenAI,
            Some("compatible") => Provider::Compatible,
            Some("webui") => Provider::WebUI,
            _ => bail!("Choose --provider openrouter, openai, compatible or webui"),
        });
    }
    let mut period_args = rest.as_slice();
    let (mut daily, mut compare) = (false, false);
    // Remove switches at the edges, keeping --period and its value together.
    loop {
        let (flag, rest) = match period_args {
            [flag, rest @ ..] | [rest @ .., flag]
                if matches!(flag.as_str(), "--daily" | "--compare") =>
            {
                (flag, rest)
            }
            _ => break,
        };
        let seen = if flag == "--daily" {
            &mut daily
        } else {
            &mut compare
        };
        if *seen {
            bail!("Expected analysis-usage with only one {flag}");
        }
        *seen = true;
        period_args = rest;
    }
    if selected.is_some() && matches!(period_args, [flag, ..] if flag == "--budget") {
        bail!(
            "The monthly budget includes all providers. Use --period this-month with --provider."
        );
    }
    if compare && matches!(period_args, [flag, ..] if flag == "--budget") {
        bail!("--compare requires --period with a dated range or --from and --through");
    }
    let mut reminder = None;
    let window = match period_args {
        [] => Window::Named(Period::default()),
        [flag] if flag == "--budget" => {
            reminder = Some(Setting::load()?.target());
            Window::Named(Period::ThisMonth)
        }
        [flag, value] if flag == "--budget" => {
            reminder = Some(Some(value.parse::<Target>().map_err(anyhow::Error::msg)?));
            Window::Named(Period::ThisMonth)
        }
        [flag, value] if flag == "--period" => Window::Named(Period::ALL
            .into_iter()
            .find(|p| p.slug() == value)
            .context("Choose --period since-reset, today, last-7-days, last-30-days, this-month or last-month")?),
        [a, x, b, y] if a == "--from" && b == "--through" => {
            Window::Custom(local_date(a, x)?, local_date(b, y)?)
        }
        [a, x, b, y] if a == "--through" && b == "--from" => {
            Window::Custom(local_date(b, y)?, local_date(a, x)?)
        }
        _ => bail!("Expected analysis-usage [--period PERIOD | --from YYYY-MM-DD --through YYYY-MM-DD | --budget [USD]] [--daily] [--compare]"),
    };
    if (daily || compare) && matches!(window, Window::Named(Period::SinceReset)) {
        let flag = if compare { "--compare" } else { "--daily" };
        bail!("{flag} requires --period with a dated range or --from and --through");
    }
    let snapshot = ledger::load()?;
    let snapshot = match selected {
        Some(provider) => snapshot.for_provider(provider),
        None => snapshot,
    };
    let (slug, (report, prior)) = match window {
        Window::Named(period) if compare => (period.slug(), snapshot.report_with_previous(period)),
        Window::Named(period) => (period.slug(), (snapshot.report(period), None)),
        Window::Custom(from, through) => ("custom", snapshot.report_between(from, through)?),
    };
    let mut result = report_fields(&report, !args.is_empty(), daily, selected)?;
    if let Some(provider) = selected {
        result["provider"] = serde_json::to_value(provider)?;
    }
    result["version"] = 1.into();
    // Preserve the original version 1 shape for scripts without --period.
    if !args.is_empty() {
        result["period"] = slug.into();
        result["undated_replies"] = report.undated_replies.into();
    }
    if compare {
        let prior = prior.context("The comparison extends beyond the last 90 local dates. Choose a shorter or more recent period.")?;
        result["previous"] = report_fields(&prior, true, daily, selected)?;
        result["spend_changes"] = spend_changes(&prior, &report).into();
    }
    if let Some(target) = reminder {
        let through = report
            .through
            .context("Monthly report requires an end date")?;
        result["budget"] = target.map(|t| budget(t, report.totals, through)).into();
    }
    super::offline::write_reply(stdout, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monthly_progress_counts_known_costs_and_exposes_incomplete_coverage() {
        let row = budget(
            "0.02".parse().unwrap(),
            Totals {
                replies: 3,
                priced_replies: 1,
                estimated_replies: 1,
                cost_usd_nanos: 12_345_000,
                estimated_usd_nanos: 10_000_000,
                ..Default::default()
            },
            "2024-02-28".parse().unwrap(),
        );
        assert_eq!(row["target_usd"], "0.020000000");
        assert_eq!(row["counted_usd"], "0.022345000");
        assert_eq!(row["remaining_usd"], "0.000000000");
        assert_eq!(row["days_remaining"], 2);
        assert_eq!(row["remaining_per_day_usd"], "0.000000000");
        assert_eq!(row["over_usd"], "0.002345000");
        assert_eq!(row["reached"], true);
        assert_eq!(row["unpriced_replies"], 1);
    }

    #[test]
    fn monthly_pace_distinguishes_a_positive_fraction_from_an_exhausted_target() {
        let row = |cost_usd_nanos| {
            budget(
                "1.00".parse().unwrap(),
                Totals {
                    cost_usd_nanos,
                    ..Default::default()
                },
                "2026-12-29".parse().unwrap(),
            )
        };
        assert_eq!(row(0)["remaining_per_day_usd"], "0.333333333");
        assert_eq!(
            row(999_999_999).get("remaining_per_day_usd"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(row(1_000_000_000)["remaining_per_day_usd"], "0.000000000");
    }

    #[test]
    fn separate_free_estimated_and_unknown_prices_without_rounding() {
        let row = Summary::from(Totals {
            replies: 4,
            token_replies: 2,
            priced_replies: 1,
            estimated_replies: 2,
            estimated_usd_nanos: 9_007_199_254_740_993,
            ..Default::default()
        });
        assert_eq!(row.charged_usd.as_deref(), Some("0.000000000"));
        assert_eq!(row.average_charged_usd.as_deref(), Some("0.000000000"));
        assert_eq!(row.estimated_usd.as_deref(), Some("9007199.254740993"));
        assert_eq!(row.unpriced_replies, 1);
        assert_eq!(row.unmetered_replies, 2);
    }

    #[test]
    fn token_averages_are_decimal_strings_and_unknown_splits_remain_null() {
        let mut t = Totals {
            replies: 2,
            token_replies: 2,
            total_tokens: 3,
            prompt_tokens: 3,
            ..Default::default()
        };
        let legacy = serde_json::to_value(Summary::from(t)).unwrap();
        assert_eq!(legacy["average_tokens"], "1.50");
        assert_eq!(
            legacy.get("average_input_tokens"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            legacy.get("average_output_tokens"),
            Some(&serde_json::Value::Null)
        );
        t.split_replies = 2;
        let full = serde_json::to_value(Summary::from(t)).unwrap();
        assert_eq!(full["average_input_tokens"], "1.50");
        assert_eq!(full["average_output_tokens"], "0.00");
        t.replies += 1;
        let partial = serde_json::to_value(Summary::from(t)).unwrap();
        assert_eq!(
            partial.get("average_tokens"),
            Some(&serde_json::Value::Null)
        );
    }

    #[test]
    fn averages_use_separate_price_counts_and_never_round_a_positive_cost_to_free() {
        let row = Summary::from(Totals {
            replies: 9,
            priced_replies: 3,
            cost_usd_nanos: 100_000_001,
            estimated_replies: 4,
            estimated_usd_nanos: 2_000_000,
            ..Default::default()
        });
        assert_eq!(row.unpriced_replies, 2);
        assert_eq!(row.average_charged_usd.as_deref(), Some("0.033333334"));
        assert_eq!(row.average_estimated_usd.as_deref(), Some("0.000500000"));
        let tiny = Summary::from(Totals {
            replies: 4,
            priced_replies: 4,
            cost_usd_nanos: 1,
            ..Default::default()
        });
        assert_eq!(tiny.charged_usd.as_deref(), Some("0.000000001"));
        assert!(tiny.average_charged_usd.is_none());
        assert!(tiny.average_estimated_usd.is_none());
    }

    #[test]
    fn effective_rates_use_decimal_strings_and_never_pool_charges_with_estimates() {
        let mut totals = Totals {
            replies: 2,
            priced_replies: 2,
            token_replies: 2,
            total_tokens: 120,
            cost_usd_nanos: 400_000_000,
            ..Default::default()
        };
        let read = |totals| serde_json::to_value(Summary::from(totals)).unwrap();
        let charged = read(totals);
        assert_eq!(charged["charged_per_million_tokens_usd"], "3333.333333333");
        assert_eq!(
            charged.get("estimated_per_million_tokens_usd"),
            Some(&serde_json::Value::Null)
        );
        totals.priced_replies = 1;
        totals.estimated_replies = 1;
        let mixed = read(totals);
        assert!(mixed["charged_per_million_tokens_usd"].is_null());
        assert!(mixed["estimated_per_million_tokens_usd"].is_null());
        totals.priced_replies = 0;
        totals.cost_usd_nanos = 0;
        totals.estimated_replies = 2;
        let free = read(totals);
        assert_eq!(free["estimated_per_million_tokens_usd"], "0.000000000");
        assert_eq!(
            free.get("charged_per_million_tokens_usd"),
            Some(&serde_json::Value::Null)
        );
    }

    #[test]
    fn daily_rows_include_each_provider_even_on_quiet_days() {
        let report = ledger::Ledger::default().report(Period::Today);
        let rows = serde_json::to_value(daily_rows(&report, None)).unwrap();
        let providers = rows[0]["providers"].as_array().unwrap();
        assert_eq!(providers.len(), Provider::ALL.len());
        for (row, provider) in providers.iter().zip(Provider::ALL) {
            assert_eq!(row["provider"], serde_json::to_value(provider).unwrap());
            assert_eq!(row["replies"], 0);
            assert_eq!(row["total_tokens"], 0);
            assert!(row["charged_usd"].is_null());
            assert!(row["estimated_usd"].is_null());
            assert_eq!(
                row.get("average_charged_usd"),
                Some(&serde_json::Value::Null)
            );
            assert_eq!(
                row.get("average_estimated_usd"),
                Some(&serde_json::Value::Null)
            );
        }
    }

    #[test]
    fn daily_rows_keep_the_same_exact_amounts_as_period_totals() {
        let charge = 9_007_199_254_740_993;
        let row = Daily {
            date: "2024-02-29".into(),
            summary: Totals {
                replies: 3,
                priced_replies: 1,
                estimated_replies: 1,
                cost_usd_nanos: charge,
                token_replies: 1,
                total_tokens: 15,
                ..Default::default()
            }
            .into(),
            providers: breakdown(None, |provider| match provider {
                Provider::OpenRouter => Totals {
                    replies: 1,
                    priced_replies: 1,
                    cost_usd_nanos: charge,
                    ..Default::default()
                },
                Provider::OpenAI => Totals {
                    replies: 1,
                    estimated_replies: 1,
                    token_replies: 1,
                    total_tokens: 15,
                    ..Default::default()
                },
                Provider::WebUI => Totals {
                    replies: 1,
                    ..Default::default()
                },
                Provider::Compatible => Totals::default(),
            }),
        };
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(value["date"], "2024-02-29");
        assert_eq!(value["charged_usd"], "9007199.254740993");
        assert_eq!(value["estimated_usd"], "0.000000000");
        assert_eq!(value["average_charged_usd"], value["charged_usd"]);
        assert_eq!(value["average_estimated_usd"], value["estimated_usd"]);
        assert_eq!(value["unpriced_replies"], 1);
        let providers = &value["providers"];
        let router = &providers[Provider::OpenRouter as usize];
        assert_eq!(router["charged_usd"], value["charged_usd"]);
        assert_eq!(router["average_charged_usd"], value["charged_usd"]);
        assert!(router["average_estimated_usd"].is_null());
        assert_eq!(router["unmetered_replies"], 1);
        let openai = &providers[Provider::OpenAI as usize];
        assert_eq!(openai["estimated_usd"], value["estimated_usd"]);
        assert_eq!(openai["average_estimated_usd"], value["estimated_usd"]);
        assert!(openai["average_charged_usd"].is_null());
        assert_eq!(openai["total_tokens"], 15);
        assert_eq!(providers[Provider::WebUI as usize]["unpriced_replies"], 1);
    }
}
