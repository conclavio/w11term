use super::{ContainerId, DEADLINE, Target, triage};
use anyhow::{Context, Result, ensure};
use std::collections::HashSet;
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../../health-docker-processes.sh");
const VERSION: &str = "w11term-docker-processes-v1";
const COLUMNS: [&str; 6] = ["PID", "PPID", "CPU", "RSS", "STATE", "COMMAND"];
const MAX_PROCESSES: usize = 4096;
const MAX_OUTPUT: usize = 768 * 1024;

#[derive(Debug)]
pub struct ContainerProcess {
    pub pid: u32,
    pub parent_pid: u32,
    pub cpu_percent: Option<f64>,
    pub resident_bytes: Option<u64>,
    pub state: String,
    pub name: String,
}

#[derive(Debug)]
pub struct ContainerProcesses {
    pub state: String,
    pub processes: Vec<ContainerProcess>,
}

impl Target {
    pub fn container_processes_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerProcesses> {
        let bytes = self.read_blocking(
            "SSH Docker container processes",
            command(&id),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

fn command(id: &ContainerId) -> String {
    format!(
        "/bin/sh -c {} {VERSION} {}",
        triage::quote(PROBE),
        id.full()
    )
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<ContainerProcesses> {
    let mut lines = std::str::from_utf8(bytes)
        .context("Docker processes are not UTF-8")?
        .lines();
    let preamble = lines
        .next()
        .context("Docker did not report a process snapshot")?;
    let version = format!("{VERSION} {} ", id.full());
    let state = preamble
        .strip_prefix(&version)
        .filter(|state| {
            !state.is_empty()
                && state
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        })
        .context("Docker did not report the selected container process snapshot")?;
    let mut processes = Vec::new();
    if !matches!(state, "running" | "paused") {
        ensure!(
            lines.all(|line| line.trim_ascii().is_empty()),
            "Unexpected Docker process rows for an inactive container"
        );
        return Ok(ContainerProcesses {
            state: state.into(),
            processes,
        });
    }
    let header = lines
        .next()
        .context("Docker did not report process columns")?;
    ensure!(
        header.split_ascii_whitespace().eq(COLUMNS),
        "Docker returned unexpected process columns"
    );
    let mut seen = HashSet::new();
    for line in lines.filter(|line| !line.trim_ascii().is_empty()) {
        ensure!(
            processes.len() < MAX_PROCESSES,
            "Too many Docker container processes"
        );
        let process = parse_process(line)?;
        ensure!(
            seen.insert(process.pid),
            "Docker returned a duplicate process ID"
        );
        processes.push(process);
    }
    Ok(ContainerProcesses {
        state: state.into(),
        processes,
    })
}

fn parse_process(line: &str) -> Result<ContainerProcess> {
    let mut rest = line.trim_ascii_start();
    let mut take = || {
        let end = rest
            .find(|ch: char| ch.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (field, next) = rest.split_at(end);
        rest = next.trim_ascii_start();
        field
    };
    let pid = take().parse().context("Invalid Docker process ID")?;
    ensure!(pid != 0, "Invalid Docker process ID");
    let parent_pid = take().parse().context("Invalid Docker parent process ID")?;
    let cpu = take();
    // ps inherits the daemon's locale, which can differ from the Docker CLI's.
    let cpu_percent = cpu
        .parse::<f64>()
        .or_else(|_| cpu.replace(',', ".").parse())
        .ok()
        .filter(|value| value.is_finite() && *value >= 0.0);
    let resident_bytes = take()
        .parse::<u64>()
        .ok()
        .and_then(|value| value.checked_mul(1024));
    let state = take();
    ensure!(!state.is_empty(), "Docker did not report a process state");
    Ok(ContainerProcess {
        pid,
        parent_pid,
        cpu_percent,
        resident_bytes,
        state: state.into(),
        name: rest.trim_ascii_end().into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_fixed_process_columns_and_pins_the_full_container_id() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let command = command(&id);
        assert!(command.ends_with(&format!(" {VERSION} {}", id.full())));
        assert!(PROBE.contains("comm=COMMAND"));
        assert!(!PROBE.contains("args=COMMAND"));
        assert!(PROBE.contains("{{.State.StartedAt}}"));
        Ok(())
    }

    #[test]
    fn parses_locale_cpu_and_rss_without_splitting_multiword_process_names() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let output = format!(
            "{VERSION} {} running\n  PID PPID CPU RSS STATE COMMAND\n  45 10 12,5 4096 Ss worker pool\n  90 45 - - S 雪\n",
            id.full(),
        );
        let reading = parse(&id, output.as_bytes())?;
        assert_eq!(reading.state, "running");
        assert_eq!(reading.processes[0].pid, 45);
        assert_eq!(reading.processes[0].parent_pid, 10);
        assert_eq!(reading.processes[0].cpu_percent, Some(12.5));
        assert_eq!(reading.processes[0].resident_bytes, Some(4 * 1024 * 1024));
        assert_eq!(reading.processes[0].name, "worker pool");
        assert_eq!(reading.processes[1].resident_bytes, None);
        assert_eq!(reading.processes[1].cpu_percent, None);
        assert_eq!(reading.processes[1].name, "雪");

        let wrong = ContainerId::parse("b".repeat(64))?;
        assert!(parse(&wrong, output.as_bytes()).is_err());
        assert!(parse(&id, output.replace("PPID", "UID").as_bytes()).is_err());
        assert!(parse(&id, format!("{output} 45 1 0 0 S duplicate\n").as_bytes()).is_err());
        let stopped = format!("{VERSION} {} exited\n", id.full());
        let reading = parse(&id, stopped.as_bytes())?;
        assert_eq!(reading.state, "exited");
        assert!(reading.processes.is_empty());
        Ok(())
    }
}
