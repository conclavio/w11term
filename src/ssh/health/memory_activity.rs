use super::units_per_second;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Metric {
    SwapIn,
    SwapOut,
    #[serde(rename = "major-page-faults")]
    MajorFaults,
}

impl Metric {
    pub const ALL: [Self; 3] = [Self::SwapIn, Self::SwapOut, Self::MajorFaults];

    pub const fn label(self) -> &'static str {
        match self {
            Self::SwapIn => "Swap in",
            Self::SwapOut => "Swap out",
            Self::MajorFaults => "Major page faults",
        }
    }

    pub fn format(self, value: u64) -> String {
        let unit = match self {
            Self::SwapIn | Self::SwapOut => "pages/s",
            Self::MajorFaults => "faults/s",
        };
        format!("{}.{:03} {unit}", value / 1000, value % 1000)
    }

    fn slot(self, rates: &mut Rates) -> &mut Option<u64> {
        match self {
            Self::SwapIn => &mut rates.swap_in_millipages_per_second,
            Self::SwapOut => &mut rates.swap_out_millipages_per_second,
            Self::MajorFaults => &mut rates.major_millifaults_per_second,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
pub struct Rates {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_in_millipages_per_second: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap_out_millipages_per_second: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub major_millifaults_per_second: Option<u64>,
}

impl Rates {
    pub fn get(self, metric: Metric) -> Option<u64> {
        match metric {
            Metric::SwapIn => self.swap_in_millipages_per_second,
            Metric::SwapOut => self.swap_out_millipages_per_second,
            Metric::MajorFaults => self.major_millifaults_per_second,
        }
    }

    pub fn available(self) -> bool {
        Metric::ALL
            .into_iter()
            .any(|metric| self.get(metric).is_some())
    }

    pub fn retain_peaks(&mut self, observed: Self) {
        for metric in Metric::ALL {
            let peak = metric.slot(self);
            *peak = (*peak).max(observed.get(metric));
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Counters {
    swap_in: Option<u64>,
    swap_out: Option<u64>,
    major_faults: Option<u64>,
}

impl Counters {
    pub(super) fn record<'a>(&mut self, mut fields: impl Iterator<Item = &'a str>) -> Result<()> {
        let slot = match fields.next() {
            Some("pswpin") => &mut self.swap_in,
            Some("pswpout") => &mut self.swap_out,
            Some("pgmajfault") => &mut self.major_faults,
            _ => bail!("Unknown memory activity counter in Health reply"),
        };
        let value = fields
            .next()
            .context("Missing memory activity count")?
            .parse()?;
        ensure!(
            slot.is_none() && fields.next().is_none(),
            "Invalid memory activity record in Health reply"
        );
        *slot = Some(value);
        Ok(())
    }

    pub(super) fn rates_since(&self, before: &Self, elapsed: Duration) -> Rates {
        let rate = |now: Option<u64>, before: Option<u64>| {
            let delta = now?.checked_sub(before?)?;
            // Preserve sub-unit rates such as one page written in a five-second sample.
            units_per_second(u128::from(delta) * 1000, elapsed)
        };
        Rates {
            swap_in_millipages_per_second: rate(self.swap_in, before.swap_in),
            swap_out_millipages_per_second: rate(self.swap_out, before.swap_out),
            major_millifaults_per_second: rate(self.major_faults, before.major_faults),
        }
    }
}
