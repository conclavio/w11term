//! Process leases for local, transient SSH diagnostic files.
use crate::{local_files, windows_dirs};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::{
    Wdk::Storage::FileSystem::{
        FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_IF,
        FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, NTCREATEFILE_CREATE_DISPOSITION,
        NTCREATEFILE_CREATE_OPTIONS,
    },
    Win32::{
        Foundation::{
            HANDLE, RtlNtStatusToDosError, STATUS_NO_SUCH_FILE, STATUS_OBJECT_NAME_NOT_FOUND,
            STATUS_OBJECT_PATH_NOT_FOUND, STATUS_SHARING_VIOLATION,
        },
        Storage::FileSystem::*,
    },
};

#[cfg(test)]
mod tests;

const ROOT: &str = "diagnostic-scratch-v1";
const MAGIC: &[u8] = b"w11term-diagnostic-scratch-v1\n";
const NONCE_BYTES: usize = 32;
const IDENTITY_BYTES: usize = 24;
const MARKER_BYTES: usize = MAGIC.len() + NONCE_BYTES + 2 * IDENTITY_BYTES;
const MAX_ROOT_ENTRIES: usize = 1024;
const MAX_SWEEP_ENTRIES: usize = 4096;
const MAX_RUN_ENTRIES: usize = 1024;
const MAX_DEPTH: usize = 32;
const PIN_SHARING: FILE_SHARE_MODE = FILE_SHARE_MODE(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0);

struct Workspace {
    path: PathBuf,
    _data: File,
    _root: File,
    run: File,
    _lease: File,
    #[cfg(test)]
    _test_data: Option<tempfile::TempDir>,
}

impl Workspace {
    fn new(data: &Path) -> Result<Self> {
        let data_handle =
            open_data_directory(data).context("Opening the local SSH diagnostic data directory")?;
        let root = open_directory(&data_handle, ROOT, FILE_OPEN_IF, false)?
            .context("The local SSH diagnostic scratch root is unavailable")?;
        sweep(&root);

        let nonce = format!("{:032x}", rand::random::<u128>());
        let lease_name = format!("{nonce}.lease");
        let run_name = format!("{nonce}.run");
        let mut lease = open_file(
            &root,
            &lease_name,
            FILE_CREATE,
            FILE_READ_DATA | FILE_WRITE_DATA,
        )?
        .context("Creating the SSH diagnostic scratch lease")?;
        let run = match initialize_run(&root, &run_name, &nonce, &mut lease) {
            Ok(run) => run,
            Err(error) => {
                if let Err(cleanup) = set_delete(&lease) {
                    log::warn!(
                        "Could not remove an incomplete diagnostic scratch lease: {cleanup}"
                    );
                }
                return Err(error);
            }
        };
        Ok(Self {
            path: data.join(ROOT).join(run_name),
            _data: data_handle,
            _root: root,
            run,
            _lease: lease,
            #[cfg(test)]
            _test_data: None,
        })
    }

    fn checked_path(&self) -> Result<PathBuf> {
        let current = local_files::open_directory(&self.path, PIN_SHARING | FILE_SHARE_DELETE)?
            .context("The live SSH diagnostic scratch directory is unavailable")?;
        ensure!(
            identity(&current)? == identity(&self.run)?,
            "The live SSH diagnostic scratch location changed"
        );
        Ok(self.path.clone())
    }
}

fn path() -> Result<PathBuf> {
    static WORKSPACE: Mutex<Option<Workspace>> = Mutex::new(None);
    let mut workspace = WORKSPACE
        .lock()
        .map_err(|_| anyhow::anyhow!("The diagnostic scratch workspace is unavailable"))?;
    if let Some(workspace) = workspace.as_ref() {
        return workspace.checked_path();
    }
    let opened = open_workspace()?;
    let path = opened.checked_path()?;
    *workspace = Some(opened);
    Ok(path)
}

#[cfg(test)]
fn open_workspace() -> Result<Workspace> {
    let data = tempfile::tempdir()?;
    let mut workspace = Workspace::new(data.path())?;
    workspace._test_data = Some(data);
    Ok(workspace)
}

