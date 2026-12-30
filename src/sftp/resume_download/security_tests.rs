use super::{
    ResumeDownload,
    checkpoint_security::{self, CheckpointSecurity},
};
use crate::control::security::current_user_sid;
use anyhow::Result;
use std::{fs, io::Write, os::windows::ffi::OsStrExt};
use windows::{
    Win32::Security::{
        DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SetFileSecurityW,
    },
    core::PCWSTR,
};

#[test]
fn secret_staging_files_are_private_before_the_first_write() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let saved = directory.path().join("credential");
    let policy = CheckpointSecurity::new()?;
    let mut staged = crate::control::security::private_tempfile(directory.path())?;
    policy.verify(staged.as_file())?;
    assert_eq!(staged.as_file().metadata()?.len(), 0);
    staged.write_all(b"test")?;
    drop(staged.persist_noclobber(&saved)?);
    policy.verify(&fs::File::open(&saved)?)?;
    Ok(())
}

#[test]
fn retains_verified_windows_permissions_through_reopen_and_publish() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let destination = directory.path().join("received.bin");
    let digest = "a".repeat(64);
    let policy = CheckpointSecurity::new()?;
    let (checkpoint, mut file) = ResumeDownload::open(&destination, &digest)?;
    policy.verify(&file)?;
    file.write_all(b"contents")?;
    drop(file);
    drop(checkpoint);

    let (checkpoint, file) = ResumeDownload::open(&destination, &digest)?;
    policy.verify(&file)?;
    checkpoint.publish(file, false)?;
    policy.verify(&fs::File::open(&destination)?)?;
    assert_eq!(fs::read(destination)?, b"contents");
    Ok(())
}

#[test]
fn refuses_a_current_user_checkpoint_that_grants_another_sid_write_access() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let destination = directory.path().join("received.bin");
    fs::write(&destination, b"prior download")?;
    let digest = "c".repeat(64);
    let (checkpoint, mut file) = ResumeDownload::open(&destination, &digest)?;
    file.write_all(b"partial data")?;
    let path = checkpoint.path.clone();
    drop(file);
    drop(checkpoint);

    let mut alternate_stream = path.as_os_str().to_owned();
    alternate_stream.push(":Zone.Identifier");
    let original_mark = b"[ZoneTransfer]\r\nZoneId=4\r\n";
    fs::write(&alternate_stream, original_mark)?;
    let user = current_user_sid()?;
    let sddl = format!("D:P(A;;FA;;;SY)(A;;FA;;;{user})(A;;FW;;;S-1-5-21-101-102-103-1001)");
    let descriptor = checkpoint_security::descriptor(&sddl)?;
    let path_wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // Change the ACL on this fixture only, keeping its original owner.
    unsafe {
        SetFileSecurityW(
            PCWSTR(path_wide.as_ptr()),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            descriptor.as_raw(),
        )
        .ok()?
    };

    let error = ResumeDownload::open(&destination, &digest)
        .err()
        .expect("a checkpoint with a foreign write ACE must be rejected");
    let error = format!("{error:#}");
    assert!(error.contains("Unsafe partial download"), "{error}");
    assert!(error.contains(".part"), "{error}");
    assert_eq!(fs::read(path)?, b"partial data");
    assert_eq!(fs::read(alternate_stream)?, original_mark);
    assert_eq!(fs::read(destination)?, b"prior download");
    Ok(())
}
