//! Bounded OpenSSH trust-store I/O. Run on a blocking worker.
use super::{lookup_name, verify_bytes};
use crate::{keys::credential_files, local_files, windows_dirs};
use anyhow::{Context, Result, ensure};
use russh::keys::{PublicKey, PublicKeyOrCertificate};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{self, Path},
    time::{Duration, Instant},
};
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN_IF, FILE_OPEN_REPARSE_POINT,
        FILE_SYNCHRONOUS_IO_NONALERT,
    },
    Win32::{
        Foundation::{ERROR_SHARING_VIOLATION, HANDLE, NTSTATUS, RtlNtStatusToDosError},
        Storage::FileSystem::*,
    },
};

const MAX_BYTES: u64 = 16 * 1024 * 1024;
const LIMIT: &str = "known_hosts exceeds 16 MiB";

fn contents(file: &File) -> Result<Vec<u8>> {
    ensure!(
        unsafe { GetFileType(HANDLE(file.as_raw_handle())) } == FILE_TYPE_DISK,
        "Expected a regular known_hosts file"
    );
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a regular known_hosts file");
    let size = metadata.len();
    ensure!(size <= MAX_BYTES, LIMIT);
    let mut text = Vec::with_capacity(size as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut text)?;
    ensure!(text.len() as u64 <= MAX_BYTES, LIMIT);
    ensure!(
        text.len() as u64 == size,
        "known_hosts changed while reading"
    );
    Ok(text)
}

// A host group can have multiple first connections at once. Give a short
// exclusive append time to finish without waiting indefinitely on other apps.
fn retry_open(mut open: impl FnMut() -> io::Result<File>) -> io::Result<File> {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        match open() {
            Err(error)
                if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32)
                    && Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(10))
            }
            result => return result,
        }
    }
}

fn store_path(path: &Path) -> Result<std::path::PathBuf> {
    let path = path::absolute(path)?;
    ensure!(
        credential_files::file_namespace(&path),
        "Expected a known_hosts file path"
    );
    Ok(path)
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
    let path = store_path(path)?;
    let file = retry_open(|| {
        File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .security_qos_flags(SECURITY_IDENTIFICATION.0)
            .open(&path)
    });
    match file {
        Ok(file) => contents(&file),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).context("reading known_hosts"),
    }
}

fn win_error(status: NTSTATUS) -> io::Error {
    io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) } as i32)
}

fn name(path: &Path) -> Result<&str> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Invalid known_hosts path component")?;
    local_files::validate_component(name, false)?;
    Ok(name)
}

fn check_object(file: &File, directory: bool) -> Result<()> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle, &mut info)? };
    ensure!(
        unsafe { GetFileType(handle) } == FILE_TYPE_DISK
            && info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0
                == 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == directory
            && (directory || info.nNumberOfLinks == 1),
        "Refusing a linked or non-regular known_hosts path"
    );
    Ok(())
}

fn open_writer(path: &Path, check: &dyn Fn() -> Result<()>) -> Result<File> {
    // Walk one component per open, including creating a missing .ssh folder.
    // Neither an existing link nor a name swap can redirect the next open.
    let path = store_path(path)?;
    let leaf = name(&path)?;
    let mut root = path.parent().context("Missing known_hosts parent")?;
    let mut components = Vec::new();
    while let Some(parent) = root.parent() {
        components.push(name(root)?);
        root = parent;
    }
    ensure!(root.is_absolute(), "Invalid known_hosts root");
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let mut parent = File::options()
        .access_mode((FILE_READ_ATTRIBUTES | FILE_TRAVERSE).0)
        .share_mode(share.0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(root)?;
    check_object(&parent, true)?;
    let flags = FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT;
    for part in components.into_iter().rev() {
        check()?;
        parent = windows_dirs::open_relative(
            &parent,
            part,
            FILE_TRAVERSE,
            share,
            FILE_OPEN_IF,
            FILE_DIRECTORY_FILE | flags,
        )
        .map_err(win_error)?;
        check_object(&parent, true)?;
    }
    let file = retry_open(|| {
        check().map_err(io::Error::other)?;
        windows_dirs::open_relative(
            &parent,
            leaf,
            FILE_READ_DATA | FILE_WRITE_DATA,
            FILE_SHARE_NONE,
            FILE_OPEN_IF,
            FILE_NON_DIRECTORY_FILE | flags,
        )
        .map_err(win_error)
    })?;
    file.try_lock().context("Locking known_hosts")?;
    check_object(&file, false)?;
    Ok(file)
}

pub(in crate::ssh) fn learn(
    path: &Path,
    host: &str,
    port: u16,
    key: PublicKey,
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    crate::options::validate_host_key_alias(host)?;
    // A host certificate or an explicit pin already succeeded or failed
    // verification without a first-trust prompt. Only a bare key can reach here.
    let mut file = open_writer(path, check)?;
    let text = contents(&file)?;
    let public = key.to_openssh()?;
    if verify_bytes(&text, host, port, &PublicKeyOrCertificate::from(key), None)
        .context("host key changed while awaiting confirmation")?
    {
        return Ok(());
    }
    let separator = if text.is_empty() || text.ends_with(b"\n") {
        ""
    } else {
        "\n"
    };
    let line = format!("{separator}{} {public}\n", lookup_name(host, port));
    ensure!(text.len() + line.len() <= MAX_BYTES as usize, LIMIT);
    // Reading the whole locked file left this handle at EOF. Preserve unrelated
    // records and comments byte-for-byte. Never queue an append after timeout.
    check()?;
    file.write_all(line.as_bytes())?;
    file.sync_data()?;
    Ok(())
}
