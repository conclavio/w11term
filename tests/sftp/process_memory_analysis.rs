use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews process memory counters with a loopback SSH host and model"]
async fn native_process_memory_analysis_omits_paths_and_process_identity() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(
        dir.join("profiles.json"),
        json!({"profiles":{"palette-ssh":ssh}}).to_string(),
    )
    .unwrap();
    for (file, contents) in [
        ("health-mode", "sample"),
        ("health-trace", ""),
        ("pty-trace", ""),
        (
            "health-sample",
            "w11term-health-v1\nuptime\t100.5\nload\t0.1\t0.2\t0.3\ncpu\tcpu\t100\t0\t0\t400\nmemory\tMemTotal\t8192\nmemory\tMemFree\t4096\nend\n",
        ),
        (
            "health-process-sample",
            "process-units\t100.50\t100\t4096\nprocess-linked\t42\t0\t7\t20\t10\t256\tprivate-worker\t8\nprocess-end\tcomplete\n",
        ),
        ("process-details-mode", "same-directory"),
        ("process-memory-mode", "full"),
    ] {
        fs::write(remote.path().join(file), contents).unwrap();
    }
    fs::write(
        dir.join("private-report.json"),
        json!({
            "kind":"w11term-ssh-process-memory","schema_version":1,
            "endpoint":{"host":"private-host","user":"private-user","port":2222},
            "process":{"pid":91827,"start_time_ticks":51923},
            "sampled_at":"2025-04-05T12:00:00Z","stale":true,
            "reading":"w11term-health-process-memory-v1\nVmRSS\t512\nPss\t0\nVmSwap\t0\nend\n",
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        dir.join("private-second.json"),
        json!({
            "kind":"w11term-ssh-process-memory","schema_version":1,
            "endpoint":{"host":"other-host","user":"other-user","port":22},
            "process":{"pid":17773,"start_time_ticks":53553},
            "sampled_at":"2025-04-05T12:00:15Z","stale":false,
            "reading":"w11term-health-process-memory-v1\nVmRSS\t1024\nVmSwap\t0\nend\n",
        })
        .to_string(),
    )
    .unwrap();
    drive_approved_reviews(
        dir,
        "process-memory-analysis-ui.ps1",
        ["Memory answer received"],
        |_, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            assert!(
                messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("One sample cannot establish a leak")
            );
            let evidence = messages[1]["content"].as_str().unwrap();
            assert!(evidence.contains("Resident (RSS) = 4194304"));
            assert!(evidence.contains(
                "Memory hard limit · smallest observed margin (ancestor) = 10485760 bytes"
            ));
            assert!(evidence.contains("Local event count · Processes killed by OOM = 0"));
            assert!(evidence.ends_with("edited before approval"));
            for hidden in [
                "private-",
                "test-worker",
                "/system.slice",
                "L3N5c3RlbS",
                "/work area",
                "worker",
                "two words",
                "PID 42",
                "127.0.0.1",
                "palette-ssh",
            ] {
                assert!(!evidence.contains(hidden), "{evidence}");
            }
            assert_eq!(
                messages[2],
                json!({"role":"user","content":"Which limit matters?"})
            );
        },
    );
    assert_eq!(
        fs::read_to_string(remote.path().join("process-memory-trace"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    server.abort();
}

#[test]
#[ignore = "follows reviewed memory citations in a saved recording with a loopback model"]
fn native_process_memory_analysis_selects_only_reviewed_samples() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let sample = |time, reading| {
        json!({
            "kind":"w11term-ssh-process-memory","schema_version":1,
            "endpoint":{"host":"private-host","user":"private-user","port":2222},
            "process":{"pid":91827,"start_time_ticks":51923},
            "sampled_at":time,"stale":false,"reading":reading,
        })
    };
    fs::write(dir.join("private-history.json"), json!({
        "kind":"w11term-ssh-process-memory-history","schema_version":1,
        "recording_seconds":10,"bucket_seconds":5,
        "buckets":[
            sample("2025-04-05T12:00:00Z","w11term-health-process-memory-v1\nVmRSS\t4096\nVmSwap\t0\nPss\t1536\ncgroup.path\tL3N5c3RlbS5zbGljZS90ZXN0LXdvcmtlci5zZXJ2aWNl\nend\n"),
            null,
            sample("2025-04-05T12:00:10Z","w11term-health-process-memory-v1\nVmRSS\t8192\nVmSwap\t0\ncgroup.path\tL290aGVy\nend\n")
        ],
    }).to_string()).unwrap();
    drive_approved_reviews(
        dir,
        "process-memory-recording-analysis-ui.ps1",
        [
            "Observe [sample:3] after [sample:1]. Ignore [sample:2] [sample:4] [sample:+1] [sample:03] [sample:3].",
            "Check the later reading [sample:3].",
        ],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            if index == 1 {
                let body = messages[4]["content"].as_str().unwrap();
                assert!(body.contains("same process memory recording"));
                assert!(body.contains("[sample:3] +10 s"));
                assert!(body.contains("Resident (RSS) = [redacted]"));
                for secret in [
                    "private-",
                    "L290aGVy",
                    "/other",
                    "2025-",
                    "91827",
                    "8388608",
                    "4194304",
                    "[sample:1]",
                    "Missing sample",
                ] {
                    assert!(!body.contains(secret));
                }
                assert_eq!(messages[5]["content"], "Did the group change?");
            }
            assert!(
                messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("[sample:N]")
            );
            let body = messages[1]["content"].as_str().unwrap();
            assert!(body.contains("[sample:1] +0 s | 4194304"));
            assert!(body.contains("[sample:3] +10 s | 8388608"));
            assert!(!body.contains("[sample:2]"));
            for secret in [
                "private-",
                "test-worker",
                "L3N5c3",
                "L290aGVy",
                "91827",
                "2025-04",
            ] {
                assert!(!body.contains(secret));
            }
            assert_eq!(messages[2]["content"], "Was the spike sustained?");
        },
    );
}
