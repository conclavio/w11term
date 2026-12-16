use super::*;
use anyhow::{Context, Result};
use w11term::ssh::health::{HISTORY_SLOTS, process_handles, process_io, process_memory};

const MEMORY: &str = "w11term-health-process-memory-v1\nVmRSS\t4096\nRssAnon\t2048\nend\n";
const STORAGE_BEFORE: &str = concat!(
    "w11term-health-process-io-v1\nsample\twatch\t100\n",
    "read_bytes\t4096\nwrite_bytes\t8192\nsample-end\nend\n",
);
const STORAGE_AFTER: &str = concat!(
    "w11term-health-process-io-v1\nsample\twatch\t105\n",
    "read_bytes\t9216\nwrite_bytes\t18432\nsample-end\nend\n",
);
const STORAGE_RESUMED: &str = concat!(
    "w11term-health-process-io-v1\nsample\twatch\t115\n",
    "read_bytes\t921600\nwrite_bytes\t1843200\nsample-end\nend\n",
);
const STORAGE_FINAL: &str = concat!(
    "w11term-health-process-io-v1\nsample\twatch\t120\n",
    "read_bytes\t926720\nwrite_bytes\t1853440\nsample-end\nend\n",
);
const BOOT: &str = "90a364b8-a5d7-405f-8d04-920a94650d99";
const DESCRIPTOR_COUNT: &str = concat!(
    "w11term-health-process-handles-v5\x0090a364b8-a5d7-405f-8d04-920a94650d99\x003\x00complete\x00",
    "64\x00unlimited\x00end\x00limited\x00none\x00\x00end\x00complete\x00",
);
const GONE: &str = "no-longer-visible";
const REUSED: &str = "pid-reused";
const GENERIC: &str = "generic-error";
const STALLED: &str = "stalled";
const GONE_MESSAGE: &[u8] = b"The selected process is no longer visible.\n";
const REUSED_MESSAGE: &[u8] =
    b"This PID now belongs to a different process. Select a current process in SSH Health.\n";

pub(super) fn reply(
    root: &Path,
    command: &[u8],
    channel: ChannelId,
    session: &mut server::Session,
) -> Result<bool> {
    let plan = root.join("process-recording");
    if !plan.is_dir() {
        return Ok(false);
    }
    let probe = if command.starts_with(b"/bin/sh -c '# w11term-health-process-memory-v1")
        && command.ends_with(b" w11term-health-process-memory 42 7")
    {
        "memory"
    } else if command.starts_with(b"/bin/sh -c '# w11term-health-process-io-v1")
        && command.ends_with(b" w11term-health-process-io 42 7 watch")
    {
        "storage"
    } else if command.starts_with(b"/bin/sh -c '# w11term-health-process-handles-v5") {
        if command.ends_with(b" w11term-health-process-handles 42 7 0 65536") {
            "descriptor-count"
        } else if command.ends_with(b" w11term-health-process-handles 42 7 256 65536") {
            "descriptor-details"
        } else {
            return Ok(false);
        }
    } else {
        return Ok(false);
    };
    let trace = plan.join("trace");
    let index = fs::read_to_string(&trace)?.lines().count();
    let response = fs::read(plan.join(format!("{index}-{probe}")))
        .with_context(|| format!("Unexpected fixture probe {probe} at {index}"))?;
    writeln!(fs::OpenOptions::new().append(true).open(trace)?, "{probe}")?;
    session.channel_success(channel)?;
    if response == STALLED.as_bytes() {
        return Ok(true);
    }
    let failure = match response.as_slice() {
        mode if mode == GONE.as_bytes() => Some((81, GONE_MESSAGE)),
        mode if mode == REUSED.as_bytes() => Some((82, REUSED_MESSAGE)),
        // A matching diagnostic string alone must not make an exit status 1 recoverable.
        mode if mode == GENERIC.as_bytes() => Some((1, GONE_MESSAGE)),
        _ => None,
    };
    if let Some((status, message)) = failure {
        session.extended_data(channel, 1, message)?;
        session.exit_status_request(channel, status)?;
    } else {
        session.data(channel, response)?;
        session.exit_status_request(channel, 0)?;
    }
    session.eof(channel)?;
    session.close(channel)?;
    Ok(true)
}