#[cfg(all(not(test), feature = "ui-smoke"))]
fn open_workspace() -> Result<Workspace> {
    Workspace::new(&crate::keys::data_dir()?)
}

#[cfg(all(not(test), not(feature = "ui-smoke")))]
fn open_workspace() -> Result<Workspace> {
    Workspace::new(&resolve_default_data_dir(&crate::keys::default_data_dir()?)?)
}

#[cfg(any(test, not(feature = "ui-smoke")))]
fn resolve_default_data_dir(data: &Path) -> Result<PathBuf> {
    // Windows may redirect its default local app data via a junction. Resolve
    // that boundary once; Workspace still verifies the resulting local volume
    // and opens all scratch descendants without following reparse points.
    match data.canonicalize() {
        Ok(resolved) => Ok(resolved),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = data
                .parent()
                .context("Missing SSH diagnostic data directory parent")?;
            let name = data
                .file_name()
                .context("Missing SSH diagnostic data directory name")?;
            Ok(parent.canonicalize()?.join(name))
        }
        Err(error) => Err(error).context("Resolving the default SSH diagnostic data directory"),
    }
}

pub(super) fn tempdir() -> Result<tempfile::TempDir> {
    tempfile::tempdir_in(path()?).context("Creating a temporary SSH diagnostic directory")
}

pub(super) fn named_tempfile() -> Result<tempfile::NamedTempFile> {
    tempfile::NamedTempFile::new_in(path()?).context("Creating a temporary SSH diagnostic file")
}

fn open_data_directory(path: &Path) -> Result<File> {
    let mut pending = Vec::new();
    let mut candidate = path;
    let mut directory = loop {
        if let Some(directory) = local_files::open_directory(candidate, PIN_SHARING)? {
            break directory;
        }
        pending.push(
            candidate
                .file_name()
                .and_then(|name| name.to_str())
                .context("Invalid local SSH diagnostic data directory name")?,
        );
        candidate = candidate
            .parent()
            .context("Missing local data directory ancestor")?;
    };
    for name in pending.into_iter().rev() {
        directory = open_directory(&directory, name, FILE_OPEN_IF, false)?
            .context("Creating the local SSH diagnostic data directory")?;
    }
    Ok(directory)
}

fn initialize_run(root: &File, name: &str, nonce: &str, lease: &mut File) -> Result<File> {
    let run = open_directory(root, name, FILE_CREATE, true)?
        .context("Creating the local SSH diagnostic scratch directory")?;
    let initialize = (|| -> Result<()> {
        crate::control::security::protect_current_user_directory(&run)?;
        let mut marker = Vec::with_capacity(MARKER_BYTES);
        marker.extend_from_slice(MAGIC);
        marker.extend_from_slice(nonce.as_bytes());
        marker.extend_from_slice(&identity(lease)?);
        marker.extend_from_slice(&identity(&run)?);
        lease.write_all(&marker)?;
        lease.sync_all()?;
        Ok(())
    })();
    if let Err(error) = initialize {
        if let Err(cleanup) = set_delete(&run) {
            log::warn!("Could not remove an incomplete diagnostic scratch directory: {cleanup}");
        }
        return Err(error).context("Initializing the SSH diagnostic scratch run");
    }
    Ok(run)
}

fn identity(file: &File) -> Result<[u8; IDENTITY_BYTES]> {
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )?;
    }
    ensure!(
        info.FileId.Identifier != [0; 16],
        "Missing diagnostic scratch file identity"
    );
    let mut id = [0; IDENTITY_BYTES];
    id[..8].copy_from_slice(&info.VolumeSerialNumber.to_le_bytes());
    id[8..].copy_from_slice(&info.FileId.Identifier);
    Ok(id)
}

