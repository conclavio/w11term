//! Optional monthly reminder. The preference has its own revision and survives
//! a ledger reset. No per-request data is needed to compare a target.
use super::{Store, Totals};
use anyhow::{Result, ensure};
use chrono::{Datelike, Month, NaiveDate};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    str::FromStr,
};

const CENT: u64 = 10_000_000;
const MAX_CENTS: u32 = 99_999_999;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Target(u32);

impl FromStr for Target {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        const INVALID: &str =
            "Enter a USD amount from 0.01 to 999999.99, with up to two decimal places.";
        let text = text.trim();
        let (whole, fraction) = match text.split_once('.') {
            None => (text, ""),
            Some((w, f)) if matches!(f.len(), 1 | 2) => (w, f),
            _ => return Err(INVALID),
        };
        if whole.len() > 6
            || whole.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return Err(INVALID);
        }
        let mut cents = whole.parse::<u32>().map_err(|_| INVALID)? * 100;
        if !fraction.is_empty() {
            let digits = fraction.parse::<u32>().map_err(|_| INVALID)?;
            cents += if fraction.len() == 1 {
                digits * 10
            } else {
                digits
            };
        }
        if !(1..=MAX_CENTS).contains(&cents) {
            return Err(INVALID);
        }
        Ok(Self(cents))
    }
}

impl Target {
    pub fn dollars(self) -> String {
        format!("{}.{:02}", self.0 / 100, self.0 % 100)
    }

    pub fn nanos(self) -> u64 {
        u64::from(self.0) * CENT
    }

    /// Use the ThisMonth report so all providers share a single date boundary.
    /// The two cost counters fit u64 independently, their sum may not.
    pub fn compare(self, totals: Totals) -> Progress {
        let counted = u128::from(totals.cost_usd_nanos) + u128::from(totals.estimated_usd_nanos);
        let target = u128::from(self.nanos());
        Progress {
            counted,
            remaining: target.saturating_sub(counted) as u64,
            over: counted.saturating_sub(target),
            reached: counted >= target,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    pub counted: u128,
    pub remaining: u64,
    pub over: u128,
    pub reached: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DailyPace {
    pub days_remaining: u32,
    /// Whole nanodollars per local day. None means a positive fraction of one.
    pub per_day: Option<u64>,
}

impl Progress {
    /// Use the same inclusive date as the monthly report, even across midnight.
    pub fn daily_pace(self, through: NaiveDate) -> DailyPace {
        let month = Month::try_from(through.month() as u8).expect("valid calendar month");
        let last = month.num_days(through.year()).expect("valid calendar year");
        let days_remaining = u32::from(last) - through.day0();
        let amount = self.remaining / u64::from(days_remaining);
        DailyPace {
            days_remaining,
            per_day: (amount != 0 || self.remaining == 0).then_some(amount),
        }
    }
}

/// Retain a revision even when disabled to catch stale changes across windows.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    revision: u64,
    target: Option<Target>,
}

const STORE: Store<Setting> = Store {
    label: "analysis budget",
    magic: b"W11TERM-ANALYSIS-BUDGET-1\n",
    max_bytes: 1024,
    validate: |settings| {
        ensure!(
            settings.len() <= 1
                && settings
                    .iter()
                    .all(|s| { s.target.is_none_or(|t| (1..=MAX_CENTS).contains(&t.0)) }),
            "Invalid analysis budget"
        );
        Ok(())
    },
};

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("analysis-budget.dpapi"))
}

impl Setting {
    pub fn load() -> Result<Self> {
        Self::load_at(&path()?)
    }

    fn load_at(path: &Path) -> Result<Self> {
        Ok(STORE.load(path)?.first().copied().unwrap_or_default())
    }

    pub fn target(self) -> Option<Target> {
        self.target
    }

    pub fn save(self, target: Option<Target>) -> Result<Self> {
        self.save_at(&path()?, target)
    }

