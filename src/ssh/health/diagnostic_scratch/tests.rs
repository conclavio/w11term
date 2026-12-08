use super::{Workspace, lease_nonce, reap, resolve_default_data_dir};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{
            ACCESS_ALLOWED_ACE, ACE_HEADER,
            Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
            DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl, INHERITED_ACE,
            PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
        },
        Storage::FileSystem::{FILE_ALL_ACCESS, FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL},
        System::{SystemServices::ACCESS_ALLOWED_ACE_TYPE, Threading::CREATE_NO_WINDOW},
    },
    core::PWSTR,
};

const CHILD_TEST: &str = "ssh::health::diagnostic_scratch::tests::live_scratch_fixture";
const CHILD_DIRECTORY: &str = "W11TERM_TEST_DIAGNOSTIC_SCRATCH_FIXTURE";

struct FixtureChild(Child);

impl Drop for FixtureChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "subprocess of the diagnostic scratch recovery test"]
fn live_scratch_fixture() -> Result<()> {
    let Some(directory) = env::var_os(CHILD_DIRECTORY).map(PathBuf::from) else {
        return Ok(());
    };
    let workspace = Workspace::new(&directory.join("data"))?;
    let capture = workspace.path.join("capture");
    fs::create_dir(&capture)?;
    fs::write(capture.join("before.txt"), b"synthetic journal")?;
    fs::write(workspace.path.join("sort-run"), b"synthetic sort rows")?;
    let name = workspace.path.file_name().unwrap().to_str().unwrap();
    fs::write(directory.join("ready.tmp"), name)?;
    fs::rename(directory.join("ready.tmp"), directory.join("ready"))?;

    // An unexpected parent exit also closes the pipe and releases our lease.
    std::io::stdin().read_exact(&mut [0])?;
    drop(workspace);
    Ok(())
}

fn wait_for_run(child: &mut Child, fixture: &Path) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let ready = fixture.join("ready");
    while !ready.try_exists()? {
        if let Some(status) = child.try_wait()? {
            anyhow::bail!("Scratch fixture exited before creating its files: {status}");
        }
        ensure!(
            Instant::now() < deadline,
            "Timed out waiting for scratch fixture"
        );
        thread::sleep(Duration::from_millis(20));
    }
    Ok(fs::read_to_string(ready)?)
}

#[test]
fn reclaims_an_interrupted_run_while_preserving_live_and_unrecognized_work() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let data = fixture.path().join("data");
    fs::create_dir(&data)?;
    let active = Workspace::new(&data)?;
    let root = active.path.parent().context("Missing scratch root")?;
    let active_file = active.path.join("active.txt");
    fs::write(&active_file, b"active")?;
    let unrelated = root.join("sibling");
    fs::create_dir(&unrelated)?;
    fs::write(unrelated.join("notes.txt"), b"keep")?;

    let invalid = Workspace::new(&data)?;
    let invalid_run = invalid.path.clone();
    fs::write(invalid_run.join("contents"), b"unrecognized")?;
    drop(invalid);
    let invalid_lease = invalid_run.with_extension("lease");
    fs::write(&invalid_lease, b"invalid marker")?;

    let mut child = FixtureChild(
        Command::new(env::current_exe()?)
            .args(["--exact", CHILD_TEST, "--ignored", "--nocapture"])
            .env(CHILD_DIRECTORY, fixture.path())
            .current_dir(fixture.path())
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .spawn()?,
    );
    let child_run = root.join(wait_for_run(&mut child.0, fixture.path())?);
    assert_eq!(child_run.parent(), Some(root));
    assert_ne!(child_run, active.path);
    let child_lease = child_run.with_extension("lease");
    let collector = Workspace::new(&data)?;
    assert!(child_lease.is_file());
    assert_eq!(
        fs::read(child_run.join("capture/before.txt"))?,
        b"synthetic journal"
    );
    assert_eq!(
        fs::read(child_run.join("sort-run"))?,
        b"synthetic sort rows"
    );

    assert!(child.0.try_wait()?.is_none());
    child.0.kill()?;
    assert!(!child.0.wait()?.success());
    assert!(child_run.is_dir());
    assert!(child_lease.is_file());
    for _ in 0..2 {
        let _next = Workspace::new(&data)?;
        assert!(!child_run.try_exists()?);
        assert!(!child_lease.try_exists()?);
        assert!(collector.path.is_dir());
        assert_eq!(fs::read(&active_file)?, b"active");
        assert_eq!(fs::read(&invalid_lease)?, b"invalid marker");
        assert_eq!(fs::read(invalid_run.join("contents"))?, b"unrecognized");
        assert_eq!(fs::read(unrelated.join("notes.txt"))?, b"keep");
    }
    Ok(())
}