fn sweep(root: &File) {
    let mut available = MAX_SWEEP_ENTRIES;
    let mut seen = 0;
    let scan = windows_dirs::names(root, |units| {
        ensure!(
            seen < MAX_ROOT_ENTRIES && available != 0,
            "Reached the SSH diagnostic scratch sweep limit"
        );
        seen += 1;
        let Ok(name) = String::from_utf16(units) else {
            return Ok(());
        };
        let Some(nonce) = lease_nonce(&name) else {
            return Ok(());
        };
        let allowance = available.min(MAX_RUN_ENTRIES);
        let mut remaining = allowance;
        if let Err(error) = reap(root, &name, nonce, &mut remaining) {
            log::debug!("Leaving an unreclaimed SSH diagnostic scratch run: {error:#}");
        }
        available -= allowance - remaining;
        Ok(())
    });
    if let Err(error) = scan {
        log::debug!("SSH diagnostic scratch sweep ended early: {error:#}");
    }
}

fn lease_nonce(name: &str) -> Option<&str> {
    let nonce = name.strip_suffix(".lease")?;
    (nonce.len() == NONCE_BYTES
        && nonce
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')))
    .then_some(nonce)
}

fn reap(root: &File, marker: &str, nonce: &str, remaining: &mut usize) -> Result<()> {
    let mut lease = match open_file(root, marker, FILE_OPEN, FILE_READ_DATA) {
        // An exclusive share violation is an active worker or another sweeper.
        Err(error)
            if error.downcast_ref::<io::Error>().is_some_and(|error| {
                error.raw_os_error()
                    == Some(unsafe { RtlNtStatusToDosError(STATUS_SHARING_VIOLATION) } as i32)
            }) =>
        {
            return Ok(());
        }
        Ok(Some(lease)) => lease,
        Ok(None) => return Ok(()),
        Err(error) => return Err(error),
    };
    let expected = marker_run(&mut lease, nonce)?;
    let run_name = format!("{nonce}.run");
    if let Some(run) = open_directory(root, &run_name, FILE_OPEN, true)? {
        ensure!(
            identity(&run)? == expected,
            "The SSH diagnostic scratch directory identity changed"
        );
        if !Deletion::directory(run, 0, remaining)?.remove()? {
            // The verified batch was removed, but this run still needs its lease.
            return Ok(());
        }
        ensure!(
            open_directory(root, &run_name, FILE_OPEN, true)?.is_none(),
            "The SSH diagnostic scratch directory is still present"
        );
    }
    // The exact claimed lease remains exclusive through verification and deletion.
    set_delete(&lease).context("Removing an abandoned SSH diagnostic scratch lease")
}

fn marker_run(lease: &mut File, nonce: &str) -> Result<[u8; IDENTITY_BYTES]> {
    ensure!(
        lease.metadata()?.len() == MARKER_BYTES as u64,
        "Invalid SSH diagnostic scratch lease size"
    );
    let mut bytes = [0; MARKER_BYTES];
    lease.read_exact(&mut bytes)?;
    let (prefix, identities) = bytes.split_at(MAGIC.len() + NONCE_BYTES);
    let (leased, run) = identities.split_at(IDENTITY_BYTES);
    let mut id = [0; IDENTITY_BYTES];
    id.copy_from_slice(run);
    ensure!(
        prefix.starts_with(MAGIC)
            && &prefix[MAGIC.len()..] == nonce.as_bytes()
            && leased == identity(lease)?
            && id[8..] != [0; 16],
        "Invalid SSH diagnostic scratch lease identity"
    );
    Ok(id)
}

enum Deletion {
    File(File),
    Directory {
        file: File,
        entries: Vec<Deletion>,
        complete: bool,
    },
}

#[derive(Debug)]
struct ScratchBudgetExhausted;

impl std::fmt::Display for ScratchBudgetExhausted {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Reached the diagnostic scratch cleanup batch size")
    }
}

impl std::error::Error for ScratchBudgetExhausted {}

