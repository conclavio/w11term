use super::install_panic_hook;
use std::{
    env, fs, io,
    os::windows::process::CommandExt,
    panic,
    path::{Path, PathBuf},
    process::{self, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE,
    System::{
        Console::{STD_ERROR_HANDLE, SetStdHandle},
        Threading::CREATE_NO_WINDOW,
    },
};

const CHILD_TEST: &str = "startup::panic_log_tests::detached_panic_child";
const CHILD_MODE: &str = "W11TERM_TEST_PANIC_LOG_MODE";
const CHILD_DIRECTORY: &str = "W11TERM_TEST_PANIC_LOG_DIRECTORY";
const EXIT_CODE: i32 = 87;
const WORKER: &str = "panic fixture worker";
const CAUGHT_PAYLOAD: &str = "detached caught fixture\nliteral \\n";
const EXIT_PAYLOAD: &str = "detached exit fixture";

#[test]
#[ignore = "started by the detached panic log test"]
fn detached_panic_child() {
    let Ok(mode) = env::var(CHILD_MODE) else {
        return;
    };
    let directory = PathBuf::from(env::var_os(CHILD_DIRECTORY).expect("panic fixture directory"));
    unsafe { SetStdHandle(STD_ERROR_HANDLE, HANDLE::default()) }.unwrap();

    if mode == "exit" {
        panic::set_hook(Box::new(|_| process::exit(EXIT_CODE)));
        install_panic_hook(&directory);
        panic!("{EXIT_PAYLOAD}");
    }

    assert_eq!(mode, "caught");
    install_panic_hook(&directory);
    thread::Builder::new()
        .name(WORKER.into())
        .spawn(|| {
            assert!(panic::catch_unwind(|| panic!("{CAUGHT_PAYLOAD}")).is_err());
            assert!(panic::catch_unwind(|| panic::panic_any(17_u8)).is_err());
        })
        .unwrap()
        .join()
        .unwrap();
}

fn run_child(directory: &Path, mode: &str) -> ExitStatus {
    let mut child = Command::new(env::current_exe().unwrap())
        .args(["--ignored", "--exact", CHILD_TEST, "--nocapture"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .env(CHILD_MODE, mode)
        .env(CHILD_DIRECTORY, directory)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) => return status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Ok(None) => break io::Error::from(io::ErrorKind::TimedOut),
            Err(error) => break error,
        }
    };
    if child.kill().is_ok() {
        let _ = child.wait();
    }
    panic!("waiting for the {mode} panic fixture: {error}");
}

fn read_log(directory: &Path) -> String {
    let log = fs::read_to_string(directory.join("panic.log")).expect("persisted panic.log");
    assert!(log.contains(env!("CARGO_PKG_VERSION")), "{log}");
    let location = regex::Regex::new(r#"panic_log_tests\.rs"?:[0-9]+:[0-9]+"#).unwrap();
    assert!(location.is_match(&log), "{log}");
    log
}

#[test]
fn detached_panic_hook_persists_before_unwind_or_chained_exit() {
    let caught = tempfile::tempdir().unwrap();
    let status = run_child(caught.path(), "caught");
    assert!(status.success(), "caught panic fixture: {status}");
    let log = read_log(caught.path());
    assert!(log.contains(WORKER), "{log}");
    assert!(
        log.contains(r"detached caught fixture\nliteral \\n"),
        "{log}"
    );
    assert!(!log.contains(CAUGHT_PAYLOAD), "{log}");
    assert!(log.contains("non-string panic payload"), "{log}");

    let exiting = tempfile::tempdir().unwrap();
    let status = run_child(exiting.path(), "exit");
    assert_eq!(status.code(), Some(EXIT_CODE));
    let log = read_log(exiting.path());
    assert!(log.contains(EXIT_PAYLOAD), "{log}");
}