#[test]
fn leaves_an_abandoned_run_with_a_junction_intact() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let data = fixture.path().join("data");
    let outside = fixture.path().join("outside");
    fs::create_dir(&data)?;
    fs::create_dir(&outside)?;
    fs::write(outside.join("saved.txt"), b"outside")?;
    let abandoned = Workspace::new(&data)?;
    let run = abandoned.path.clone();
    fs::write(run.join("capture.txt"), b"preserve whole run")?;
    drop(abandoned);
    let junction = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/j", "link", r"..\..\..\outside"])
        .current_dir(&run)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()?;
    ensure!(
        junction.status.success(),
        "Creating fixture junction: {junction:?}"
    );
    assert_eq!(fs::read(run.join("link/saved.txt"))?, b"outside");

    let _next = Workspace::new(&data)?;
    assert!(run.with_extension("lease").is_file());
    assert_eq!(fs::read(run.join("capture.txt"))?, b"preserve whole run");
    assert_eq!(fs::read(run.join("link/saved.txt"))?, b"outside");
    assert_eq!(fs::read(outside.join("saved.txt"))?, b"outside");
    Ok(())
}

#[test]
fn retries_an_abandoned_run_after_busy_files_are_released() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let data = fixture.path().join("data");
    let abandoned = Workspace::new(&data)?;
    let run = abandoned.path.clone();
    let first = run.join("01.txt");
    let busy = run.join("02.txt");
    fs::write(&first, b"first diagnostic")?;
    fs::write(&busy, b"busy diagnostic")?;
    let reader = fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(&busy)?;
    drop(abandoned);

    let _first_collector = Workspace::new(&data)?;
    assert_eq!(fs::read(&first)?, b"first diagnostic");
    assert_eq!(fs::read(&busy)?, b"busy diagnostic");
    assert!(run.with_extension("lease").is_file());

    drop(reader);
    let _second_collector = Workspace::new(&data)?;
    assert!(!run.try_exists()?);
    assert!(!run.with_extension("lease").try_exists()?);
    Ok(())
}

#[test]
fn a_lease_never_claims_a_replacement_directory_with_the_same_name() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let data = fixture.path().join("data");
    let abandoned = Workspace::new(&data)?;
    let run = abandoned.path.clone();
    fs::write(run.join("capture.txt"), b"original diagnostic")?;
    drop(abandoned);

    let moved = run.with_extension("moved");
    fs::rename(&run, &moved)?;
    fs::create_dir(&run)?;
    fs::write(run.join("capture.txt"), b"different directory")?;
    let _collector = Workspace::new(&data)?;
    assert_eq!(fs::read(run.join("capture.txt"))?, b"different directory");
    assert_eq!(fs::read(moved.join("capture.txt"))?, b"original diagnostic");
    assert!(run.with_extension("lease").is_file());
    Ok(())
}

#[test]
fn resolves_a_local_junction_at_the_default_app_data_boundary() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let actual = fixture.path().join("actual");
    fs::create_dir(&actual)?;
    let junction = Command::new("cmd.exe")
        .args(["/d", "/c", "mklink", "/j", "redirected", "actual"])
        .current_dir(fixture.path())
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()?;
    ensure!(
        junction.status.success(),
        "Creating fixture app data junction: {junction:?}"
    );

    let default_dir = fixture.path().join("redirected/w11term");
    let resolved = resolve_default_data_dir(&default_dir)?;
    assert_eq!(resolved, actual.canonicalize()?.join("w11term"));
    let workspace = Workspace::new(&resolved)?;
    assert!(workspace.path.is_dir());
    assert_eq!(resolve_default_data_dir(&default_dir)?, resolved);
    Ok(())
}

