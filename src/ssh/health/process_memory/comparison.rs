use super::{CgroupMemory, MemoryValue, ParentCoverage, report::Report};
use crate::diagnostic_text::{bytes, safe_text, signed_delta};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::Path};

pub struct Comparison {
    pub sides: [Report; 2],
    pub sections: Vec<Section>,
}

pub struct Section {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

pub struct Row {
    pub label: String,
    pub values: [String; 2],
    pub delta: Option<String>,
    pub changed: bool,
}

impl Comparison {
    pub fn open([before, after]: [&Path; 2]) -> Result<Self> {
        Ok(Self::new([
            Report::open(before).context("Opening Before process memory report")?,
            Report::open(after).context("Opening After process memory report")?,
        ]))
    }

    fn new(sides: [Report; 2]) -> Self {
        let sections = sections(&sides);
        Self { sides, sections }
    }

    pub fn swap(&mut self) {
        self.sides.swap(0, 1);
        self.sections = sections(&self.sides);
    }

    pub fn different_process(&self) -> bool {
        let [before, after] = &self.sides;
        before.endpoint() != after.endpoint() || before.identity() != after.identity()
    }
}

fn sections(sides: &[Report; 2]) -> Vec<Section> {
    let memory = sides.each_ref().map(|report| report.memory.as_ref());
    let same_endpoint = sides[0].endpoint() == sides[1].endpoint();
    let mut sections = vec![
        Section {
            title: "Resident memory",
            rows: pair(memory.map(|reading| reading.resident()))
                .map(|(label, values)| bytes_row(label, values, true))
                .collect(),
        },
        Section {
            title: "Proportional and private memory",
            rows: pair(memory.map(|reading| reading.rollup()))
                .map(|(label, values)| bytes_row(label, values, true))
                .collect(),
        },
    ];
    let groups = memory.map(|reading| reading.cgroup.as_deref());
    if groups.iter().any(Option::is_some) {
        sections.extend(cgroup_sections(groups, same_endpoint));
    }
    sections.retain(|section| !section.rows.is_empty());
    sections
}

fn cgroup_sections(groups: [Option<&CgroupMemory>; 2], same_endpoint: bool) -> [Section; 6] {
    let paths = groups.map(|group| group.map(|group| group.path.as_slice()));
    let same_group =
        same_endpoint && matches!(paths, [Some(before), Some(after)] if before == after);
    let sizes = pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::sizes)))
        .map(|(label, values)| size_row(label, values, same_group));
    let mut breakdown: Vec<_> =
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::memory_breakdown)))
            .map(|(label, values)| bytes_row(label, values, same_group))
            .collect();
    breakdown.extend(
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::reclaim_counters)))
            .map(|(label, values)| total_row(label, values)),
    );
    let margins = pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::limit_margins)))
        .map(|(label, values)| {
            row(
                label,
                values.map(|value| {
                    value.map(|margin| {
                        (
                            margin.path,
                            margin.usage.cmp(&margin.limit),
                            margin.usage.abs_diff(margin.limit),
                        )
                    })
                }),
                |(path, ordering, distance)| {
                    let size = bytes(distance);
                    let margin = match ordering {
                        std::cmp::Ordering::Less => format!("{size} below"),
                        std::cmp::Ordering::Equal => "At limit".into(),
                        std::cmp::Ordering::Greater => format!("{size} above"),
                    };
                    format!("{margin} · {}", display_path(path))
                },
                None,
            )
        })
        .collect();
    [
        Section {
            title: "Cgroup v2 memory",
            rows: std::iter::once(row("Group path", paths, display_path, None))
                .chain(sizes)
                .collect(),
        },
        Section {
            title: "Group memory breakdown and reclaim",
            rows: breakdown,
        },
        Section {
            title: "Cgroup memory pressure",
            rows: pressure_rows(groups, same_group),
        },
        Section {
            title: "Tightest measured limit margins",
            rows: margins,
        },
        Section {
            title: "Parent cgroup limits",
            rows: parent_rows(groups, same_endpoint),
        },
        Section {
            title: "Local memory event totals",
            rows: pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::events)))
                .map(|(label, values)| total_row(label, values))
                .collect(),
        },
    ]
}

