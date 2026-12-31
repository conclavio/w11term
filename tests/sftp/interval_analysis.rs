use super::*;

#[test]
#[ignore = "reviews an offline Health interval and its filtered comparison with a loopback provider"]
fn native_health_interval_review_freezes_only_the_chosen_measurements() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let times = ["2026-01-01T00:07:30Z", "2026-01-01T00:07:40Z"];
    let buckets: Vec<_> = (0..24)
        .map(|i| {
            let sample = match i {
                19 => Some(("2026-01-01T00:07:20Z", 15)),
                20 => Some(("2026-01-01T00:07:25Z", 70)),
                21 => Some((times[0], 0)),
                23 => Some((times[1], 85)),
                _ => None,
            };
            let logical: Vec<_> = (0..10)
                .map(|id| {
                    let percent = match (i, id) {
                        (19, _) => 15,
                        (20, _) => 70,
                        (23, 0) => 2,
                        (23, 1) => 49,
                        (23, _) => 100,
                        _ => 0,
                    };
                    json!({"id":id, "percent":percent})
                })
                .collect();
            json!({
                "seconds_before_latest_interval": (23 - i) * 5,
                "last_sampled_at": sample.map(|(time, _)| time),
                "oom_increase": (i == 20).then(|| json!({
                    "kills":3, "from":"2026-01-01T00:07:19Z", "observed_at":"2026-01-01T00:07:25Z"
                })),
                "peaks": sample.map(|(_, cpu)| json!({
                    "cpu": {"total_percent":cpu, "logical_cpus":logical},
                    "memory": {"ram_used_percent":65},
                    "pressure": {"window_seconds":10, "io_some_percent":if i == 20 {9.75} else {0.0}, "io_full_percent":0.0},
                    "network": {"interfaces":[{
                        "name":"private0", "ifindex":2,
                        "receive_bytes_per_second":1024, "transmit_bytes_per_second":0
                    }, {
                        "name":"private1", "ifindex":3,
                        "receive_bytes_per_second":512, "transmit_bytes_per_second":0
                    }]},
                    "block_io": {"devices":[{
                        "name":"privateA", "device_number":"259:0", "device_sequence":21,
                        "busy_percent":40, "read_bytes_per_second":2048, "write_bytes_per_second":0
                    }, {
                        "name":"privateB", "device_number":"259:1", "device_sequence":22,
                        "busy_percent":10, "read_bytes_per_second":1024, "write_bytes_per_second":0
                    }]}
                }))
            })
        })
        .collect();
    let history = json!({
        "kind":"w11term-ssh-health-history","schema_version":1,
        "endpoint":{"host":"private-machine.test","user":"private-user","port":2345},
        "boot_id":"9bad41f7-3825-4cc5-b7e9-28eba53a1615",
        "sampled_at":times[1], "stale":true,"bucket_seconds":5,"buckets":buckets,
    });
    fs::write(
        dir.join("private-health.json"),
        serde_json::to_vec(&history).unwrap(),
    )
    .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let approval = dir.join("approved");
    let approved_follow_up = dir.join("approved-follow-up");
    let approved_range = dir.join("approved-range");
    let server = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        assert!(approval.is_file(), "Request reached provider before review");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        let task = messages[0]["content"].as_str().unwrap();
        assert!(task.contains("Individual peaks") && task.contains("pinned baseline"));
        assert!(task.contains("On chart") && task.contains("[interval:N]"));
        assert!(task.contains("intermediate spikes"));
        let evidence = messages[1]["content"].as_str().unwrap();
        assert!(
            evidence.contains("CPU 1 · Before 0% · After 49% · Change +49 pp · On chart"),
            "{evidence}"
        );
        assert!(evidence.contains("8 of 10 shown") && !evidence.contains("CPU 0 ·"));
        assert_eq!(evidence.matches(" · On chart").count(), 1);
        assert!(evidence.contains("Latest interval [interval:0]"));
        assert!(evidence.contains("10 s before latest [interval:10]"));
        assert!(!evidence.contains("[interval:15]") && !evidence.contains("[interval:20]"));
        assert!(!evidence.contains("3 observed OOM kills"), "{evidence}");
        assert!(evidence.contains("Change +85 pp") && evidence.contains("Changes only"));
        assert!(evidence.contains("Coverage warning") && evidence.contains("10 s before latest"));
        for hidden in ["private", "RAM used", "Interface", "2026-01", "2345"] {
            assert!(!evidence.contains(hidden), "{evidence}");
        }
        assert_eq!(
            messages[2],
            json!({"role":"user","content":"What else should I measure?"})
        );
        let reply =
            json!({"choices":[{"message":{"content":"Interval comparison received"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        drop(client);

        let (mut client, _) = listener.accept().unwrap();
        assert!(approved_follow_up.is_file(), "Unreviewed follow-up");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let next: Value = serde_json::from_slice(&body).unwrap();
        let turns = next["messages"].as_array().unwrap();
        assert_eq!(turns.len(), 6);
        assert_eq!(&turns[..3], &messages[..]);
        assert_eq!(
            turns[3],
            json!({"role":"assistant","content":"Interval comparison received"})
        );
        let extra = turns[4]["content"].as_str().unwrap();
        assert_eq!(turns[4]["role"], "user");
        for expected in [
            "same SSH Health history",
            "Never match devices by alias",
            "Selected · 20 s before latest [interval:20]",
            "Total CPU · 15%",
            "CPU 1 · 15% · On chart",
            "Interface 1",
        ] {
            assert!(extra.contains(expected), "{extra}");
        }
        for hidden in [
            "private",
            "2026-01",
            "2345",
            "259:1",
            "Sequence 22",
            "Before · Pinned",
            "Total CPU · 85%",
            "3 observed OOM kills",
            "[interval:15]",
        ] {
            assert!(!extra.contains(hidden), "{extra}");
        }
        assert_eq!(
            turns[5],
            json!({"role":"user","content":"How does the earlier sample compare?"})
        );
        let reply =
            json!({"choices":[{"message":{"content":"Earlier interval received [interval:20] [interval:0] [interval:20] [interval:5] [interval:15] [interval:10]"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
        drop(client);

        let (mut client, _) = listener.accept().unwrap();
        assert!(approved_range.is_file(), "Unreviewed range");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let third: Value = serde_json::from_slice(&body).unwrap();
        let conversation = third["messages"].as_array().unwrap();
        assert_eq!(conversation.len(), 9);
        assert_eq!(&conversation[..6], &turns[..]);
        assert_eq!(conversation[6]["role"], "assistant");
        assert_eq!(conversation[7]["role"], "user");
        let range = conversation[7]["content"].as_str().unwrap();
        assert!(range.contains("Plotted range · 4 of 5 sampled"));
        assert!(range.contains("peaks of 10 s averages"));
        assert!(!range.contains("PSI I/O full"));
        let samples = range
            .lines()
            .filter(|line| line.starts_with("Range · ") || line.starts_with("Gap · "))
            .collect::<Vec<_>>();
        assert_eq!(
            samples,
            [
                "Range · 20 s before latest [interval:20] · CPU 15% · CPU 1 15% · PSI I/O some 0.00%",
                "Range · 15 s before latest [interval:15] · CPU 70% · CPU 1 70% · PSI I/O some 9.75% · 3 observed OOM kills",
                "Range · 10 s before latest [interval:10] · CPU 0% · CPU 1 0% · PSI I/O some 0.00%",
                "Gap · 5 s before latest",
                "Range · Latest interval [interval:0] · CPU 85% · CPU 1 49% · PSI I/O some 0.00%",
            ]
        );
        for hidden in [
            "private",
            "2026-01",
            "9bad41f7",
            "2345",
            "RAM",
            "Interface",
            "[interval:5]",
        ] {
            assert!(!range.contains(hidden), "{range}");
        }
        assert_eq!(
            conversation[8],
            json!({"role":"user","content":"What happened between the two readings?"})
        );
        let reply = json!({"choices":[{"message":{"content":"An intermediate peak [interval:15] and missing data [interval:5]"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
    });
    super::super::drive_gui("health-interval-analysis-ui.ps1", dir);
    server.join().unwrap();
}

#[test]
#[ignore = "adds a second saved SSH Health section to a reviewed offline conversation"]
fn native_saved_health_section_follow_up_sends_only_the_reviewed_cpu_attachment() {
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let snapshot = json!({
        "kind":"w11term-ssh-health","schema_version":1,
        "endpoint":{"user":"private-user","host":"private-host","port":2222},
        "sampled_at":"2026-01-01T00:07:40Z","stale":false,"uptime_seconds":100,
        "load_average":{"one_minute":0.5,"five_minutes":0.5,"fifteen_minutes":0.5},
        "cpu":{"total_percent":62,"logical_cpus":[{"id":0,"percent":97},{"id":1,"percent":27}]},
        "memory":{
            "total_bytes":8388608,"available_bytes":6291456,"used_bytes":2097152,
            "free_bytes":6291456,"cache_bytes":0,"buffers_bytes":0,
            "in_use_excluding_cache_bytes":2097152,"swap_total_bytes":0,"swap_free_bytes":0
        },
        "pressure":{"windows_seconds":[10,60,300]},"mounts":[],"processes":{"state":"not_requested"}
    });
    fs::write(dir.join("private-health.json"), snapshot.to_string()).unwrap();
    drive_approved_reviews(
        dir,
        "health-section-analysis-ui.ps1",
        ["Memory received", "Edited CPU received"],
        |index, request| {
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), if index == 0 { 3 } else { 6 });
            let memory = messages[1]["content"].as_str().unwrap();
            assert!(memory.contains("6.0 MiB available of 8.0 MiB"));
            assert!(!memory.contains("CPU 0") && !memory.contains("private-"));
            if index == 1 {
                assert_eq!(
                    messages[3],
                    json!({"role":"assistant","content":"Memory received"})
                );
                let cpu = messages[4]["content"].as_str().unwrap();
                assert_eq!(messages[4]["role"], "user");
                assert!(cpu.contains("CPU 0 at 97% after editing"), "{cpu}");
                for hidden in ["CPU 1", "MiB", "private-", "discarded edit"] {
                    assert!(!cpu.contains(hidden), "{cpu}");
                }
                assert_eq!(messages[5]["content"], "How do these readings relate?");
            }
        },
    );
}