#[tokio::test]
async fn descriptor_watch_releases_a_stalled_slot_without_hiding_process_reuse() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let plan = remote.path().join("process-recording");
    fs::create_dir(&plan).unwrap();
    fs::write(plan.join("trace"), []).unwrap();
    for (index, response) in [STALLED, DESCRIPTOR_COUNT, REUSED].iter().enumerate() {
        fs::write(plan.join(format!("{index}-descriptor-count")), response).unwrap();
    }
    let generation = pane.health_connection_generation().unwrap();
    let read = |seconds| {
        let target = pane.health_target(generation).unwrap();
        tokio::task::spawn_blocking(move || {
            let (_keep_reading, cancel) = tokio::sync::oneshot::channel();
            let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
            target.descriptor_watch_slot_blocking(
                std::num::NonZeroU32::new(42).unwrap(),
                7,
                deadline,
                cancel,
            )
        })
    };
    assert!(read(1).await.unwrap().unwrap().is_none());
    let recovered = read(5).await.unwrap().unwrap().unwrap();
    assert_eq!(recovered.usage.count, 3);
    assert_eq!(recovered.boot_id.as_deref(), Some(BOOT));
    let failure = read(5)
        .await
        .unwrap()
        .err()
        .expect("PID change must stop the watch");
    assert!(
        format!("{failure:#}").contains("different process"),
        "{failure:#}"
    );
    assert_eq!(
        fs::read_to_string(plan.join("trace"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    assert_eq!(pane.health_connection_generation().unwrap(), generation);
    server.abort();
}

#[tokio::test]
async fn storage_watch_recovers_after_timeout_but_rejects_a_reused_pid() {
    let (pane, _, remote, _, server) = fixture(false).await;
    let plan = remote.path().join("process-recording");
    fs::create_dir(&plan).unwrap();
    fs::write(plan.join("trace"), []).unwrap();
    for (index, response) in [STALLED, STORAGE_RESUMED, STORAGE_FINAL, REUSED]
        .iter()
        .enumerate()
    {
        fs::write(plan.join(format!("{index}-storage")), response).unwrap();
    }
    let generation = pane.health_connection_generation().unwrap();
    let read = |seconds| {
        let target = pane.health_target(generation).unwrap();
        tokio::task::spawn_blocking(move || {
            let (_keep_reading, cancel) = tokio::sync::oneshot::channel();
            target.process_storage_watch_slot_blocking(
                std::num::NonZeroU32::new(42).unwrap(),
                7,
                std::time::Instant::now() + Duration::from_secs(seconds),
                cancel,
            )
        })
    };
    assert!(read(1).await.unwrap().unwrap().is_none());
    let baseline = read(5).await.unwrap().unwrap().unwrap();
    let after = read(5).await.unwrap().unwrap().unwrap();
    let interval = after.rates_since(&baseline).unwrap();
    assert_eq!((interval.read, interval.write), (Some(1024), Some(2048)));
    let failure = read(5)
        .await
        .unwrap()
        .err()
        .expect("PID change must stop the watch");
    assert!(
        format!("{failure:#}").contains("different process"),
        "{failure:#}"
    );
    assert_eq!(pane.health_connection_generation().unwrap(), generation);
    server.abort();
}

async fn record(
    verb: &str,
    seconds: u64,
    probes: &[(&str, &str)],
) -> (Result<Value>, tempfile::TempDir) {
    let (pane, _, remote, _, server) = fixture(false).await;
    let plan = remote.path().join("process-recording");
    fs::create_dir(&plan).unwrap();
    fs::write(plan.join("trace"), []).unwrap();
    for (index, (probe, response)) in probes.iter().enumerate() {
        fs::write(plan.join(format!("{index}-{probe}")), response).unwrap();
    }

    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("history.json");
    let generation = pane.health_connection_generation().unwrap();
    let request: Request = serde_json::from_value(json!({
        "verb": verb,
        "pane": 1,
        "process_pid": 42,
        "process_start_ticks": 7,
        "connection_generation": generation,
        "seconds": seconds,
        "output_file": path,
    }))
    .unwrap();
    let result = tokio::time::timeout(
        Duration::from_secs(seconds + 10),
        registry(&pane).execute(request, Arc::new(|_, _, _| anyhow::bail!("unused"))),
    )
    .await
    .expect("loopback recording should finish");
    let trace = fs::read_to_string(plan.join("trace")).unwrap();
    assert_eq!(
        trace.lines().collect::<Vec<_>>(),
        probes.iter().map(|(probe, _)| *probe).collect::<Vec<_>>()
    );
    if let Ok(receipt) = &result {
        assert_eq!(receipt["pane"], 1);
        assert_eq!(receipt["connection_generation"], generation);
        assert_eq!(receipt["report_path"], json!(path));
    }
    drop(pane);
    server.abort();
    (result, output)
}

fn read_history(result: Result<Value>, output: &tempfile::TempDir) -> (PathBuf, Value) {
    let path = output.path().join("history.json");
    result.unwrap();
    let report = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    (path, report)
}

#[tokio::test]
async fn memory_retains_a_baseline_after_the_process_is_no_longer_visible() {
    let (result, output) = record(
        "ssh-process-memory-record",
        5,
        &[("memory", MEMORY), ("memory", GONE)],
    )
    .await;
    let (path, report) = read_history(result, &output);
    assert_eq!(
        report["termination"],
        json!({"sample_index": 1, "reason": "no_longer_visible"})
    );
    assert_eq!(report["recording_seconds"], 5);
    let reading = &report["buckets"][0];
    assert_eq!(
        reading["process"],
        json!({"pid": 42, "start_time_ticks": 7})
    );
    assert_eq!(reading["reading"], MEMORY);
    let saved = process_memory::history::History::open(&path).unwrap();
    assert_eq!(saved.buckets().len(), 2);
    assert!(saved.buckets()[1].is_none());
}

#[tokio::test]
async fn storage_retains_the_measured_interval_when_the_pid_is_reused() {
    let (result, output) = record(
        "ssh-process-storage-record",
        10,
        &[
            ("storage", STORAGE_BEFORE),
            ("storage", STORAGE_AFTER),
            ("storage", REUSED),
        ],
    )
    .await;
    let (path, report) = read_history(result, &output);
    assert_eq!(
        report["termination"],
        json!({"sample_index": 2, "reason": "pid_reused"})
    );
    assert_eq!(report["process"], json!({"pid": 42, "start_time_ticks": 7}));
    assert_eq!(report["status"], "stopped");
    assert_eq!(report["recording_seconds"], 10);
    let saved = process_io::history::Report::open(&path).unwrap();
    let observations: Vec<_> = saved.buckets.iter().flatten().collect();
    assert_eq!(observations.len(), 1);
    let sample = observations[0];
    assert_eq!(sample.interval_seconds, 5.0);
    assert_eq!(sample.read_bytes_per_second, Some(1024));
    assert_eq!(sample.write_bytes_per_second, Some(2048));
}

#[tokio::test]
async fn storage_retains_rates_and_resumes_sampling_after_a_stalled_probe() {
    let (result, output) = record(
        "ssh-process-storage-record",
        20,
        &[
            ("storage", STORAGE_BEFORE),
            ("storage", STORAGE_AFTER),
            ("storage", STALLED),
            ("storage", STORAGE_RESUMED),
            ("storage", STORAGE_FINAL),
        ],
    )
    .await;
    let (path, report) = read_history(result, &output);
    assert!(report["termination"].is_null());
    let saved = process_io::history::Report::open(&path).unwrap();
    let last = saved.buckets.last_chunk::<5>().unwrap();
    assert!(last[0].is_none() && last[2].is_none() && last[3].is_none());
    for sample in [last[1].as_ref().unwrap(), last[4].as_ref().unwrap()] {
        assert_eq!(sample.interval_seconds, 5.0);
        assert_eq!(sample.read_bytes_per_second, Some(1024));
        assert_eq!(sample.write_bytes_per_second, Some(2048));
    }
}

#[tokio::test]
async fn descriptors_retain_a_count_only_snapshot_when_final_details_lose_identity() {
    let (result, output) = record(
        "ssh-descriptor-record",
        5,
        &[
            ("descriptor-count", DESCRIPTOR_COUNT),
            ("descriptor-details", REUSED),
        ],
    )
    .await;
    let (path, report) = read_history(result, &output);
    assert_eq!(report["process"], json!({"pid": 42, "start_time_ticks": 7}));
    let current = &report["current"];
    let history = &current["descriptor_history"];
    assert_eq!(
        history["termination"],
        json!({"sample_index": 1, "reason": "pid_reused"})
    );
    assert_eq!(current["boot_id"], BOOT);
    assert_eq!(history["boot_id"], BOOT);
    assert_eq!(current["handles"], json!([]));
    assert_eq!(current["descriptor_limit_reached"], true);
    assert_eq!(current["descriptor_usage"]["count"], 3);
    assert_eq!(
        history["buckets"][HISTORY_SLOTS - 1]["sampled_at"],
        current["sampled_at"]
    );
    let saved = process_handles::saved::Report::open(&path).unwrap();
    let history = saved.current.descriptor_history.unwrap();
    assert_eq!(
        history
            .complete_counts()
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
        [3]
    );
}

#[tokio::test]
async fn descriptors_keep_the_last_count_when_final_details_time_out() {
    let (result, output) = record(
        "ssh-descriptor-record",
        5,
        &[
            ("descriptor-count", DESCRIPTOR_COUNT),
            ("descriptor-details", STALLED),
        ],
    )
    .await;
    let (path, report) = read_history(result, &output);
    let current = &report["current"];
    let history = &current["descriptor_history"];
    assert!(history["termination"].is_null());
    assert_eq!(current["handles"], json!([]));
    assert_eq!(current["descriptor_usage"]["count"], 3);
    assert_eq!(
        history["buckets"][HISTORY_SLOTS - 1]["sampled_at"],
        current["sampled_at"]
    );
    process_handles::saved::Report::open(&path).unwrap();
}

#[tokio::test]
async fn a_generic_error_after_a_memory_baseline_does_not_publish_evidence() {
    let (result, output) = record(
        "ssh-process-memory-record",
        5,
        &[("memory", MEMORY), ("memory", GENERIC)],
    )
    .await;
    let error = result.unwrap_err();
    assert!(
        format!("{error:#}").contains("no longer visible"),
        "{error:#}"
    );
    assert!(!output.path().join("history.json").exists());
}
