use super::{Checks, HostRound, Limits, local_time};
use crate::diagnostic_text::bytes;
use serde::{Serialize, Serializer};
use std::sync::Arc;

#[derive(Default, Serialize)]
pub(super) struct Peaks {
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_increase_percentage_points: Option<Measurement<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_used_increase_bytes: Option<Measurement<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_one_minute_increase: Option<Measurement<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_available_drop_bytes: Option<Measurement<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    root_free_drop_inodes: Option<Measurement<u64>>,
}

#[derive(Default, Serialize)]
struct Measurement<T> {
    measured_rounds: usize,
    peak: Option<Reading<T>>,
}

#[derive(Serialize)]
struct Reading<T> {
    value: T,
    round: usize,
    #[serde(serialize_with = "serialize_timestamp")]
    completed_at: Arc<str>,
    #[serde(skip)]
    host_index: usize,
}

pub struct PeakLine {
    pub metric: &'static str,
    pub text: String,
    pub location: Option<HostRound>,
}

impl Peaks {
    pub(super) fn record(&mut self, checks: &Checks, location: HostRound, completed_at: &Arc<str>) {
        record(
            &mut self.cpu_increase_percentage_points,
            checks.observed_cpu(),
            location,
            completed_at,
        );
        record(
            &mut self.memory_used_increase_bytes,
            checks.observed_ram(),
            location,
            completed_at,
        );
        record(
            &mut self.load_one_minute_increase,
            checks.observed_load(),
            location,
            completed_at,
        );
        record(
            &mut self.root_available_drop_bytes,
            checks.observed_root_drop(),
            location,
            completed_at,
        );
        record(
            &mut self.root_free_drop_inodes,
            checks.observed_inode_drop(),
            location,
            completed_at,
        );
    }

    pub(super) fn note_limits(&mut self, limits: Limits) {
        if limits.cpu_increase_hundredths_pp.is_some() {
            self.cpu_increase_percentage_points.get_or_insert_default();
        }
        if limits.memory_used_increase_bytes.is_some() {
            self.memory_used_increase_bytes.get_or_insert_default();
        }
        if limits.load_increase_thousandths.is_some() {
            self.load_one_minute_increase.get_or_insert_default();
        }
        if limits.root_available_drop_bytes.is_some() {
            self.root_available_drop_bytes.get_or_insert_default();
        }
        if limits.root_free_drop_inodes.is_some() {
            self.root_free_drop_inodes.get_or_insert_default();
        }
    }

    pub(super) fn lines(
        &self,
        completed_rounds: usize,
        include_time: bool,
    ) -> impl Iterator<Item = PeakLine> + '_ {
        [
            self.cpu_increase_percentage_points.as_ref().map(|metric| {
                metric.line("CPU", completed_rounds, include_time, |value| {
                    format!("{value:.2} pp")
                })
            }),
            self.memory_used_increase_bytes
                .as_ref()
                .map(|metric| metric.line("RAM", completed_rounds, include_time, bytes)),
            self.load_one_minute_increase.as_ref().map(|metric| {
                metric.line("1 min load", completed_rounds, include_time, |value| {
                    format!("{value:.3}")
                })
            }),
            self.root_available_drop_bytes.as_ref().map(|metric| {
                metric.line("Root (/) space drop", completed_rounds, include_time, bytes)
            }),
            self.root_free_drop_inodes.as_ref().map(|metric| {
                metric.line(
                    "Root (/) inode drop",
                    completed_rounds,
                    include_time,
                    |value| value.to_string(),
                )
            }),
        ]
        .into_iter()
        .flatten()
    }
}

fn record<T: Copy + PartialOrd + Default>(
    measurement: &mut Option<Measurement<T>>,
    value: Option<T>,
    location: HostRound,
    completed_at: &Arc<str>,
) {
    if let Some(value) = value {
        let measurement = measurement.get_or_insert_default();
        measurement.measured_rounds += 1;
        if measurement
            .peak
            .as_ref()
            .is_none_or(|previous| value > previous.value)
        {
            measurement.peak = Some(Reading {
                value,
                round: location.round_index + 1,
                completed_at: Arc::clone(completed_at),
                host_index: location.host_index,
            });
        }
    }
}

impl<T: Copy> Measurement<T> {
    fn line(
        &self,
        metric: &'static str,
        completed_rounds: usize,
        include_time: bool,
        display: impl Fn(T) -> String,
    ) -> PeakLine {
        let coverage = format!(
            "{} of {completed_rounds} rounds measured",
            self.measured_rounds
        );
        let (text, location) = match &self.peak {
            Some(peak) => {
                let time = if include_time {
                    format!(" · {}", local_time(&peak.completed_at))
                } else {
                    String::new()
                };
                (
                    format!(
                        "{metric} {} · round {}{time} · {coverage}",
                        display(peak.value),
                        peak.round,
                    ),
                    Some(HostRound {
                        round_index: peak.round - 1,
                        host_index: peak.host_index,
                    }),
                )
            }
            None => (format!("{metric} · No measurement · {coverage}"), None),
        };
        PeakLine {
            metric,
            text,
            location,
        }
    }
}

fn serialize_timestamp<S: Serializer>(timestamp: &str, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(timestamp)
}
