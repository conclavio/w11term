//! Read the same protected snapshot as Model settings without invoking a GUI.
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::io::Write;
use w11term::openrouter::ledger::{
    self, Period, Provider, Totals,
    budget::{Setting, Target},
};

pub(super) const VERB: &str = "analysis-usage";
pub(super) const HELP: &str = "w11term-cli analysis-usage [--period PERIOD] [--daily]
w11term-cli analysis-usage --budget [USD] [--daily]
Read this Windows user's local totals by provider. The default is since reset.
Choose since-reset, today, last-7-days, last-30-days, this-month or last-month.
Periods use local calendar dates. The last 7 and 30 days include today.
Add --daily to a dated period to include one row per day, oldest first.
Use --budget for this month against the saved reminder or enter a one-time USD amount.
Older undated replies count only in since-reset.
Reported charges and OpenAI estimates are separate. No GUI or network required.";

fn dollars(n: u128) -> String {
    format!("{}.{:09}", n / 1_000_000_000, n % 1_000_000_000)
}

fn budget(target: Target, totals: Totals) -> serde_json::Value {
    let progress = target.compare(totals);
    serde_json::json!({
        "target_usd": dollars(target.nanos().into()),
        "counted_usd": dollars(progress.counted),
        "remaining_usd": dollars(progress.remaining.into()),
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
}

pub(super) fn run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (period_args, daily) = match args {
        [flag, rest @ ..] if flag == "--daily" => (rest, true),
        [rest @ .., flag] if flag == "--daily" => (rest, true),
        _ => (args, false),
    };
    let mut reminder = None;
    let period = match period_args {
        [] => Period::default(),
        [flag] if flag == "--budget" => {
            reminder = Some(Setting::load()?.target());
            Period::ThisMonth
        }
        [flag, value] if flag == "--budget" => {
            reminder = Some(Some(value.parse::<Target>().map_err(anyhow::Error::msg)?));
            Period::ThisMonth
        }
        [flag, value] if flag == "--period" => Period::ALL
            .into_iter()
            .find(|p| p.slug() == value)
            .context("Choose --period since-reset, today, last-7-days, last-30-days, this-month or last-month")?,
        _ => bail!("Expected analysis-usage [--period PERIOD | --budget [USD]] [--daily]"),
    };
    if daily && period == Period::SinceReset {
        bail!(
            "--daily requires --period today, last-7-days, last-30-days, this-month or last-month"
        );
    }
    let report = ledger::load()?.report(period);
    let providers = Provider::ALL.map(|provider| Breakdown {
        provider,
        summary: report.provider(provider).into(),
    });
    let mut result = serde_json::json!({
        "version": 1,
        "totals": Summary::from(report.totals),
        "providers": providers,
    });
    // Preserve the original version 1 shape for scripts without --period.
    if !args.is_empty() {
        result["period"] = period.slug().into();
        result["from"] = report.from.map(|day| day.to_string()).into();
        result["through"] = report.through.map(|day| day.to_string()).into();
        result["undated_replies"] = report.undated_replies.into();
    }
    if daily {
        let rows: Vec<_> = report
            .daily
            .into_iter()
            .map(|(date, totals)| Daily {
                date: date.to_string(),
                summary: totals.into(),
            })
            .collect();
        result["daily"] = serde_json::to_value(rows)?;
    }
    if let Some(target) = reminder {
        result["budget"] = target.map(|t| budget(t, report.totals)).into();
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
        );
        assert_eq!(row["target_usd"], "0.020000000");
        assert_eq!(row["counted_usd"], "0.022345000");
        assert_eq!(row["remaining_usd"], "0.000000000");
        assert_eq!(row["over_usd"], "0.002345000");
        assert_eq!(row["reached"], true);
        assert_eq!(row["unpriced_replies"], 1);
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
        assert_eq!(row.estimated_usd.as_deref(), Some("9007199.254740993"));
        assert_eq!(row.unpriced_replies, 1);
        assert_eq!(row.unmetered_replies, 2);
    }

    #[test]
    fn daily_rows_keep_the_same_exact_amounts_as_period_totals() {
        let row = Daily {
            date: "2024-02-29".into(),
            summary: Totals {
                replies: 3,
                priced_replies: 1,
                estimated_replies: 1,
                cost_usd_nanos: 9_007_199_254_740_993,
                ..Default::default()
            }
            .into(),
        };
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(value["date"], "2024-02-29");
        assert_eq!(value["charged_usd"], "9007199.254740993");
        assert_eq!(value["estimated_usd"], "0.000000000");
        assert_eq!(value["unpriced_replies"], 1);
    }
}
