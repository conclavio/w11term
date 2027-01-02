//! Explicit, read-only check. Ordinary group Health checks do not need Docker.
use super::{Target, check_with};
use crate::ssh::health::{Container, ContainerId};
use anyhow::{Result, ensure};
use tokio::sync::oneshot;

const MAX_PROBLEMS: usize = 256;
const MAX_FIELD_BYTES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub id: ContainerId,
    pub name: String,
    pub status: String,
}

pub type Results = super::Results<Vec<Problem>>;

pub fn check_blocking(
    targets: Vec<(u64, Target)>,
    cancel: oneshot::Receiver<()>,
) -> Result<Results> {
    check_with(targets, cancel, read)
}

async fn read(target: Target) -> Result<Vec<Problem>> {
    problems(target.containers().await?)
}

fn valid_field(text: &str) -> bool {
    text.len() <= MAX_FIELD_BYTES && !text.trim().is_empty() && !text.chars().any(char::is_control)
}

fn known_state(container: &Container) -> bool {
    let status = container.status.as_str();
    match container.state.as_str() {
        // The inventory recognizes one health suffix. Never turn a malformed
        // health marker or a contradictory state into an all-clear.
        "running" => {
            let uptime = [" (healthy)", " (unhealthy)", " (health: starting)"]
                .into_iter()
                .find_map(|suffix| status.strip_suffix(suffix))
                .unwrap_or(status);
            (uptime == "Up" || uptime.starts_with("Up "))
                && !uptime.contains(['(', ')'])
                && !uptime.to_ascii_lowercase().contains("health")
        }
        "paused" => status.starts_with("Up ") && status.ends_with(" (Paused)"),
        "created" => status == "Created",
        "restarting" => status.starts_with("Restarting ("),
        "removing" => status.eq_ignore_ascii_case("Removal In Progress"),
        "exited" => status.starts_with("Exited ("),
        "dead" => status == "Dead",
        _ => false,
    }
}

fn problems(containers: Vec<Container>) -> Result<Vec<Problem>> {
    let mut issues = Vec::new();
    for container in containers {
        ensure!(
            valid_field(&container.name) && valid_field(&container.status),
            "Invalid or oversized Docker container name or status"
        );
        ensure!(
            known_state(&container),
            "Unrecognized Docker state or health status"
        );
        if !container.needs_attention() {
            continue;
        }
        ensure!(
            issues.len() < MAX_PROBLEMS,
            "More than {MAX_PROBLEMS} Docker containers need attention"
        );
        let status = format!("{} · {}", container.state, container.status);
        ensure!(
            status.len() <= MAX_FIELD_BYTES,
            "Oversized Docker container status"
        );
        issues.push(Problem {
            id: container.id,
            name: container.name,
            status,
        });
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(index: usize, state: &str, status: &str) -> Container {
        Container {
            id: ContainerId::parse(format!("{index:064x}")).unwrap(),
            name: format!("worker-{index}"),
            image: "example".into(),
            state: state.into(),
            status: status.into(),
            ports: String::new(),
            compose: None,
        }
    }

    #[test]
    fn keeps_only_inventory_alerts_with_full_ids_and_explicit_state() {
        assert!(problems(Vec::new()).unwrap().is_empty());
        let rows = [
            ("running", "Up 3 minutes (unhealthy)"),
            ("restarting", "Restarting (1)"),
            ("dead", "Dead"),
            ("created", "Created"),
            ("removing", "Removal In Progress"),
            ("paused", "Up 1 hour (Paused)"),
            ("exited", "Exited (0)"),
            ("running", "Up 2 days"),
            ("running", "Up 1 minute (healthy)"),
            ("running", "Up 4 seconds (health: starting)"),
        ];
        let items = rows
            .iter()
            .enumerate()
            .map(|(i, &(state, status))| container(i, state, status))
            .collect();
        let found = problems(items).unwrap();
        assert_eq!(found.len(), 3);
        for (i, problem) in found.iter().enumerate() {
            assert_eq!(problem.id.full(), format!("{i:064x}"));
            assert_eq!(problem.name, format!("worker-{i}"));
            assert_eq!(problem.status, format!("{} · {}", rows[i].0, rows[i].1));
        }
    }

    #[test]
    fn invalid_rows_reject_the_whole_host_instead_of_hiding_problems() {
        for (state, status) in [
            ("", "Up"),
            ("unknown", "Up"),
            ("running", " "),
            ("running", "Up 1 minute (health: unknown)"),
            ("running", "Up (unhealthy"),
            ("running", "Up (healthy) (unhealthy)"),
            ("running", "Up 2 minutes unhealthy"),
            ("exited", "Restarting (1)"),
            ("exited", "Exited\nother"),
        ] {
            assert!(
                problems(vec![
                    container(1, "dead", "Dead"),
                    container(2, state, status)
                ])
                .is_err()
            );
        }
    }

    #[test]
    fn bounds_both_display_fields_and_counts_only_affected_rows() {
        let mut entries: Vec<_> = (0..MAX_PROBLEMS)
            .map(|i| container(i, "dead", "Dead"))
            .collect();
        entries.push(container(MAX_PROBLEMS, "running", "Up"));
        assert_eq!(problems(entries).unwrap().len(), MAX_PROBLEMS);
        assert!(
            problems(
                (0..=MAX_PROBLEMS)
                    .map(|i| container(i, "dead", "Dead"))
                    .collect()
            )
            .is_err()
        );

        let mut row = container(1, "dead", "Dead");
        row.name = "a".repeat(MAX_FIELD_BYTES + 1);
        assert!(problems(vec![row]).is_err());
        let status = "x".repeat(MAX_FIELD_BYTES);
        assert!(problems(vec![container(1, "dead", &status)]).is_err());
    }
}
