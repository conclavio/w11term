use crate::syscall_trace::milliseconds_to_ns;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::fmt;

const NS_PER_MS: u64 = 1_000_000;

/// An inclusive interval relative to each run's start or an aligned call pair.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TimeWindow {
    #[serde(skip_serializing_if = "Option::is_none")]
    from_ns: Option<i128>,
    #[serde(skip_serializing_if = "Option::is_none")]
    through_ns: Option<i128>,
}

impl TimeWindow {
    pub fn parse(from_ms: Option<&str>, through_ms: Option<&str>) -> Result<Option<Self>> {
        let from_ns = from_ms.map(signed_milliseconds).transpose()?;
        let through_ns = through_ms.map(signed_milliseconds).transpose()?;
        ensure!(
            from_ns
                .zip(through_ns)
                .is_none_or(|(from, through)| from <= through),
            "The time window start must be at or before its end"
        );
        Ok((from_ns.is_some() || through_ns.is_some()).then_some(Self {
            from_ns,
            through_ns,
        }))
    }

    pub(super) fn contains(self, ns: i128) -> bool {
        self.from_ns.is_none_or(|from| ns >= from)
            && self.through_ns.is_none_or(|through| ns <= through)
    }

    pub(super) fn can_include_run_elapsed(self) -> bool {
        self.through_ns.is_none_or(|through| through >= 0)
    }

    /// Return each exact bound as millisecond text, with a blank for an open endpoint.
    pub fn bounds_ms(self) -> [String; 2] {
        [self.from_ns, self.through_ns]
            .map(|bound| bound.map(milliseconds_text).unwrap_or_default())
    }

    pub(super) fn valid_report_window(self) -> bool {
        (self.from_ns.is_some() || self.through_ns.is_some())
            && self
                .from_ns
                .zip(self.through_ns)
                .is_none_or(|(from, through)| from <= through)
            && [self.from_ns, self.through_ns]
                .into_iter()
                .flatten()
                .all(|bound| bound.unsigned_abs() <= u128::from(u64::MAX))
    }
}

fn signed_milliseconds(text: &str) -> Result<i128> {
    let text = text.trim();
    let (magnitude, sign) = match text.as_bytes().first() {
        Some(b'-') => (&text[1..], -1),
        Some(b'+') => (&text[1..], 1),
        _ => (text, 1),
    };
    milliseconds_to_ns(magnitude)
        .map(|ns| i128::from(ns) * sign)
        .context("Time window bounds must be signed milliseconds with up to six decimal places")
}

impl fmt::Display for TimeWindow {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(from) = self.from_ns {
            write!(output, "From {} ms", milliseconds_text(from))?;
        }
        if let Some(through) = self.through_ns {
            let label = if self.from_ns.is_some() {
                " through "
            } else {
                "Through "
            };
            write!(output, "{label}{} ms", milliseconds_text(through))?;
        }
        Ok(())
    }
}

fn milliseconds_text(ns: i128) -> String {
    let magnitude = ns.unsigned_abs();
    let unit = u128::from(NS_PER_MS);
    let sign = if ns < 0 { "-" } else { "" };
    let whole = magnitude / unit;
    let fraction = magnitude % unit;
    if fraction == 0 {
        format!("{sign}{whole}")
    } else {
        let fraction = format!("{fraction:06}");
        format!("{sign}{whole}.{}", fraction.trim_end_matches('0'))
    }
}

/// A matched call must meet both thresholds to count as a timing-only change.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct TimingThresholds {
    minimum_delta_ns: u64,
    minimum_slower_percent: u8,
}

impl Default for TimingThresholds {
    fn default() -> Self {
        Self {
            minimum_delta_ns: NS_PER_MS,
            minimum_slower_percent: 25,
        }
    }
}

impl TimingThresholds {
    pub fn parse(milliseconds: Option<&str>, percent: Option<&str>) -> Result<Self> {
        let mut thresholds = Self::default();
        if let Some(milliseconds) = milliseconds {
            thresholds.minimum_delta_ns = milliseconds_to_ns(milliseconds.trim())
                .context("The absolute timing threshold must be nonnegative milliseconds with up to six decimal places")?;
        }
        if let Some(percent) = percent {
            thresholds.minimum_slower_percent = percent
                .trim()
                .parse::<u8>()
                .ok()
                .filter(|&value| value <= 100)
                .context("The relative timing threshold must be a whole percent from 0 to 100")?;
        }
        Ok(thresholds)
    }

    pub fn minimum_delta_ms(self) -> String {
        milliseconds_text(i128::from(self.minimum_delta_ns))
    }

    pub fn minimum_slower_percent(self) -> u8 {
        self.minimum_slower_percent
    }

    pub(super) fn matches(self, working_ns: u64, failing_ns: u64) -> bool {
        let delta = working_ns.abs_diff(failing_ns);
        delta != 0
            && delta >= self.minimum_delta_ns
            && u128::from(delta)
                >= u128::from(working_ns.max(failing_ns)) * u128::from(self.minimum_slower_percent)
                    / 100
    }

    pub(super) fn custom(self) -> Option<Self> {
        (self != Self::default()).then_some(self)
    }

    pub(super) fn valid_report_thresholds(self) -> bool {
        self.minimum_slower_percent <= 100
    }
}

impl fmt::Display for TimingThresholds {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            output,
            "{} ms and {}% of the slower call",
            self.minimum_delta_ms(),
            self.minimum_slower_percent
        )
    }
}