fn pressure_rows(groups: [Option<&CgroupMemory>; 2], comparable: bool) -> Vec<Row> {
    let pressures = groups.map(|group| group.map(|group| &group.pressure));
    let series = [
        (
            "Some memory stalls",
            pressures.map(|pressure| pressure?.some),
        ),
        (
            "Full memory stalls",
            pressures.map(|pressure| pressure?.full),
        ),
    ];
    let mut rows = Vec::new();
    for (label, averages) in series {
        if averages.iter().all(Option::is_none) {
            continue;
        }
        for (index, window) in ["10 s", "1 min", "5 min"].into_iter().enumerate() {
            let values = averages.map(|value| value.map(|sample| sample[index]));
            let delta = match values {
                [Some(before), Some(after)] if comparable && before == after => {
                    Some("0.00 pp".into())
                }
                [Some(before), Some(after)] if comparable => {
                    Some(format!("{:+.2} pp", after - before))
                }
                _ => None,
            };
            rows.push(row(
                format!("{label} · {window}"),
                values,
                |value| format!("{value:.2}%"),
                delta,
            ));
        }
    }
    rows
}

fn parent_rows(groups: [Option<&CgroupMemory>; 2], same_endpoint: bool) -> Vec<Row> {
    let coverage = groups.map(|group| group?.parent_coverage());
    let mut rows = Vec::new();
    if coverage.iter().any(Option::is_some) {
        rows.push(row(
            "Parent scan coverage",
            coverage,
            |coverage| match coverage {
                ParentCoverage::MountRoot => "Reached visible mount root".into(),
                ParentCoverage::Partial => "Parent scan incomplete".into(),
            },
            None,
        ));
    }
    for (path, parents) in
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::parents)))
    {
        let path = display_path(path);
        let rows_for_path =
            pair(parents.map(|parent| parent.into_iter().flat_map(|parent| parent.sizes())));
        rows.extend(
            rows_for_path.map(|(label, values)| {
                size_row(format!("{path} · {label}"), values, same_endpoint)
            }),
        );
    }
    rows
}

fn pair<K: Ord, V>(
    sides: [impl IntoIterator<Item = (K, V)>; 2],
) -> impl Iterator<Item = (K, [Option<V>; 2])> {
    let mut rows = BTreeMap::new();
    for (index, side) in sides.into_iter().enumerate() {
        for (key, value) in side {
            rows.entry(key).or_insert_with(|| [None, None])[index] = Some(value);
        }
    }
    rows.into_iter()
}

fn display_path(path: &[u8]) -> String {
    safe_text(&String::from_utf8_lossy(path))
}

fn bytes_row(label: impl Into<String>, values: [Option<u64>; 2], comparable: bool) -> Row {
    let delta = match values {
        [Some(before), Some(after)] if comparable => Some(signed_delta(before, after, bytes)),
        _ => None,
    };
    row(label, values, bytes, delta)
}

fn size_row(label: impl Into<String>, values: [Option<MemoryValue>; 2], comparable: bool) -> Row {
    let delta = match values {
        [
            Some(MemoryValue::Bytes(before)),
            Some(MemoryValue::Bytes(after)),
        ] if comparable => Some(signed_delta(before, after, bytes)),
        _ => None,
    };
    row(
        label,
        values,
        |value| match value {
            MemoryValue::Bytes(value) => bytes(value),
            MemoryValue::Unlimited => "Unlimited".into(),
        },
        delta,
    )
}

fn total_row(label: &'static str, values: [Option<u64>; 2]) -> Row {
    // Matching paths do not establish that the kernel counters survived both samples.
    row(label, values, |value| value.to_string(), None)
}

