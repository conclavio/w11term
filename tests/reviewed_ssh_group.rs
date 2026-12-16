//! Opt-in checks against an existing Linux SSH account. Keep the collected
//! Health data and command output out of the test log.
use anyhow::{Context, Result, ensure};
use std::{
    env,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;
use w11term::{
    options::{Authentication, Source, SshOptions},
    session::Session,
    ssh::{
        TriageStreamLimit, TriageTarget,
        health::{ProcessScope, Processes, TimerUnit},
    },
};

fn verified_session() -> Result<(Session, TriageTarget)> {
    let mut options = SshOptions::from_destination(&env::var("W11TERM_TEST_SSH_DESTINATION")?)?;
    let identity = PathBuf::from(
        env::var_os("W11TERM_TEST_SSH_IDENTITY").context("Missing test SSH identity")?,
    );
    ensure!(identity.is_file(), "Missing test SSH identity file");
    let pin = env::var("W11TERM_TEST_SSH_HOST_KEY")?;
    ensure!(
        pin.starts_with("SHA256:"),
        "Provide the trusted host fingerprint"
    );
    options.host_key = Some(pin.clone());
    options.authentication = Authentication::Identity {
        identity: Box::new(identity),
        certificate: None,
    };
    options.player.reconnect = false;
    let pane = Session::start_configured(Source::Ssh(options), Default::default(), false);
    let started = Instant::now();
    let target = loop {
        if let Ok(target) = pane.triage_target() {
            break target;
        }
        ensure!(
            started.elapsed() < Duration::from_secs(20),
            "A verified SSH shell did not become ready"
        );
        thread::sleep(Duration::from_millis(50));
    };
    let plan = target.preview();
    ensure!(plan.host_key_fingerprint == pin, "SSH host key changed");
    Ok((pane, target))
}

#[test]
#[ignore = "needs an explicitly configured Linux SSH host, trusted fingerprint and identity"]
fn scratchpad_health_readings_on_linux() -> Result<()> {
    let (pane, target) = verified_session()?;
    let generation = target.preview().connection_generation;
    let collect = || -> Result<_> {
        let (_cancel, receiver) = oneshot::channel();
        let sample = pane
            .health_target(generation)?
            .sample_blocking(ProcessScope::None, receiver)?;
        ensure!(pane.ssh_connection_generation() == Some(generation));
        ensure!(matches!(sample.processes, Processes::NotRequested));
        ensure!(
            sample
                .load
                .iter()
                .all(|value| value.is_finite() && *value >= 0.0)
        );
        ensure!(sample.memory.total > 0 && sample.memory.available <= sample.memory.total);
        ensure!(sample.memory.swap_free <= sample.memory.swap_total);
        Ok(sample)
    };
    let before = collect()?;
    thread::sleep(Duration::from_secs(1));
    let after = collect()?;
    ensure!(
        after.can_compare_counters(&before),
        "Health readings came from different boots"
    );
    ensure!(
        after.cpu_usage(Some(&before)).total.is_some(),
        "No CPU interval observed"
    );
    println!("Collected two comparable Health snapshots on one SSH session.");
    Ok(())
}

#[test]
#[ignore = "needs a verified Linux host with the standard performance triage tools"]
fn larger_triage_capture_on_linux() -> Result<()> {
    let (pane, target) = verified_session()?;
    let generation = target.connection_generation();
    let limit = TriageStreamLimit::Kib256;
    let reviewed = target.with_stream_limit(limit);
    ensure!(reviewed.preview().max_bytes_per_stream == limit.bytes());
    let report = reviewed.collect_blocking()?;
    ensure!(report.target.max_bytes_per_stream == limit.bytes());
    ensure!(report.target.connection_generation == generation);
    ensure!(report.collection.samples.len() == report.target.probes.len());
    ensure!(
        report
            .collection
            .samples
            .iter()
            .any(|sample| sample.id == "uptime"
                && sample.exit_status == Some(0)
                && !sample.stdout.text.is_empty())
    );
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("triage.json");
    report.save(&path)?;
    let reopened = w11term::ssh::TriageReport::load(&path)?;
    ensure!(reopened.target.max_bytes_per_stream == limit.bytes());
    ensure!(serde_json::to_vec(&reopened.collection)? == serde_json::to_vec(&report.collection)?);
    ensure!(
        pane.triage_target()?.preview().max_bytes_per_stream
            == TriageStreamLimit::default().bytes()
    );
    println!("Verified a larger capture, local report round trip and fresh target defaults.");
    Ok(())
}

#[test]
#[ignore = "needs a verified Linux systemd host with a visible process tree and timers"]
fn health_inventory_links_on_systemd_linux() -> Result<()> {
    let (pane, target) = verified_session()?;
    let generation = target.preview().connection_generation;
    let (_cancel, receiver) = oneshot::channel();
    let sample = pane
        .health_target(generation)?
        .sample_blocking(ProcessScope::Basic, receiver)?;
    let Processes::Sample(processes) = sample.processes else {
        anyhow::bail!("SSH Health could not read the process list");
    };
    let readings = processes.readings(None);
    let pids: std::collections::HashSet<_> =
        readings.iter().map(|(process, _)| process.pid).collect();
    ensure!(
        readings.iter().any(|(process, _)| process
            .parent_pid
            .is_some_and(|parent| parent > 0 && parent != process.pid && pids.contains(&parent))),
        "No visible child and parent pair in the same sample"
    );
    let (_cancel, receiver) = oneshot::channel();
    let inventory = pane
        .health_target(generation)?
        .systemd_timers_blocking(true, receiver)?;
    ensure!(
        inventory.installed_complete,
        "Installed timer list incomplete"
    );
    ensure!(
        inventory
            .rows
            .iter()
            .any(|row| row.listed_by_manager && row.can_inspect()),
        "No inspectable timer listed by systemd"
    );
    for row in inventory.rows.iter().filter(|row| row.can_inspect()) {
        ensure!(
            TimerUnit::parse_instance(&row.name).is_ok_and(|unit| unit.name() == row.name),
            "An inspectable timer could not be looked up by its exact name"
        );
    }
    ensure!(pane.ssh_connection_generation() == Some(generation));
    println!("Verified a parent and child pair and systemd timer names on one SSH session.");
    Ok(())
}

#[test]
#[ignore = "needs an explicitly configured Linux SSH host, trusted fingerprint and identity"]
fn reviewed_checks_overlap_on_linux() -> Result<()> {
    let (pane, target) = verified_session()?;
    let plan = target.preview();
    // Use one remote monotonic clock. Client scheduling and network latency
    // cannot make a series of sequential runs appear concurrent.
    let checks = [
        ("vmstat", "1 3", "/proc/meminfo"),
        ("mpstat", "-P ALL 1 3", "/proc/stat"),
        ("pidstat", "-u 1 3", "/proc/loadavg"),
    ];
    let commands = checks.map(|(tool, args, fallback)| {
        Arc::<str>::from(format!(
            r#"set -e
read start rest < /proc/uptime
if command -v {tool} >/dev/null 2>&1; then
    method=installed
    {tool} {args} > /dev/null
else
    method=absent
    read first rest < {fallback}
    sleep 2
    read last rest < {fallback}
fi
read end rest < /proc/uptime
printf '{tool} %s %s %s\n' "$method" "$start" "$end""#
        ))
    });
    let keep = commands.iter().map(|_| oneshot::channel().1).collect();
    let results = target.run_reviewed_group(&commands, 16 * 1024, || false, |_, _| {}, keep)?;
    ensure!(results.len() == checks.len());
    let (mut last_start, mut first_end) = (0.0_f64, f64::INFINITY);
    for ((tool, _, fallback), result) in checks.into_iter().zip(results) {
        let check = result?;
        ensure!(
            check.elapsed_ms > 0 && check.collected_unix_ms > 0,
            "Missing client timing"
        );
        ensure!(
            check.exit_status == Some(0) && !check.partial,
            "{tool} check failed with status {:?}",
            check.exit_status
        );
        let mut values = check.stdout.split_whitespace();
        ensure!(values.next() == Some(tool), "Result order changed");
        match values.next() {
            Some("installed") => println!("Collected {tool}"),
            Some("absent") => println!("{tool} unavailable, sampled {fallback}"),
            _ => anyhow::bail!("Missing check type"),
        }
        let start = values.next().context("Missing start")?.parse::<f64>()?;
        let end = values.next().context("Missing end")?.parse::<f64>()?;
        ensure!(start.is_finite() && end.is_finite() && end > start);
        first_end = first_end.min(end);
        last_start = last_start.max(start);
    }
    ensure!(
        first_end > last_start,
        "The three measurements did not overlap"
    );
    ensure!(pane.ssh_connection_generation() == Some(plan.connection_generation));
    println!(
        "All three SSH checks overlapped for {:.2} seconds.",
        first_end - last_start
    );
    Ok(())
}
