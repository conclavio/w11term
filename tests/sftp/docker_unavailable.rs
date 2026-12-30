use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "distinguishes Docker inventory failures from a successful empty list and retries"]
async fn native_ssh_health_docker_inventory_recovers_after_unavailable() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_server(false).await else {
        unreachable!()
    };
    let root = remote.path();
    capture_process_fixture(root);
    write_docker_inventory(root);
    fs::write(root.join("docker-mode"), "list-missing").unwrap();
    fs::write(root.join("docker-trace"), []).unwrap();
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("fixture-root"), root.to_str().unwrap()).unwrap();
    drive_mixed_gui("ssh-docker-unavailable-ui.ps1", &ssh, state.path());

    // One initial list and five explicit retries, with no background probes.
    let trace = fs::read_to_string(root.join("docker-trace")).unwrap();
    assert_eq!(trace.lines().count(), 6, "{trace}");
    assert!(
        trace
            .lines()
            .all(|line| line.contains("docker container ls ")),
        "{trace}"
    );
    server.abort();
}