fn row<T: PartialEq>(
    label: impl Into<String>,
    values: [Option<T>; 2],
    format: impl Fn(T) -> String,
    delta: Option<String>,
) -> Row {
    Row {
        label: label.into(),
        changed: values[0] != values[1],
        values: values.map(|value| value.map_or_else(|| "Unavailable".into(), &format)),
        delta,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{num::NonZeroU32, sync::Arc};

    fn sample(endpoint: &str, start_tick: u64, fields: &str) -> Result<Report> {
        let raw = format!("w11term-health-process-memory-v1\n{fields}\nend\n");
        Ok(Report::new(
            (endpoint, "ops", 22),
            (NonZeroU32::new(42).unwrap(), start_tick),
            chrono::DateTime::parse_from_rfc3339("2026-12-02T06:42:00-08:00")?,
            false,
            Arc::new(super::super::parse(raw.as_bytes())?),
        ))
    }

    fn find<'a>(comparison: &'a Comparison, label: &str) -> &'a Row {
        comparison
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|row| row.label == label)
            .unwrap()
    }

    #[test]
    fn compares_gauges_keeps_coverage_and_reverses_the_delta_on_swap() -> Result<()> {
        let before = sample(
            "test",
            7,
            concat!(
                "VmRSS\t1024\nRssAnon\t0\nPss\t512\ncgroup.path\tL2dyb3VwL3dvcmtlcg==\n",
                "cgroup.memory.current\t1048576\ncgroup.memory.high\t2097152\ncgroup.memory.max\tmax\n",
                "cgroup.pressure.some\tavg10=1.00 avg60=0.50 avg300=0.25\ncgroup.event.oom\t0\n",
                "cgroup.parent\t1\ncgroup.parent.memory.max\t4194304\ncgroup.parents\tpartial",
            ),
        )?;
        let after = sample(
            "test",
            7,
            concat!(
                "VmRSS\t3072\nRssAnon\t0\ncgroup.path\tL2dyb3VwL3dvcmtlcg==\n",
                "cgroup.memory.current\t2097152\ncgroup.memory.high\t3145728\ncgroup.memory.max\t4194304\n",
                "cgroup.pressure.some\tavg10=2.50 avg60=0.50 avg300=0.25\ncgroup.event.oom\t3\n",
                "cgroup.parent\t1\ncgroup.parent.memory.max\t2097152\ncgroup.parents\tmount-root",
            ),
        )?;
        let mut comparison = Comparison::new([before, after]);
        assert!(!comparison.different_process());
        assert_eq!(
            find(&comparison, "Resident (RSS)").delta.as_deref(),
            Some("+2.0 MiB")
        );
        assert!(!find(&comparison, "Anonymous RSS").changed);
        let pss = find(&comparison, "Proportional resident (PSS)");
        assert_eq!(pss.values, ["512.0 KiB", "Unavailable"]);
        assert!(pss.changed && pss.delta.is_none());
        let limit = find(&comparison, "Group memory hard limit");
        assert_eq!(limit.values, ["Unlimited", "4.0 MiB"]);
        assert!(limit.changed && limit.delta.is_none());
        assert_eq!(
            find(&comparison, "Some memory stalls · 10 s")
                .delta
                .as_deref(),
            Some("+1.50 pp")
        );
        assert_eq!(
            find(&comparison, "Group memory used").delta.as_deref(),
            Some("+1.0 MiB")
        );
        assert!(!find(&comparison, "Memory high threshold").changed);
        let oom = find(&comparison, "OOM events");
        assert_eq!(oom.values, ["0", "3"]);
        assert!(oom.delta.is_none());
        assert!(find(&comparison, "Parent scan coverage").changed);
        let parent = "/group · Group memory hard limit";
        assert_eq!(find(&comparison, parent).delta.as_deref(), Some("−2.0 MiB"));
        comparison.swap();
        assert_eq!(find(&comparison, parent).delta.as_deref(), Some("+2.0 MiB"));
        assert_eq!(
            find(&comparison, "Resident (RSS)").delta.as_deref(),
            Some("−2.0 MiB")
        );
        Ok(())
    }

    #[test]
    fn retains_both_groups_when_path_or_endpoint_changes() -> Result<()> {
        let before = "VmRSS\t1024\ncgroup.path\tL2E=\ncgroup.memory.current\t1048576";
        for (endpoint, path) in [("test", "L2I="), ("other", "L2E=")] {
            let after = format!("VmRSS\t2048\ncgroup.path\t{path}\ncgroup.memory.current\t2097152");
            let comparison =
                Comparison::new([sample("test", 7, before)?, sample(endpoint, 9, &after)?]);
            assert!(comparison.different_process());
            assert_eq!(
                find(&comparison, "Resident (RSS)").delta.as_deref(),
                Some("+1.0 MiB")
            );
            let group = find(&comparison, "Group memory used");
            assert_eq!(group.values, ["1.0 MiB", "2.0 MiB"]);
            assert!(group.delta.is_none());
        }
        Ok(())
    }
}
