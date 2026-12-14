use super::super::{Field, LimitMargin, MemoryValue, ParentCoverage};
use crate::diagnostic_text::{bytes, safe_text};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;

#[derive(Serialize)]
pub struct Row {
    pub(super) metric: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) cgroup_path: Option<CgroupPath>,
    pub(super) before: Option<Observation>,
    pub(super) after: Option<Observation>,
    pub(super) delta: Option<Delta>,
    pub changed: bool,
}

impl Row {
    pub(super) fn new(
        metric: impl Into<String>,
        label: impl Into<String>,
        [before, after]: [Option<Observation>; 2],
        delta: Option<Delta>,
    ) -> Self {
        Self {
            metric: metric.into(),
            label: label.into(),
            cgroup_path: None,
            changed: before != after,
            before,
            after,
            delta,
        }
    }

    pub fn display_values(&self) -> [String; 2] {
        [&self.before, &self.after].map(|value| {
            value
                .as_ref()
                .map_or_else(|| "Unavailable".into(), Observation::display)
        })
    }

    pub fn display_delta(&self) -> Option<String> {
        self.delta.as_ref().map(Delta::display)
    }

    pub(super) fn in_parent(mut self, path: &CgroupPath) -> Self {
        self.label = format!("{} · {}", path.text, self.label);
        self.cgroup_path = Some(path.clone());
        self
    }
}

#[derive(Clone, PartialEq, Serialize)]
pub(in crate::ssh::health::process_memory) struct CgroupPath {
    pub(in crate::ssh::health::process_memory) text: String,
    pub(in crate::ssh::health::process_memory) base64: String,
}

impl CgroupPath {
    pub(in crate::ssh::health::process_memory) fn new(path: &[u8]) -> Self {
        Self {
            text: safe_text(&String::from_utf8_lossy(path)),
            base64: STANDARD.encode(path),
        }
    }
}

#[derive(PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(super) enum Observation {
    Bytes {
        value: u64,
    },
    Unlimited,
    Percent {
        value: f64,
    },
    Count {
        value: u64,
    },
    Path {
        path: CgroupPath,
    },
    Coverage {
        scan: ParentCoverage,
    },
    LimitMargin {
        path: CgroupPath,
        position: LimitPosition,
        distance_bytes: u64,
    },
}

#[derive(PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum LimitPosition {
    Below,
    At,
    Above,
}

impl Observation {
    pub(super) fn margin(margin: LimitMargin<'_>) -> Self {
        let position = match margin.usage.cmp(&margin.limit) {
            std::cmp::Ordering::Less => LimitPosition::Below,
            std::cmp::Ordering::Equal => LimitPosition::At,
            std::cmp::Ordering::Greater => LimitPosition::Above,
        };
        Self::LimitMargin {
            path: CgroupPath::new(margin.path),
            position,
            distance_bytes: margin.usage.abs_diff(margin.limit),
        }
    }

    fn display(&self) -> String {
        match self {
            Self::Bytes { value } => bytes(*value),
            Self::Unlimited => "Unlimited".into(),
            Self::Percent { value } => format!("{value:.2}%"),
            Self::Count { value } => value.to_string(),
            Self::Path { path } => path.text.clone(),
            Self::Coverage { scan } => match scan {
                ParentCoverage::MountRoot => "Reached visible mount root".into(),
                ParentCoverage::Partial => "Parent scan incomplete".into(),
            },
            Self::LimitMargin {
                path,
                position,
                distance_bytes,
            } => {
                let distance = bytes(*distance_bytes);
                let margin = match position {
                    LimitPosition::Below => format!("{distance} below"),
                    LimitPosition::At => "At limit".into(),
                    LimitPosition::Above => format!("{distance} above"),
                };
                format!("{margin} · {}", path.text)
            }
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "unit", rename_all = "kebab-case")]
pub(in crate::ssh::health::process_memory) enum Delta {
    Bytes { negative: bool, magnitude: u64 },
    PercentagePoints { value: f64 },
}

impl Delta {
    pub(in crate::ssh::health::process_memory) fn bytes(
        values: [Option<u64>; 2],
        comparable: bool,
    ) -> Option<Self> {
        match values {
            [Some(before), Some(after)] if comparable => Some(Self::Bytes {
                negative: after < before,
                magnitude: after.abs_diff(before),
            }),
            _ => None,
        }
    }

    pub(super) fn percentage_points(values: [Option<f64>; 2], comparable: bool) -> Option<Self> {
        match values {
            [Some(before), Some(after)] if comparable => Some(Self::PercentagePoints {
                value: if before == after { 0.0 } else { after - before },
            }),
            _ => None,
        }
    }

    pub(in crate::ssh::health::process_memory) fn display(&self) -> String {
        match *self {
            Self::Bytes {
                negative,
                magnitude,
            } => {
                let sign = if negative {
                    "−"
                } else if magnitude != 0 {
                    "+"
                } else {
                    ""
                };
                format!("{sign}{}", bytes(magnitude))
            }
            Self::PercentagePoints { value: 0.0 } => "0.00 pp".into(),
            Self::PercentagePoints { value } => format!("{value:+.2} pp"),
        }
    }
}

pub(super) fn bytes_row((metric, label): Field, values: [Option<u64>; 2], comparable: bool) -> Row {
    Row::new(
        metric,
        label,
        values.map(|value| value.map(|value| Observation::Bytes { value })),
        Delta::bytes(values, comparable),
    )
}

pub(super) fn size_row(
    (metric, label): Field,
    values: [Option<MemoryValue>; 2],
    comparable: bool,
) -> Row {
    let measured = values.map(|value| match value {
        Some(MemoryValue::Bytes(bytes)) => Some(bytes),
        _ => None,
    });
    Row::new(
        metric,
        label,
        values.map(|value| {
            value.map(|value| match value {
                MemoryValue::Bytes(value) => Observation::Bytes { value },
                MemoryValue::Unlimited => Observation::Unlimited,
            })
        }),
        Delta::bytes(measured, comparable),
    )
}

pub(super) fn total_row((metric, label): Field, values: [Option<u64>; 2]) -> Row {
    // Matching paths do not establish that the kernel counters survived both samples.
    Row::new(
        metric,
        label,
        values.map(|value| value.map(|value| Observation::Count { value })),
        None,
    )
}
