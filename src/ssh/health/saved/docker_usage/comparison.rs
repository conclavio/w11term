use super::{Report, Row, Sort};
use anyhow::{Result, ensure};
use std::collections::BTreeMap;

pub struct Change<'a> {
    before: Option<&'a Row>,
    after: Option<&'a Row>,
}

impl<'a> Change<'a> {
    pub fn before(&self) -> Option<&'a Row> {
        self.before
    }

    pub fn after(&self) -> Option<&'a Row> {
        self.after
    }

    pub fn row(&self) -> &'a Row {
        self.after
            .or(self.before)
            .expect("change has at least one row")
    }

    pub fn readings(&self, metric: Sort) -> Option<(u64, u64)> {
        let before = metric.saved_value(self.before?.usage.as_ref()?)?;
        let after = metric.saved_value(self.after?.usage.as_ref()?)?;
        Some((before, after))
    }

    pub fn delta(&self, metric: Sort) -> Option<i128> {
        let (before, after) = self.readings(metric)?;
        Some(i128::from(after) - i128::from(before))
    }

    pub fn has_changes(&self) -> bool {
        let (Some(before), Some(after)) = (self.before, self.after) else {
            return true;
        };
        if before.name != after.name {
            return true;
        }
        match (&before.usage, &after.usage) {
            (Some(before), Some(after)) => Sort::OPTIONS
                .into_iter()
                .any(|(metric, _)| metric.saved_value(before) != metric.saved_value(after)),
            (None, None) => false,
            _ => true,
        }
    }
}

impl Report {
    pub fn compare<'a>(&'a self, after: &'a Self) -> Result<Vec<Change<'a>>> {
        ensure!(
            self.endpoint == after.endpoint,
            "Docker usage snapshots must have the same SSH endpoint"
        );
        let mut after_rows: BTreeMap<_, _> = after
            .containers
            .iter()
            .map(|row| (row.id.as_str(), row))
            .collect();
        let mut changes: Vec<_> = self
            .containers
            .iter()
            .map(|row| Change {
                before: Some(row),
                after: after_rows.remove(row.id.as_str()),
            })
            .collect();
        changes.extend(after_rows.into_values().map(|row| Change {
            before: None,
            after: Some(row),
        }));
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(port: u16, rows: serde_json::Value) -> Report {
        let reported = rows
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| !row["usage"].is_null())
            .count();
        let wire = json!({
            "kind": super::super::KIND, "schema_version": 1,
            "endpoint": { "host": "docker.example", "user": "test", "port": port },
            "sampled_at": "2026-07-01T12:30:00-07:00", "stale": false,
            "scope": { "compose_project": null, "compose_service": null, "filter": "" },
            "sort": "cpu", "reported_containers": reported,
            "containers": rows,
        });
        Report::parse(wire.to_string().as_bytes()).unwrap()
    }

    fn reading(cpu: Option<u64>, memory: u64) -> serde_json::Value {
        json!({
            "cpu_basis_points": cpu, "memory_used_bytes": memory, "memory_limit_basis_points": null,
            "memory_display": "", "network_display": "", "block_io_display": "", "tasks": null
        })
    }

    #[test]
    fn joins_renamed_containers_by_full_id_and_never_diffs_missing_values() -> Result<()> {
        let matched = "a".repeat(64);
        let before_only = "b".repeat(64);
        let after_only = "c".repeat(64);
        let no_usage = "d".repeat(64);
        let before = report(
            22,
            json!([
                {"id": matched, "name": "old", "usage": reading(None, u64::MAX)},
                {"id": before_only, "name": "same name", "usage": null},
                {"id": no_usage, "name": "missing", "usage": reading(Some(100), 3)}
            ]),
        );
        let after_rows = json!([
            {"id": matched, "name": "renamed", "usage": reading(Some(21000), 0)},
            {"id": after_only, "name": "same name", "usage": null},
            {"id": no_usage, "name": "missing", "usage": null}
        ]);
        let after = report(22, after_rows.clone());
        let rows = before.compare(&after)?;
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].row().name, "renamed");
        assert_eq!(rows[0].delta(Sort::Memory), Some(-i128::from(u64::MAX)));
        assert_eq!(rows[0].delta(Sort::Cpu), None);
        assert!(rows[1].after.is_none());
        assert_eq!(rows[2].delta(Sort::Memory), None);
        assert!(rows[3].before.is_none());
        assert!(before.compare(&report(2222, after_rows)).is_err());
        Ok(())
    }

    #[test]
    fn only_changes_keeps_renames_and_coverage_transitions() -> Result<()> {
        let before = report(
            22,
            json!([
                {"id": "a".repeat(64), "name": "stable", "usage": reading(None, 7)},
                {"id": "b".repeat(64), "name": "unavailable", "usage": null},
                {"id": "c".repeat(64), "name": "metric", "usage": reading(None, 7)},
                {"id": "d".repeat(64), "name": "name", "usage": null},
                {"id": "e".repeat(64), "name": "sample", "usage": null},
                {"id": "f".repeat(64), "name": "gone", "usage": null}
            ]),
        );
        let after = report(
            22,
            json!([
                {"id": "a".repeat(64), "name": "stable", "usage": reading(None, 7)},
                {"id": "b".repeat(64), "name": "unavailable", "usage": null},
                {"id": "c".repeat(64), "name": "metric", "usage": reading(Some(0), 7)},
                {"id": "d".repeat(64), "name": "renamed", "usage": null},
                {"id": "e".repeat(64), "name": "sample", "usage": reading(None, 7)},
                {"id": "0".repeat(64), "name": "new", "usage": null}
            ]),
        );
        let changes: Vec<_> = before
            .compare(&after)?
            .into_iter()
            .filter(Change::has_changes)
            .map(|row| row.row().name.as_str())
            .collect();

        assert_eq!(changes, ["metric", "renamed", "sample", "gone", "new"]);
        Ok(())
    }
}
