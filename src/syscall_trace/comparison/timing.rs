use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::fmt;

const NS_PER_MS: u64 = 1_000_000;

/// A matched call must meet both thresholds to count as a timing-only change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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
            thresholds.minimum_delta_ns = parse_milliseconds(milliseconds.trim())?;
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
}

fn parse_milliseconds(text: &str) -> Result<u64> {
    const MESSAGE: &str = "The absolute timing threshold must be nonnegative milliseconds with up to six decimal places";
    let (whole, fractional) = text.split_once('.').unwrap_or((text, ""));
    ensure!(
        !whole.is_empty()
            && whole.bytes().all(|byte| byte.is_ascii_digit())
            && (!text.contains('.') || !fractional.is_empty())
            && fractional.len() <= 6
            && fractional.bytes().all(|byte| byte.is_ascii_digit()),
        MESSAGE
    );
    let whole = whole.parse::<u64>().context(MESSAGE)?;
    let fraction = fractional.parse::<u64>().unwrap_or(0);
    whole
        .checked_mul(NS_PER_MS)
        .and_then(|ns| ns.checked_add(fraction * 10_u64.pow(6 - fractional.len() as u32)))
        .context(MESSAGE)
}

impl fmt::Display for TimingThresholds {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "{}", self.minimum_delta_ns / NS_PER_MS)?;
        let fraction = self.minimum_delta_ns % NS_PER_MS;
        if fraction != 0 {
            write!(
                output,
                ".{}",
                format!("{fraction:06}").trim_end_matches('0')
            )?;
        }
        write!(
            output,
            " ms and {}% of the slower call",
            self.minimum_slower_percent
        )
    }
}
