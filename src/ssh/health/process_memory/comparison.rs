use super::{CgroupMemory, PROPORTIONAL, RESIDENT, measured, report::Report};
use anyhow::{Context, Result};
use std::{collections::BTreeMap, path::Path};

mod analysis;
mod archive;
pub mod budget;
mod export;
mod values;
pub use archive::Archive;
pub(crate) use archive::{KIND as ARCHIVE_KIND, MAX_BYTES as ARCHIVE_MAX_BYTES};
pub use values::Row;
pub(super) use values::{CgroupPath, Delta};
use values::{Observation, bytes_row, size_row, total_row};

pub struct Comparison {
    archive: Archive,
    pub sections: Vec<Section>,
}

pub struct Section {
    id: &'static str,
    pub title: &'static str,
    pub rows: Vec<Row>,
}

impl Comparison {
    pub fn open([before, after]: [&Path; 2]) -> Result<Self> {
        Ok(Self::new(Archive {
            names: [before, after].map(archive::source_name),
            reports: [
                Report::open(before).context("Opening Before process memory report")?,
                Report::open(after).context("Opening After process memory report")?,
            ],
        }))
    }

    /// Compare two measured slots in the user's chosen order. Scheduled
    /// positions stay meaningful when a recording contains gaps.
    pub fn from_recording(
        history: &super::history::History,
        [before, after]: [usize; 2],
    ) -> Option<Self> {
        if before == after {
            return None;
        }
        let reading = |index: usize| history.buckets().get(index)?.clone();
        let reports = [reading(before)?, reading(after)?];
        let names = [before, after].map(|index| {
            format!(
                "Sample {} · +{} s",
                index + 1,
                index as u64 * crate::ssh::health::HISTORY_INTERVAL.as_secs(),
            )
        });
        Some(Self::new(Archive { names, reports }))
    }

    pub fn open_archive(path: &Path) -> Result<Self> {
        Archive::open(path).map(Self::new)
    }

    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    pub fn names(&self) -> [&str; 2] {
        self.archive.names.each_ref().map(String::as_str)
    }

    pub fn sides(&self) -> &[Report; 2] {
        &self.archive.reports
    }

    fn new(archive: Archive) -> Self {
        let sections = sections(&archive.reports);
        Self { archive, sections }
    }

    pub fn swap(&mut self) {
        self.archive.names.swap(0, 1);
        self.archive.reports.swap(0, 1);
        self.sections = sections(self.sides());
    }

    pub fn different_process(&self) -> bool {
        let [before, after] = self.sides();
        before.endpoint() != after.endpoint() || before.identity() != after.identity()
    }
}

fn sections(sides: &[Report; 2]) -> Vec<Section> {
    let memory = sides.each_ref().map(|report| report.memory.as_ref());
    let same_endpoint = sides[0].endpoint() == sides[1].endpoint();
    let mut sections = vec![
        Section {
            id: "resident",
            title: "Resident memory",
            rows: pair(memory.map(|reading| measured(&RESIDENT, &reading.resident)))
                .map(|(field, values)| bytes_row(field, values, true))
                .collect(),
        },
        Section {
            id: "proportional",
            title: "Proportional and private memory",
            rows: pair(memory.map(|reading| measured(&PROPORTIONAL, &reading.rollup)))
                .map(|(field, values)| bytes_row(field, values, true))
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
    let sizes = pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::size_fields)))
        .map(|(field, values)| size_row(field, values, same_group));
    let mut breakdown: Vec<_> =
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::breakdown_fields)))
            .map(|(field, values)| bytes_row(field, values, same_group))
            .collect();
    breakdown.extend(
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::reclaim_fields)))
            .map(|(field, values)| total_row(field, values)),
    );
    let margins = pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::margin_fields)))
        .map(|((metric, label), values)| {
            Row::new(
                metric,
                label,
                values.map(|value| value.map(Observation::margin)),
                None,
            )
        })
        .collect();
    [
        Section {
            id: "cgroup",
            title: "Cgroup v2 memory",
            rows: std::iter::once(Row::new(
                "path",
                "Group path",
                paths.map(|path| {
                    path.map(|path| Observation::Path {
                        path: CgroupPath::new(path),
                    })
                }),
                None,
            ))
            .chain(sizes)
            .collect(),
        },
        Section {
            id: "cgroup-memory-stat",
            title: "Group memory breakdown and reclaim",
            rows: breakdown,
        },
        Section {
            id: "cgroup-pressure",
            title: "Cgroup memory pressure",
            rows: pressure_rows(groups, same_group),
        },
        Section {
            id: "cgroup-margins",
            title: "Tightest measured limit margins",
            rows: margins,
        },
        Section {
            id: "cgroup-parents",
            title: "Parent cgroup limits",
            rows: parent_rows(groups, same_endpoint),
        },
        Section {
            id: "cgroup-events",
            title: "Local memory event totals",
            rows: pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::event_fields)))
                .map(|(field, values)| total_row(field, values))
                .collect(),
        },
    ]
}