#[test]
fn bounded_recovery_makes_progress_through_a_nested_run() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let data = fixture.path().join("data");
    let live = Workspace::new(&data)?;
    let abandoned = Workspace::new(&data)?;
    let run = abandoned.path.clone();
    let nested = run.join("nested");
    let lease = run.with_extension("lease");
    let marker = lease.file_name().and_then(|name| name.to_str()).unwrap();
    fs::create_dir(&nested)?;
    for index in 0..5 {
        fs::write(nested.join(format!("{index}.txt")), b"scratch data")?;
    }
    drop(abandoned);

    let mut remaining = 2;
    reap(
        &live._root,
        marker,
        lease_nonce(marker).unwrap(),
        &mut remaining,
    )?;
    assert_eq!(remaining, 0);
    assert!(lease.is_file());
    assert_eq!(fs::read_dir(&nested)?.count(), 4);

    let _next = Workspace::new(&data)?;
    assert!(!run.try_exists()?);
    assert!(!lease.try_exists()?);
    assert!(live.path.is_dir());
    Ok(())
}

#[test]
fn scratch_files_inherit_private_windows_permissions() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let workspace = Workspace::new(&fixture.path().join("data"))?;
    let payload = workspace.path.join("log.txt");
    fs::write(&payload, b"private fixture text")?;
    let payload = fs::OpenOptions::new()
        .access_mode(READ_CONTROL.0)
        .open(payload)?;
    let user = crate::control::security::current_user_sid()?;
    let mut allowed = ["S-1-5-18".to_owned(), user];
    allowed.sort();
    assert_eq!(dacl_trustees(&workspace.run, true, false)?, allowed);
    assert_eq!(dacl_trustees(&payload, false, true)?, allowed);
    Ok(())
}

struct LocalAllocation(HLOCAL);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(self.0)) };
    }
}

fn dacl_trustees(file: &fs::File, protected: bool, inherited: bool) -> Result<Vec<String>> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut acl = std::ptr::null_mut();
    unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut acl),
            None,
            Some(&mut descriptor),
        )
        .ok()?;
    }
    // The ACL and its ACEs are borrowed from this descriptor.
    let _descriptor = LocalAllocation(HLOCAL(descriptor.0));
    ensure!(!acl.is_null(), "Expected a discretionary ACL");
    let mut control = 0;
    let mut revision = 0;
    unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)? };
    assert_eq!(control & SE_DACL_PROTECTED.0 != 0, protected);

    let mut trustees = Vec::new();
    for index in 0..u32::from(unsafe { (*acl).AceCount }) {
        let mut raw = std::ptr::null_mut();
        unsafe { GetAce(acl, index, &mut raw)? };
        let header = unsafe { &*raw.cast::<ACE_HEADER>() };
        assert_eq!(u32::from(header.AceType), ACCESS_ALLOWED_ACE_TYPE);
        assert!(usize::from(header.AceSize) >= size_of::<ACCESS_ALLOWED_ACE>());
        let ace = unsafe { &*raw.cast::<ACCESS_ALLOWED_ACE>() };
        assert_eq!(u32::from(header.AceFlags) & INHERITED_ACE.0 != 0, inherited);
        assert_eq!(ace.Mask, FILE_ALL_ACCESS.0);
        let sid = PSID(unsafe { raw.byte_add(std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart)) });
        let mut text = PWSTR::null();
        unsafe { ConvertSidToStringSidW(sid, &mut text)? };
        let _text = LocalAllocation(HLOCAL(text.0.cast()));
        trustees.push(unsafe { text.to_string()? });
    }
    trustees.sort();
    Ok(trustees)
}
