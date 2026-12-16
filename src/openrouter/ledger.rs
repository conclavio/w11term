//! Completed requests on this Windows account, aggregated by provider family.
//! Date-only summaries, no prompts, models, endpoints, credentials or per-call log.
pub mod budget;
mod calendar;
mod change;
mod means;
use super::{Usage, protected::Store};
use anyhow::{Context, Result, ensure};
pub use calendar::{Period, Report, parse_local_date};
pub use change::{AmountChange, SpendChange};
use chrono::{Local, NaiveDate};
pub use means::TokenMean;
use serde::{Deserialize, Serialize};
use std::{
    fs::TryLockError,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Provider {
    OpenRouter,
    OpenAI,
    Compatible,
    WebUI,
}

impl Provider {
    pub const ALL: [Self; 4] = [
        Self::OpenRouter,
        Self::OpenAI,
        Self::Compatible,
        Self::WebUI,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::OpenAI => "OpenAI",
            Self::Compatible => "OpenAI compatible",
            Self::WebUI => "Open WebUI",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Totals {
    pub replies: u64,
    /// Includes explicitly free replies. Estimates are counted separately.
    pub priced_replies: u64,
    pub cost_usd_nanos: u64,
    pub estimated_replies: u64,
    pub estimated_usd_nanos: u64,
    pub token_replies: u64,
    /// Replies whose input and output were both known and added up to the
    /// total. Older records cannot establish this from aggregate sums.
    #[serde(default)]
    pub split_replies: u64,
    pub total_tokens: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
}

// Divide the aggregate once, rounding ties up. An unrepresentably small
// positive mean must never appear as a confirmed free request.
fn mean_nanos(total: u64, count: u64) -> Option<u64> {
    let whole = total.checked_div(count)?;
    let mean = whole + u64::from(total % count >= count.div_ceil(2));
    (mean > 0 || total == 0).then_some(mean)
}

impl Totals {
    /// Mean reported charge across priced OpenRouter replies, including free ones.
    pub fn average_charge_nanos(self) -> Option<u64> {
        mean_nanos(self.cost_usd_nanos, self.priced_replies)
    }

    /// Mean calculated cost across direct OpenAI replies with estimates.
    pub fn average_estimate_nanos(self) -> Option<u64> {
        mean_nanos(self.estimated_usd_nanos, self.estimated_replies)
    }

    /// A projection of the current path, including replies from an older
    /// saved analysis. Reading or editing the path never updates the ledger.
    pub fn conversation<'a>(replies: impl IntoIterator<Item = &'a super::Reply>) -> Result<Self> {
        replies
            .into_iter()
            .try_fold(Self::default(), |total, reply| {
                let usage = reply.usage.as_ref();
                total.add(Self::from_usage(usage.and_then(|u| u.provider), usage))
            })
    }

    pub fn unpriced_replies(self) -> u64 {
        self.replies
            .saturating_sub(self.priced_replies)
            .saturating_sub(self.estimated_replies)
    }

    pub fn unmetered_replies(self) -> u64 {
        self.replies.saturating_sub(self.token_replies)
    }

    pub fn has_token_breakdown(self) -> bool {
        self.replies > 0 && self.split_replies == self.replies
    }

    fn one(provider: Provider, usage: Option<&Usage>) -> Self {
        Self::from_usage(Some(provider), usage)
    }

    fn from_usage(provider: Option<Provider>, usage: Option<&Usage>) -> Self {
        let mut row = Self {
            replies: 1,
            ..Self::default()
        };
        let Some(usage) = usage else {
            return row;
        };
        row.prompt_tokens = usage.prompt_tokens.unwrap_or_default();
        row.completion_tokens = usage.completion_tokens.unwrap_or_default();
        row.cached_tokens = usage.cached_tokens.unwrap_or_default();
        if let Some(tokens) = usage.tokens() {
            row.token_replies = 1;
            row.total_tokens = tokens;
            // Two inconsistent replies can have matching aggregate counts.
            if let (Some(input), Some(output)) = (usage.prompt_tokens, usage.completion_tokens)
                && input.checked_add(output) == Some(tokens)
            {
                row.split_replies = 1;
            }
        }
        if let Some(provider) = provider
            && usage.provider == Some(provider)
            && let Some(cost) = usage.cost_usd_nanos
        {
            match provider {
                Provider::OpenRouter => {
                    row.priced_replies = 1;
                    row.cost_usd_nanos = cost;
                }
                Provider::OpenAI => {
                    row.estimated_replies = 1;
                    row.estimated_usd_nanos = cost;
                }
                Provider::Compatible | Provider::WebUI => {}
            }
        }
        row
    }

    fn add(self, other: Self) -> Result<Self> {
        let sum = |a: u64, b| a.checked_add(b).context("Analysis usage counter overflow");
        Ok(Self {
            replies: sum(self.replies, other.replies)?,
            priced_replies: sum(self.priced_replies, other.priced_replies)?,
            cost_usd_nanos: sum(self.cost_usd_nanos, other.cost_usd_nanos)?,
            estimated_replies: sum(self.estimated_replies, other.estimated_replies)?,
            estimated_usd_nanos: sum(self.estimated_usd_nanos, other.estimated_usd_nanos)?,
            token_replies: sum(self.token_replies, other.token_replies)?,
            split_replies: sum(self.split_replies, other.split_replies)?,
            total_tokens: sum(self.total_tokens, other.total_tokens)?,
            prompt_tokens: sum(self.prompt_tokens, other.prompt_tokens)?,
            completion_tokens: sum(self.completion_tokens, other.completion_tokens)?,
            cached_tokens: sum(self.cached_tokens, other.cached_tokens)?,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    provider: Provider,
    // Distinguish a cleared and rebuilt ledger even when its counters match.
    revision: u64,
    totals: Totals,
    // A missing calendar means the entire row predates dated summaries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    calendar: Option<calendar::Calendar>,
}

const STORE: Store<Row> = Store {
    label: "analysis usage",
    magic: b"W11TERM-ANALYSIS-USAGE-1\n",
    max_bytes: 256 * 1024,
    validate,
};

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("analysis-usage.dpapi"))
}

fn sum(rows: &[Row]) -> Result<Totals> {
    rows.iter()
        .try_fold(Totals::default(), |total, row| total.add(row.totals))
}

fn validate_totals(t: Totals, provider: Provider) -> Result<()> {
    ensure!(
        t.replies > 0
            && t.token_replies <= t.replies
            && t.split_replies <= t.token_replies
            && (!t.has_token_breakdown()
                || t.prompt_tokens.checked_add(t.completion_tokens) == Some(t.total_tokens))
            && (t.token_replies > 0 || t.total_tokens == 0)
            && t.priced_replies <= t.replies
            && t.estimated_replies <= t.replies - t.priced_replies
            && (t.priced_replies == 0 || provider == Provider::OpenRouter)
            && (t.estimated_replies == 0 || provider == Provider::OpenAI)
            && (t.priced_replies > 0 || t.cost_usd_nanos == 0)
            && (t.estimated_replies > 0 || t.estimated_usd_nanos == 0),
        "Invalid analysis usage totals"
    );
    Ok(())
}

fn validate(rows: &[Row]) -> Result<()> {
    for (i, row) in rows.iter().enumerate() {
        ensure!(
            !rows[..i].iter().any(|other| other.provider == row.provider),
            "Duplicate analysis usage provider"
        );
        validate_totals(row.totals, row.provider)?;
        if let Some(calendar) = &row.calendar {
            calendar.validate(row)?;
        }
    }
    sum(rows)?;
    Ok(())
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Ledger(Vec<Row>);

impl Ledger {
    /// A local report copy. Date windows and missing counts are computed
    /// after selecting the provider, including any undated legacy replies.
    pub fn for_provider(&self, provider: Provider) -> Self {
        Self(
            self.0
                .iter()
                .filter(|row| row.provider == provider)
                .cloned()
                .collect(),
        )
    }

    pub fn totals(&self) -> Totals {
        sum(&self.0).expect("aggregate checked when loading or updating the ledger")
    }

    pub fn provider(&self, provider: Provider) -> Totals {
        self.0
            .iter()
            .find(|row| row.provider == provider)
            .map(|row| row.totals)
            .unwrap_or_default()
    }

    /// Only after the user confirms this exact snapshot.
    pub fn clear(&self) -> Result<Self> {
        self.clear_at(&path()?)
    }

    fn clear_at(&self, path: &Path) -> Result<Self> {
        STORE
            .update(path, |rows| {
                ensure!(
                    *rows == self.0,
                    "Usage changed. Refresh the totals and confirm again."
                );
                rows.clear();
                Ok(())
            })
            .map(Self)
    }
}

pub fn load() -> Result<Ledger> {
    STORE.load(&path()?).map(Ledger)
}

/// Call on the request worker once after validating the complete network reply.
/// Loading or branching a conversation must never record its old replies.
pub fn record(provider: Provider, usage: Option<&Usage>) -> Result<Ledger> {
    record_at(&path()?, provider, usage)
}

/// Seed a dated reading in an isolated native UI fixture without changing
/// the system clock or duplicating the protected ledger format in the test.
#[cfg(feature = "ui-smoke")]
#[doc(hidden)]
pub fn record_fixture_day(
    data: &Path,
    date: NaiveDate,
    provider: Provider,
    usage: Option<&Usage>,
) -> Result<()> {
    record_on(&data.join("analysis-usage.dpapi"), provider, usage, date)?;
    Ok(())
}

fn record_at(path: &Path, provider: Provider, usage: Option<&Usage>) -> Result<Ledger> {
    record_on(path, provider, usage, Local::now().date_naive())
}

fn record_on(
    path: &Path,
    provider: Provider,
    usage: Option<&Usage>,
    date: NaiveDate,
) -> Result<Ledger> {
    let one = Totals::one(provider, usage);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let result = STORE.update(path, |rows| {
            if !rows.iter().any(|row| row.provider == provider) {
                rows.push(Row {
                    provider,
                    revision: 0,
                    totals: Totals::default(),
                    calendar: None,
                });
            }
            for row in rows {
                if row.provider == provider {
                    row.record_day(date, one)?;
                    row.totals = row.totals.add(one)?;
                    row.revision = rand::random();
                }
                if let Some(calendar) = &mut row.calendar {
                    calendar.prune(date);
                }
            }
            Ok(())
        });
        // Other windows can finish at the same time. Retry only a failed
        // lock acquisition, before the edit has run, never a failed write.
        match result {
            Err(error)
                if matches!(
                    error.downcast_ref::<TryLockError>(),
                    Some(TryLockError::WouldBlock)
                ) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20))
            }
            other => return other.map(Ledger),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn mean_prices_exclude_unknowns_include_zero_and_round_without_overflow() {
        assert_eq!(mean_nanos(0, 0), None);
        assert_eq!(mean_nanos(0, 9), Some(0));
        assert_eq!(mean_nanos(1, 3), None);
        assert_eq!(mean_nanos(4, 3), Some(1));
        assert_eq!(mean_nanos(5, 3), Some(2));
        assert_eq!(mean_nanos(u64::MAX, 1), Some(u64::MAX));
        assert_eq!(mean_nanos(u64::MAX, 2), Some(1 << 63));
        assert_eq!(mean_nanos(u64::MAX, u64::MAX), Some(1));
        let row = |provider, cost| Totals::one(provider, Some(&usage(provider, cost)));
        let totals = row(Provider::OpenRouter, 5)
            .add(row(Provider::OpenRouter, 0))
            .unwrap()
            .add(row(Provider::OpenAI, 7))
            .unwrap()
            .add(Totals::one(Provider::OpenAI, None))
            .unwrap();
        assert_eq!(totals.average_charge_nanos(), Some(3));
        assert_eq!(totals.average_estimate_nanos(), Some(7));
    }

    fn usage(provider: Provider, cost: u64) -> Usage {
        Usage {
            provider: Some(provider),
            cost_usd_nanos: Some(cost),
            prompt_tokens: Some(8),
            completion_tokens: Some(3),
            cached_tokens: Some(5),
            ..Usage::default()
        }
    }

    #[test]
    fn prices_distinguish_free_estimated_and_unreported() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("usage.dpapi");
        let router = Provider::OpenRouter;
        record_at(&path, router, Some(&usage(router, 0)))?;
        record_at(&path, router, Some(&usage(router, 123)))?;
        record_at(&path, router, None)?;
        record_at(&path, Provider::OpenAI, Some(&usage(Provider::OpenAI, 456)))?;
        record_at(
            &path,
            Provider::Compatible,
            Some(&usage(Provider::Compatible, 500)),
        )?;
        let ledger = record_at(&path, Provider::WebUI, Some(&usage(router, 999)))?;
        let total = ledger.totals();
        assert_eq!(total.replies, 6);
        assert_eq!((total.priced_replies, total.cost_usd_nanos), (2, 123));
        assert_eq!(
            (total.estimated_replies, total.estimated_usd_nanos),
            (1, 456)
        );
        assert_eq!(total.unpriced_replies(), 3);
        assert_eq!(total.unmetered_replies(), 1);
        assert_eq!((total.total_tokens, total.cached_tokens), (55, 25));
        assert_eq!(ledger.provider(router).replies, 3);
        assert_eq!(ledger.provider(router).unpriced_replies(), 1);
        assert_eq!(ledger.provider(Provider::OpenAI).cost_usd_nanos, 0);
        assert_eq!(ledger.provider(Provider::Compatible).unpriced_replies(), 1);
        assert_eq!(ledger.provider(Provider::WebUI).unpriced_replies(), 1);
        Ok(())
    }

    #[test]
    fn reads_and_stale_confirmations_never_change_totals() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("usage.dpapi");
        let provider = Provider::OpenRouter;
        let initial = record_at(&path, provider, None)?;
        let bytes = fs::read(&path)?;
        assert!(bytes.starts_with(STORE.magic));
        assert!(!bytes.windows(10).any(|s| s == b"OpenRouter"));
        assert_eq!(Ledger(STORE.load(&path)?), initial);
        assert_eq!(fs::read(&path)?, bytes);
        let updated = record_at(&path, provider, None)?;
        assert!(initial.clear_at(&path).is_err());
        assert_eq!(updated.clear_at(&path)?, Ledger::default());
        assert!(STORE.load(&path)?.is_empty());
        let same_totals = record_at(&path, provider, None)?;
        assert_eq!(initial.totals(), same_totals.totals());
        assert!(initial.clear_at(&path).is_err());
        assert_eq!(Ledger(STORE.load(&path)?), same_totals);
        Ok(())
    }

    #[test]
    fn simultaneous_completions_accumulate_under_the_writer_lock() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("usage.dpapi");
        std::thread::scope(|scope| {
            let finish = || record_at(&path, Provider::OpenAI, None);
            let other = scope.spawn(finish);
            finish()?;
            other.join().unwrap()
        })?;
        assert_eq!(Ledger(STORE.load(&path)?).totals().replies, 2);
        Ok(())
    }

    #[test]
    fn invalid_or_overflowing_updates_leave_the_original_file_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("usage.dpapi");
        let mut data = Usage {
            total_tokens: Some(u64::MAX),
            ..Usage::default()
        };
        record_at(&path, Provider::OpenRouter, Some(&data))?;
        let before = fs::read(&path)?;
        data.total_tokens = Some(1);
        assert!(record_at(&path, Provider::OpenRouter, Some(&data)).is_err());
        assert!(record_at(&path, Provider::WebUI, Some(&data)).is_err());
        assert_eq!(fs::read(&path)?, before);
        fs::write(&path, b"damaged")?;
        assert!(record_at(&path, Provider::OpenAI, None).is_err());
        assert_eq!(fs::read(&path)?, b"damaged");
        Ok(())
    }
}
