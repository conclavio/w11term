use super::*;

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
    ] {
        fs::write(root.join(name), value).unwrap();
    }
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
