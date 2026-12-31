use super::*;

fn shared_usage_fixture(root: &Path) -> (String, String) {
    capture_process_fixture(root);
    let (id, sibling) = write_docker_inventory(root);
    for (name, value) in [
        ("pty-trace", ""),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("docker-inspect-mode", "ok"),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    fs::write(
        root.join("docker-inspect"),
        json!({
            "id": id, "name": "/web", "status": "running", "image": "nginx:latest",
            "mounts": [], "networks": []
        })
        .to_string(),
    )
    .unwrap();
    (id, sibling)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps live and paused Docker comparisons and the selected container on sibling shells"]
async fn native_ssh_health_docker_ranking_survives_shared_shells() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let (id, sibling) = shared_usage_fixture(root);
    fs::write(root.join("docker-ranking-mode"), "ok").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-ranking-ui.ps1", &ssh, state.path());
    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(ptys.lines().count(), 3);
    let trace = fs::read_to_string(root.join("docker-trace")).unwrap();
    assert_eq!(trace.matches("docker container ls ").count(), 3, "{trace}");
    assert_eq!(
        trace.matches("docker container inspect ").count(),
        1,
        "{trace}"
    );
    let ranking = fs::read_to_string(root.join("docker-ranking-trace")).unwrap();
    assert!(ranking.lines().count() >= 4, "{ranking}");
    for line in ranking.lines() {
        assert!(
            line.ends_with(&format!(" {id} {sibling}"))
                || line.ends_with(&format!(" {sibling} {id}")),
            "{ranking}"
        );
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps live and paused container usage readings only on the same authenticated SSH connection"]
async fn native_ssh_health_container_usage_survives_shared_shells() {
    let accepted = Arc::new(AtomicUsize::new(0));
    let (Source::Ssh(ssh), remote, _, server) =
        fixture_counting_accepts(false, 2, accepted.clone()).await
    else {
        unreachable!()
    };
    let root = remote.path();
    let (id, _) = shared_usage_fixture(root);
    fs::write(root.join("docker-usage-mode"), "multicore").unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui(
        "ssh-health-shared-container-usage-ui.ps1",
        &ssh,
        state.path(),
    );

    assert_eq!(accepted.load(Ordering::Relaxed), 2);
    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(ptys.lines().count(), 3);
    let trace = fs::read_to_string(root.join("docker-trace")).unwrap();
    // List on entry, Back and the new login. Inspect twice and refresh once.
    assert_eq!(trace.matches("docker container ls ").count(), 3, "{trace}");
    assert_eq!(
        trace.matches("docker container inspect ").count(),
        3,
        "{trace}"
    );
    for row in trace
        .lines()
        .filter(|row| row.contains("docker container stats "))
    {
        assert!(row.ends_with(&format!(" -- {id}")), "{trace}");
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "keeps combined Compose follow channels and filters on a sibling SSH shell"]
async fn native_ssh_health_compose_logs_follow_shared_shells() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    let (gateway, worker) = write_docker_inventory(root);
    for (name, value) in [
        ("pty-trace", ""),
        ("docker-mode", "ok"),
        ("docker-trace", ""),
        ("docker-peer-id", worker.as_str()),
        ("docker-compose-logs-mode", "ok"),
        ("docker-compose-logs-trace", ""),
        ("docker-compose-follow-mode", "ok"),
        ("docker-compose-follow-output", ""),
        ("live-log-trace", ""),
        ("log-history-mode", "docker-windows"),
        ("log-history-trace", ""),
        (
            "log-history-docker-0-stdout",
            concat!(
                "2026-07-01T00:02:00.000000001Z worker before\n",
                "2026-07-01T00:02:00.000000002Z worker details\n",
                "2026-07-01T00:02:00.000000003Z worker after\n",
            ),
        ),
        ("log-history-docker-0-stderr", ""),
        (
            "log-history-docker-1-stdout",
            "2026-07-01T00:04:02.000000004Z gateway details\n",
        ),
        ("log-history-docker-1-stderr", ""),
    ] {
        fs::write(root.join(name), value).unwrap();
    }
    // The two IDs share a 63-character prefix. Accept only the original
    // replica and the exact five-minute window around the selected entry.
    let windows = [
        format!(
            "LC_ALL=C docker container logs --timestamps --since=2026-06-30T23:59:30Z --until=2026-07-01T00:04:29.999999999Z -- {worker}"
        ),
        format!(
            "LC_ALL=C docker container logs --timestamps --since=2026-07-01T00:01:32Z --until=2026-07-01T00:06:31.999999999Z -- {gateway}"
        ),
    ];
    fs::write(root.join("log-history-docker-windows"), windows.join("\n")).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-health-shared-compose-ui.ps1", &ssh, state.path());

    let ptys = fs::read_to_string(root.join("pty-trace")).unwrap();
    assert_eq!(ptys.lines().count(), 2, "{ptys}");
    // Inventory loads on entry and Back. Switching shells must not refetch logs.
    let lists = fs::read_to_string(root.join("docker-trace")).unwrap();
    assert_eq!(lists.lines().count(), 2, "{lists}");
    let recent = fs::read_to_string(root.join("docker-compose-logs-trace")).unwrap();
    assert_eq!(recent.lines().count(), 2, "{recent}");
    let history = fs::read_to_string(root.join("log-history-trace")).unwrap();
    let requests: Vec<_> = history
        .lines()
        .map(|line| {
            let (channel, command) = line.split_once(' ').unwrap();
            assert!(!ptys.lines().any(|pty| pty == channel));
            command
        })
        .collect();
    assert_eq!(requests, windows);
    let live = fs::read_to_string(root.join("live-log-trace")).unwrap();
    let mut channels = HashSet::new();
    let mut sources = Vec::new();
    for entry in live
        .lines()
        .filter_map(|s| s.strip_prefix("project-follow "))
    {
        let (channel, id) = entry.split_once(' ').unwrap();
        assert!(!ptys.lines().any(|pty| pty == channel));
        assert!(channels.insert(channel), "{live}");
        assert!(live.lines().any(|line| line == format!("term {channel}")));
        assert!(live.lines().any(|line| line == format!("close {channel}")));
        sources.push(id);
    }
    sources.sort_unstable();
    assert_eq!(sources, [gateway.as_str(), worker.as_str()], "{live}");
    server.abort();
}