fn pressure_rows(groups: [Option<&CgroupMemory>; 2], comparable: bool) -> Vec<Row> {
    let pressures = groups.map(|group| group.map(|group| &group.pressure));
    let series = [
        (
            "some",
            "Some memory stalls",
            pressures.map(|pressure| pressure?.some),
        ),
        (
            "full",
            "Full memory stalls",
            pressures.map(|pressure| pressure?.full),
        ),
    ];
    let mut rows = Vec::new();
    for (scope, label, averages) in series {
        if averages.iter().all(Option::is_none) {
            continue;
        }
        for (index, (seconds, window)) in [(10, "10 s"), (60, "1 min"), (300, "5 min")]
            .into_iter()
            .enumerate()
        {
            let values = averages.map(|value| value.map(|sample| sample[index]));
            rows.push(Row::new(
                format!("{scope}.avg{seconds}"),
                format!("{label} · {window}"),
                values.map(|value| value.map(|value| Observation::Percent { value })),
                Delta::percentage_points(values, comparable),
            ));
        }
    }
    rows
}

fn parent_rows(groups: [Option<&CgroupMemory>; 2], same_endpoint: bool) -> Vec<Row> {
    let coverage = groups.map(|group| group?.parent_coverage());
    let mut rows = Vec::new();
    if coverage.iter().any(Option::is_some) {
        rows.push(Row::new(
            "coverage",
            "Parent scan coverage",
            coverage.map(|scan| scan.map(|scan| Observation::Coverage { scan })),
            None,
        ));
    }
    for (path, parents) in
        pair(groups.map(|group| group.into_iter().flat_map(CgroupMemory::parents)))
    {
        let path = CgroupPath::new(path);
        let rows_for_path =
            pair(parents.map(|parent| parent.into_iter().flat_map(|parent| parent.size_fields())));
        rows.extend(
            rows_for_path
                .map(|(field, values)| size_row(field, values, same_endpoint).in_parent(&path)),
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

    fn comparison(reports: [Report; 2]) -> Comparison {
        Comparison::new(Archive {
            names: ["before.json".into(), "after.json".into()],
            reports,
        })
    }

    #[test]
    fn review_keeps_direction_omissions_and_scope_without_names_or_paths() -> Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let path = STANDARD.encode(b"/private.slice/tenant.service");
        let fixed = format!(
            "VmSwap\t0\ncgroup.path\t{path}\ncgroup.memory.max\tmax\n\
            cgroup.parent\t1\ncgroup.parent.memory.current\t999\ncgroup.parent.memory.max\t1000\n\
            cgroup.parents\tpartial"
        );
        let mut before = sample("private-host", 11, &format!("VmRSS\t20\nPss\t0\n{fixed}"))?;
        before.stale = true;
        let mut after = sample("other-host", 22, &format!("VmRSS\t30\n{fixed}"))?;
        after.sampled_at += chrono::Duration::seconds(15);
        let mut pair = comparison([before, after]);
        let all = pair.analysis(false);
        for visible in [
            "Different endpoint",
            "Before is stale",
            "After minus Before = 15000 ms",
            "VmRSS = 20480 B → 30720 B (+10240 B)",
            "Pss = 0 B → unknown",
            "path = G1 → G2",
            "G3 1 B below threshold",
            "G4 1 B below threshold",
            "memory.current = G3 999 B → G4 999 B",
            "VmSwap = 0 B → 0 B",
        ] {
            assert!(all.contains(visible), "{visible} missing from {all}");
        }
        for hidden in [
            "private-host",
            "private.slice",
            "tenant.service",
            "other-host",
            &path,
            "before.json",
            "2026-12-02",
        ] {
            assert!(!all.contains(hidden), "exposed {hidden}");
        }
        pair.swap();
        let changed = pair.analysis(true);
        assert!(changed.contains("VmRSS = 30720 B → 20480 B (-10240 B)"));
        assert!(changed.contains("Pss = unknown → 0 B"));
        assert!(changed.contains("After is stale"));
        assert!(changed.contains("After minus Before = -15000 ms"));
        assert!(!changed.contains("VmSwap"));
        Ok(())
    }

    #[test]
    fn review_caps_deep_ancestor_lists_without_splitting_a_row_or_losing_local_events() -> Result<()>
    {
        use base64::{Engine, engine::general_purpose::STANDARD};
        use std::fmt::Write;
        let fields = |prefix: &str| {
            let path = STANDARD.encode(format!("/private-{prefix}").repeat(33));
            let mut fields = format!("VmRSS\t2\ncgroup.path\t{path}\ncgroup.event.oom_kill\t1");
            for depth in 1..=32 {
                write!(fields, "\ncgroup.parent\t{depth}").unwrap();
                for metric in [
                    "memory.current",
                    "memory.peak",
                    "memory.high",
                    "memory.max",
                    "memory.swap.current",
                    "memory.swap.max",
                ] {
                    write!(fields, "\ncgroup.parent.{metric}\t{}", u64::MAX).unwrap();
                }
            }
            fields.push_str("\ncgroup.parents\tpartial");
            fields
        };
        let pair = comparison([
            sample("host", 1, &fields("x"))?,
            sample("host", 1, &fields("y"))?,
        ]);
        let text = pair.analysis(false);
        assert!(text.len() <= crate::openrouter::MAX_INPUT);
        assert!(text.contains("oom_kill = 1 → 1"));
        assert!(!text.ends_with("additional rows omitted for length."));
        let small = pair.analysis_with_limit(false, 16 * 1024);
        assert!(small.len() <= 16 * 1024);
        assert!(small.contains("oom_kill = 1 → 1"));
        assert!(small.ends_with("additional rows omitted for length."));
        assert!(text.starts_with(small.rsplit_once('\n').unwrap().0));
        assert!(!text.contains("private-"));
        Ok(())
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
        let mut comparison = comparison([before, after]);
        assert!(!comparison.different_process());
        assert_eq!(
            find(&comparison, "Resident (RSS)")
                .display_delta()
                .as_deref(),
            Some("+2.0 MiB")
        );
        assert!(!find(&comparison, "Anonymous RSS").changed);
        let pss = find(&comparison, "Proportional resident (PSS)");
        assert_eq!(pss.display_values(), ["512.0 KiB", "Unavailable"]);
        assert!(pss.changed && pss.display_delta().is_none());
        let limit = find(&comparison, "Group memory hard limit");
        assert_eq!(limit.display_values(), ["Unlimited", "4.0 MiB"]);
        assert!(limit.changed && limit.display_delta().is_none());
        assert_eq!(
            find(&comparison, "Some memory stalls · 10 s")
                .display_delta()
                .as_deref(),
            Some("+1.50 pp")
        );
        assert_eq!(
            find(&comparison, "Group memory used")
                .display_delta()
                .as_deref(),
            Some("+1.0 MiB")
        );
        assert!(!find(&comparison, "Memory high threshold").changed);
        let oom = find(&comparison, "OOM events");
        assert_eq!(oom.display_values(), ["0", "3"]);
        assert!(oom.display_delta().is_none());
        assert!(find(&comparison, "Parent scan coverage").changed);
        let parent = "/group · Group memory hard limit";
        assert_eq!(
            find(&comparison, parent).display_delta().as_deref(),
            Some("−2.0 MiB")
        );
        comparison.swap();
        assert_eq!(
            find(&comparison, parent).display_delta().as_deref(),
            Some("+2.0 MiB")
        );
        assert_eq!(
            find(&comparison, "Resident (RSS)")
                .display_delta()
                .as_deref(),
            Some("−2.0 MiB")
        );
        Ok(())
    }

    #[test]
    fn retains_both_groups_when_path_or_endpoint_changes() -> Result<()> {
        let before = "VmRSS\t1024\ncgroup.path\tL2E=\ncgroup.memory.current\t1048576";
        for (endpoint, path) in [("test", "L2I="), ("other", "L2E=")] {
            let after = format!("VmRSS\t2048\ncgroup.path\t{path}\ncgroup.memory.current\t2097152");
            let comparison = comparison([sample("test", 7, before)?, sample(endpoint, 9, &after)?]);
            assert!(comparison.different_process());
            assert_eq!(
                find(&comparison, "Resident (RSS)")
                    .display_delta()
                    .as_deref(),
                Some("+1.0 MiB")
            );
            let group = find(&comparison, "Group memory used");
            assert_eq!(group.display_values(), ["1.0 MiB", "2.0 MiB"]);
            assert!(group.display_delta().is_none());
        }
        Ok(())
    }
}
