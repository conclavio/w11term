use super::*;
use std::sync::mpsc;

#[test]
#[ignore = "checks provider defaults and a missing OpenAI key across native GUI restarts"]
fn native_openai_startup_requires_an_explicit_default_and_recovers_from_missing_credentials() {
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("profiles.json"), br#"{"profiles":{}}"#).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    fs::write(
        state.path().join("port"),
        listener.local_addr().unwrap().port().to_string(),
    )
    .unwrap();

    // Both endpoints point here. Check throughout the restarts so a request
    // from an earlier process cannot disappear when that process closes.
    listener.set_nonblocking(true).unwrap();
    let (running, finished) = mpsc::channel::<()>();
    let monitor = std::thread::spawn(move || {
        loop {
            let done = finished.recv_timeout(Duration::from_millis(25))
                != Err(mpsc::RecvTimeoutError::Timeout);
            assert_eq!(
                listener
                    .accept()
                    .expect_err("unexpected provider contact")
                    .kind(),
                std::io::ErrorKind::WouldBlock
            );
            if done {
                break;
            }
        }
    });
    super::super::drive_gui("openai-startup-ui.ps1", state.path());
    drop(running);
    monitor.join().unwrap();
}
