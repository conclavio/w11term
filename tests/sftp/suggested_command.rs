use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "reviews a suggested line on one fresh SSH prompt and checks exact delivery"]
async fn native_suggested_command_requires_approval_and_does_not_press_enter() {
    let (Source::Ssh(ssh), remote, _, server) = fixture_connections(false, 1).await else {
        unreachable!()
    };
    let state = tempfile::tempdir().unwrap();
    let dir = state.path();
    fs::write(dir.join("peer"), remote.path().to_str().unwrap()).unwrap();
    fs::write(
        remote.path().join("copy-history.vt"),
        concat!(
            "\x1b[?2004h\x1b]133;A\x07$ \x1b]133;B\x07report\r\n\x1b]133;C\x07",
            "sample data\r\n\x1b]133;D;0\x07\x1b]133;A\x07check-one$ \x1b]133;B\x07",
        ),
    )
    .unwrap();
    fs::write(remote.path().join("hold-shell-output"), []).unwrap();
    fs::write(
        remote.path().join("deferred-output.vt"),
        "\r\n\x1b]133;A\x07check-two$ \x1b]133;B\x07",
    )
    .unwrap();
    let wire = remote.path().join("keyboard-input.bin");
    // The keyboard fixture normally prints an extra line on every PTY resize.
    // Keep the OSC 133 input position intact while switching tabs.
    fs::write(remote.path().join("quiet-resize"), []).unwrap();
    fs::write(&wire, []).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        dir.join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();
    let service = std::thread::spawn(move || {
        let (mut client, _) = listener.accept().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (method, _, body) = receive(&mut client);
        assert_eq!(method, "POST /api/v1/chat/completions HTTP/1.1");
        let request: Value = serde_json::from_slice(&body).unwrap();
        assert!(
            request["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("sample data")
        );
        assert!(request.get("tools").is_none());
        let reply=json!({"choices":[{"message":{"content":"~~~text\nlog data\n~~~\n\n~~~bash\nuptime\n~~~\n\n~~~sh\none\ntwo\n~~~"}}]}).to_string();
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
    });
    drive_mixed_gui("suggested-command-ui.ps1", &ssh, dir);
    service.join().unwrap();
    assert_eq!(fs::read(&wire).unwrap(), b"\x1b[200~whoami\x1b[201~");
    server.abort();
}
