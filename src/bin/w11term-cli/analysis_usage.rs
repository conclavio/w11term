//! Read the same protected snapshot as Model settings without invoking a GUI.
use anyhow::{Result, ensure};
use serde::Serialize;
use std::io::Write;
use w11term::openrouter::ledger::{self, Provider, Totals};

pub(super) const VERB: &str = "analysis-usage";
pub(super) const HELP: &str = "w11term-cli analysis-usage
Read this Windows user's local totals since reset, grouped by provider.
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
    ensure!(args.is_empty(), "analysis-usage takes no arguments");
    let snapshot = ledger::load()?;
    let providers = Provider::ALL.map(|provider| Breakdown {
        provider,
        summary: snapshot.provider(provider).into(),
    });
    super::offline::write_reply(
        stdout,
        serde_json::json!({
            "version": 1,
            "totals": Summary::from(snapshot.totals()),
            "providers": providers,
        }),
    )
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
