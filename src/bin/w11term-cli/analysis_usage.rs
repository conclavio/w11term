//! Read the same protected snapshot as Model settings without invoking a GUI.
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::io::Write;
use w11term::openrouter::ledger::{self, Period, Provider, Totals};

pub(super) const VERB: &str = "analysis-usage";
pub(super) const HELP: &str = "w11term-cli analysis-usage [--period PERIOD]
Read this Windows user's local totals by provider. The default is since reset.
Choose since-reset, today, last-7-days, last-30-days, this-month or last-month.
Periods use local calendar dates. The last 7 and 30 days include today.
Older undated replies count only in since-reset.
Reported charges and OpenAI estimates are separate. No GUI or network required.";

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
        let dollars = |n: u64| format!("{}.{:09}", n / 1_000_000_000, n % 1_000_000_000);
        Self {
            totals,
            unpriced_replies: totals.unpriced_replies(),
            unmetered_replies: totals.unmetered_replies(),
            charged_usd: (totals.priced_replies > 0).then(|| dollars(totals.cost_usd_nanos)),
            estimated_usd: (totals.estimated_replies > 0)
                .then(|| dollars(totals.estimated_usd_nanos)),
        }
    }
}

#[derive(Serialize)]
struct Breakdown {
    provider: Provider,
    #[serde(flatten)]
    summary: Summary,
}

pub(super) fn run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let period = match args {
        [] => Period::default(),
        [flag, value] if flag == "--period" => Period::ALL
            .into_iter()
            .find(|p| p.slug() == value)
            .context("Choose --period since-reset, today, last-7-days, last-30-days, this-month or last-month")?,
        _ => bail!("Expected analysis-usage [--period PERIOD]"),
    };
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
    super::offline::write_reply(stdout, result)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