    fn save_at(self, path: &Path, target: Option<Target>) -> Result<Self> {
        let updated = Self {
            revision: rand::random(),
            target,
        };
        STORE.update(path, |rows| {
            ensure!(
                rows.first().copied().unwrap_or_default() == self,
                "Monthly reminder changed in another window. Choose Cancel edit, then Refresh usage and try again."
            );
            rows.clear();
            rows.push(updated);
            Ok(())
        })?;
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::ledger::{self, Provider};
    use std::fs;

    #[test]
    fn exact_usd_amounts_are_bounded_and_never_rounded() {
        for (input, rendered) in [
            (" 0.01 ", "0.01"),
            ("12", "12.00"),
            ("1.2", "1.20"),
            ("999999.99", "999999.99"),
        ] {
            assert_eq!(input.parse::<Target>().unwrap().dollars(), rendered);
        }
        for bad in [
            "",
            "0",
            "0.00",
            ".50",
            "2.",
            "1234567",
            "1e2",
            "+2",
            "-1",
            "NaN",
            "3.001",
            "10.２",
            "3,5",
            "1.2.3",
            "1 2",
            "1000000.00",
        ] {
            assert!(bad.parse::<Target>().is_err(), "{bad}");
        }
    }

    #[test]
    fn exact_boundary_includes_estimates_and_handles_full_width_charges() {
        let target = Target(1);
        let mut totals = Totals {
            cost_usd_nanos: CENT - 2,
            estimated_usd_nanos: 1,
            ..Default::default()
        };
        assert_eq!(target.compare(totals).remaining, 1);
        assert!(!target.compare(totals).reached);
        totals.estimated_usd_nanos += 1;
        let equal = target.compare(totals);
        assert!(equal.reached);
        assert_eq!((equal.remaining, equal.over), (0, 0));
        totals.estimated_usd_nanos = u64::MAX;
        totals.cost_usd_nanos = u64::MAX;
        let maximum = target.compare(totals);
        assert_eq!(maximum.counted, 2 * u128::from(u64::MAX));
        assert_eq!(maximum.over, maximum.counted - u128::from(CENT));
    }

    #[test]
    fn daily_pace_uses_the_inclusive_local_month_and_rounds_down() {
        let target = Target(100);
        let progress = target.compare(Totals {
            replies: 4,
            priced_replies: 2,
            estimated_replies: 1,
            cost_usd_nanos: 500_000_000,
            estimated_usd_nanos: 250_000_000,
            ..Default::default()
        });
        for (day, count) in [
            ("2024-02-01", 29),
            ("2024-02-28", 2),
            ("2024-02-29", 1),
            ("2025-02-28", 1),
            ("2026-04-01", 30),
            ("2026-12-01", 31),
            ("2026-12-31", 1),
        ] {
            let pace = progress.daily_pace(day.parse().unwrap());
            assert_eq!(pace.days_remaining, count);
            assert_eq!(pace.per_day, Some(250_000_000 / u64::from(count)));
        }
        let pace = |cost_usd_nanos| {
            target
                .compare(Totals {
                    cost_usd_nanos,
                    ..Default::default()
                })
                .daily_pace("2026-12-30".parse().unwrap())
                .per_day
        };
        assert_eq!(pace(target.nanos() - 1), None);
        assert_eq!(pace(target.nanos()), Some(0));
        assert_eq!(pace(target.nanos() + 1), Some(0));
    }

    #[test]
    fn setting_survives_usage_reset_and_rejects_stale_edits_and_corruption() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("budget.dpapi");
        let usage = dir.path().join("usage.dpapi");
        let off = Setting::load_at(&path)?;
        assert!(!path.exists());
        let enabled = off.save_at(&path, Some(Target(12345)))?;
        assert!(fs::read(&path)?.starts_with(STORE.magic));
        assert!(off.save_at(&path, Some(Target(1))).is_err());
        let ledger = ledger::record_at(&usage, Provider::WebUI, None)?;
        assert_eq!(ledger.totals().unpriced_replies(), 1);
        ledger.clear_at(&usage)?;
        assert_eq!(Setting::load_at(&path)?, enabled);
        let disabled = enabled.save_at(&path, None)?;
        assert_eq!(Setting::load_at(&path)?.target(), None);
        assert!(off.save_at(&path, Some(Target(42))).is_err());
        assert!(
            disabled
                .save_at(&path, Some(Target(MAX_CENTS + 1)))
                .is_err()
        );
        assert_eq!(Setting::load_at(&path)?, disabled);
        fs::write(&path, b"broken")?;
        assert!(Setting::load_at(&path).is_err());
        assert!(disabled.save_at(&path, Some(Target(1))).is_err());
        assert_eq!(fs::read(&path)?, b"broken");
        Ok(())
    }
}