impl Deletion {
    fn directory(file: File, depth: usize, remaining: &mut usize) -> Result<Self> {
        ensure!(
            depth <= MAX_DEPTH,
            "Diagnostic scratch directory is nested too deeply"
        );
        let mut entries = Vec::new();
        let listing = windows_dirs::entries(&file, |entry| {
            if *remaining == 0 {
                return Err(ScratchBudgetExhausted.into());
            }
            *remaining -= 1;
            let name = String::from_utf16(entry.name)?;
            ensure!(
                entry.attributes.0 & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0 == 0,
                "Unexpected reparse point or device in diagnostic scratch"
            );
            let child = if entry.attributes.0 & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                let child = open_directory(&file, &name, FILE_OPEN, true)?
                    .context("Diagnostic scratch directory changed during cleanup")?;
                Self::directory(child, depth + 1, remaining)?
            } else {
                let child = open_file(&file, &name, FILE_OPEN, FILE_ACCESS_RIGHTS(0))?
                    .context("Diagnostic scratch file changed during cleanup")?;
                Self::File(child)
            };
            let incomplete = matches!(
                &child,
                Self::Directory {
                    complete: false,
                    ..
                }
            );
            entries.push(child);
            if incomplete {
                return Err(ScratchBudgetExhausted.into());
            }
            Ok(())
        });
        let complete = match listing {
            Ok(()) => true,
            Err(error) if error.is::<ScratchBudgetExhausted>() => false,
            Err(error) => return Err(error),
        };
        Ok(Self::Directory {
            file,
            entries,
            complete,
        })
    }

    fn remove(self) -> Result<bool> {
        let file = match self {
            Self::File(file) => file,
            Self::Directory {
                file,
                entries,
                complete,
            } => {
                for entry in entries {
                    entry.remove()?;
                }
                if !complete {
                    return Ok(false);
                }
                file
            }
        };
        set_delete(&file).context("Removing an abandoned local diagnostic scratch entry")?;
        Ok(true)
    }
}

fn open_directory(
    parent: &File,
    name: &str,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    deletable: bool,
) -> Result<Option<File>> {
    let mut access = FILE_LIST_DIRECTORY | FILE_TRAVERSE;
    if deletable {
        access |= DELETE;
    }
    if disposition == FILE_CREATE {
        access |= READ_CONTROL | WRITE_DAC;
    }
    let directory = open_entry(
        parent,
        name,
        access,
        PIN_SHARING,
        disposition,
        FILE_DIRECTORY_FILE,
    )?;
    if let Some(directory) = &directory {
        verify(directory, true, deletable)?;
    }
    Ok(directory)
}

fn open_file(
    parent: &File,
    name: &str,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    access: FILE_ACCESS_RIGHTS,
) -> Result<Option<File>> {
    let file = open_entry(
        parent,
        name,
        access | DELETE,
        FILE_SHARE_MODE(0),
        disposition,
        FILE_NON_DIRECTORY_FILE,
    )?;
    if let Some(file) = &file {
        verify(file, false, true)?;
    }
    Ok(file)
}

fn open_entry(
    parent: &File,
    name: &str,
    access: FILE_ACCESS_RIGHTS,
    share: FILE_SHARE_MODE,
    disposition: NTCREATEFILE_CREATE_DISPOSITION,
    kind: NTCREATEFILE_CREATE_OPTIONS,
) -> Result<Option<File>> {
    local_files::validate_component(name, false)?;
    match windows_dirs::open_relative(
        parent,
        name,
        access,
        share,
        disposition,
        kind | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
    ) {
        Ok(file) => Ok(Some(file)),
        Err(STATUS_NO_SUCH_FILE | STATUS_OBJECT_NAME_NOT_FOUND | STATUS_OBJECT_PATH_NOT_FOUND) => {
            Ok(None)
        }
        Err(status) => Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ))
        .context("Opening a local diagnostic scratch entry"),
    }
}

fn verify(file: &File, directory: bool, deletable: bool) -> Result<()> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle, &mut info) }?;
    let attributes = FILE_FLAGS_AND_ATTRIBUTES(info.dwFileAttributes);
    ensure!(
        unsafe { GetFileType(handle) } == FILE_TYPE_DISK
            && attributes.0 & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0 == 0
            && (attributes.0 & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == directory
            && (directory || info.nNumberOfLinks == 1)
            && (!deletable || attributes.0 & FILE_ATTRIBUTE_READONLY.0 == 0),
        "Expected an ordinary diagnostic scratch file or directory"
    );
    Ok(())
}

fn set_delete(file: &File) -> Result<()> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            size_of_val(&disposition) as u32,
        )?;
    }
    Ok(())
}
