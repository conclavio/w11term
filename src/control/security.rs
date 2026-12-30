//! Authenticate both ends of the local control pipe, including integrity level.
use anyhow::{Context, Result, ensure};
use std::os::windows::io::AsRawHandle;
use tokio::net::windows::named_pipe::{NamedPipeClient, NamedPipeServer, ServerOptions};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            *,
        },
        System::{
            Pipes::{GetNamedPipeServerProcessId, ImpersonateNamedPipeClient},
            Threading::{
                GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken,
                OpenThreadToken, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    },
    core::{PCWSTR, PWSTR},
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
struct LocalMemory(*mut core::ffi::c_void);
impl Drop for LocalMemory {
    fn drop(&mut self) {
        unsafe {
            LocalFree(Some(HLOCAL(self.0)));
        }
    }
}
struct CoTaskMem(*mut core::ffi::c_void);
impl Drop for CoTaskMem {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Com::CoTaskMemFree(Some(self.0));
        }
    }
}

#[derive(Debug, Clone)]
struct Identity {
    sid: String,
    integrity: u32,
}
pub(crate) const HIGH_INTEGRITY_RID: u32 = 0x3000;

struct PinnedElevatedDir {
    path: std::path::PathBuf,
    // Hold open handles without FILE_SHARE_DELETE so Windows refuses to rename
    // or delete the elevated directory or any ancestor for the process lifetime.
    _handles: Vec<std::fs::File>,
}

static ELEVATED_DIR: std::sync::OnceLock<PinnedElevatedDir> = std::sync::OnceLock::new();

pub fn is_elevated() -> Result<bool> {
    Ok(Identity::current()?.integrity >= HIGH_INTEGRITY_RID)
}

/// Return a verified, kernel-pinned directory under `FOLDERID_ProgramData\w11term\elevated\<sid>`
/// isolated to High-integrity processes. The base directory is resolved through the
/// Windows known-folder API rather than the inherited `ProgramData` environment variable,
/// and every component from the root down is verified for non-reparse identity and kept
/// open without `FILE_SHARE_DELETE` so no ancestor or component can be renamed or swapped
/// with a junction while the process runs.
pub(crate) fn elevated_data_dir() -> Result<std::path::PathBuf> {
    let identity = Identity::current()?;
    ensure!(
        identity.integrity >= HIGH_INTEGRITY_RID,
        "elevated directory requires High integrity"
    );
    if let Some(pinned) = ELEVATED_DIR.get() {
        return Ok(pinned.path.clone());
    }

    let program_data = program_data_dir()?;
    let (root_handle, mut parent_final) = verify_non_reparse_root(&program_data)?;

    let admin_sddl = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)S:(ML;OICI;NWNRNX;;;HI)";
    let user_sddl = format!(
        "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{})S:(ML;OICI;NWNRNX;;;S-1-16-{})",
        identity.sid, identity.integrity
    );

    let mut current = program_data;
    let mut handles = Vec::with_capacity(4);
    handles.push(root_handle);
    for (component, sddl, allow_user_owner) in [
        ("w11term", admin_sddl, false),
        ("elevated", admin_sddl, false),
        (identity.sid.as_str(), user_sddl.as_str(), true),
    ] {
        current = current.join(component);
        let (handle, final_path) = ensure_pinned_elevated_component(
            &current,
            &parent_final,
            component,
            sddl,
            &identity.sid,
            allow_user_owner,
        )?;
        parent_final = final_path;
        handles.push(handle);
    }

    let pinned = ELEVATED_DIR.get_or_init(|| PinnedElevatedDir {
        path: current,
        _handles: handles,
    });
    Ok(pinned.path.clone())
}

fn program_data_dir() -> Result<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramData, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath,
    };
    let raw = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KNOWN_FOLDER_FLAG(0), None) }
        .context("resolving FOLDERID_ProgramData")?;
    ensure!(!raw.0.is_null(), "FOLDERID_ProgramData returned null");
    let _mem = CoTaskMem(raw.0.cast());
    let path = unsafe { raw.to_string()? };
    ensure!(!path.is_empty(), "FOLDERID_ProgramData returned empty path");
    Ok(std::path::PathBuf::from(path))
}

fn volume_path(file: &std::fs::File) -> Result<Vec<u16>> {
    use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, VOLUME_NAME_GUID};
    let mut buf = vec![0u16; 32_768];
    let len = unsafe {
        GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, VOLUME_NAME_GUID)
    } as usize;
    ensure!(len > 0, "GetFinalPathNameByHandleW failed");
    ensure!(len < buf.len(), "Windows path exceeds the supported length");
    buf.truncate(len);
    Ok(buf)
}

fn verify_non_reparse_root(path: &std::path::Path) -> Result<(std::fs::File, Vec<u16>)> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, GetFileInformationByHandle,
    };

    // Open with FILE_TRAVERSE (so NT share-access checks engage) and without
    // FILE_SHARE_DELETE or reparse traversal so this handle pins the root in place.
    let dir = std::fs::OpenOptions::new()
        .access_mode((FILE_TRAVERSE | FILE_READ_ATTRIBUTES).0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .with_context(|| format!("opening elevated base directory {}", path.display()))?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(dir.as_raw_handle()), &mut info)?;
    }
    ensure!(
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0,
        "elevated base directory {} must be a real directory, not a reparse point",
        path.display()
    );
    let final_path = volume_path(&dir)?;
    Ok((dir, final_path))
}

fn ensure_pinned_elevated_component(
    path: &std::path::Path,
    parent_final: &[u16],
    component: &str,
    sddl: &str,
    user_sid: &str,
    allow_user_owner: bool,
) -> Result<(std::fs::File, Vec<u16>)> {
    use windows::Win32::{
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ACCESS_RIGHTS, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, GetFileInformationByHandle,
        },
    };
    create_labeled_directory(path, sddl)?;

    let dir = open_pinned_directory_for_label(path, FILE_ACCESS_RIGHTS(0))?;
    let handle = HANDLE(dir.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(handle, &mut info)?;
    }
    ensure!(
        (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0,
        "elevated directory {} must be a real directory, not a reparse point",
        path.display()
    );

    let actual_final = volume_path(&dir)?;
    let mut expected_final = parent_final.to_vec();
    if expected_final.last() != Some(&u16::from(b'\\')) {
        expected_final.push(u16::from(b'\\'));
    }
    expected_final.extend(component.encode_utf16());
    ensure!(
        unsafe { CompareStringOrdinal(&actual_final, &expected_final, true) } == CSTR_EQUAL,
        "elevated directory {} resolved outside its verified parent",
        path.display()
    );

    // CreateDirectoryW leaves an existing DACL unchanged. Verify the same
    // pinned directory before upgrading labels or creating any descendants.
    verify_elevated_dacl(&dir, allow_user_owner.then_some(user_sid)).with_context(|| {
        format!(
            "checking elevated storage permissions on {}",
            path.display()
        )
    })?;
    ensure_directory_label(&dir, path, user_sid, allow_user_owner, HIGH_INTEGRITY_RID)?;
    Ok((dir, actual_final))
}

fn verify_elevated_dacl(directory: &std::fs::File, user: Option<&str>) -> Result<()> {
    use windows::Win32::{
        Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
        Storage::FileSystem::FILE_ALL_ACCESS,
        System::SystemServices::ACCESS_ALLOWED_ACE_TYPE,
    };
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut acl = std::ptr::null_mut();
    unsafe {
        GetSecurityInfo(
            HANDLE(directory.as_raw_handle()),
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
    let _owned = LocalMemory(descriptor.0);
    let mut control = 0;
    let mut revision = 0;
    unsafe { GetSecurityDescriptorControl(descriptor, &mut control, &mut revision)? };
    ensure!(
        control & SE_DACL_PROTECTED.0 != 0
            && !acl.is_null()
            && unsafe { IsValidAcl(acl).as_bool() },
        "Elevated storage requires a protected DACL"
    );
    let mut expected = vec!["S-1-5-18", "S-1-5-32-544"];
    expected.extend(user);
    let mut granted = std::collections::BTreeSet::new();
    // The descriptor owns the validated ACL and every SID until _owned drops.
    for i in 0..u32::from(unsafe { (*acl).AceCount }) {
        let rule = unsafe { crate::windows_acl::sid_ace(acl, i, ACCESS_ALLOWED_ACE_TYPE) }?;
        ensure!(
            u32::from(rule.flags) == (OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE).0
                && rule.mask == FILE_ALL_ACCESS.0,
            "Unexpected elevated storage access rule"
        );
        let mut sid = PWSTR::null();
        unsafe { ConvertSidToStringSidW(rule.sid, &mut sid)? };
        let _sid = LocalMemory(sid.0.cast());
        let sid = unsafe { sid.to_string()? };
        ensure!(
            expected.contains(&sid.as_str()),
            "Untrusted elevated storage principal"
        );
        granted.insert(sid);
    }
    ensure!(
        expected.iter().all(|sid| granted.contains(*sid)),
        "Missing elevated storage permissions"
    );
    Ok(())
}

fn open_pinned_directory_for_label(
    path: &std::path::Path,
    extra_access: windows::Win32::Storage::FileSystem::FILE_ACCESS_RIGHTS,
) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, READ_CONTROL,
    };
    // FILE_TRAVERSE engages NT sharing checks. Omit FILE_SHARE_DELETE and reparse
    // traversal so the opened directory can be verified and pinned in place.
    std::fs::OpenOptions::new()
        .access_mode((FILE_TRAVERSE | FILE_READ_ATTRIBUTES | READ_CONTROL | extra_access).0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .with_context(|| format!("opening elevated directory {}", path.display()))
}

fn create_labeled_directory(path: &std::path::Path, sddl: &str) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::{Foundation::ERROR_ALREADY_EXISTS, Storage::FileSystem::CreateDirectoryW};
    let descriptor = parse_security_descriptor(sddl)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    if let Err(error) = unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), Some(&attributes)) } {
        ensure!(
            error.code() == ERROR_ALREADY_EXISTS.to_hresult(),
            "creating elevated directory {}: {error}",
            path.display()
        );
    }
    Ok(())
}

fn parse_security_descriptor(sddl: &str) -> Result<LocalMemory> {
    let wide: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide.as_ptr()),
            1,
            &mut descriptor,
            None,
        )?;
    }
    Ok(LocalMemory(descriptor.0))
}

/// Restrict an opened, freshly created directory and its future descendants.
/// The handle must have WRITE_DAC and refer to the checked directory object.
pub(crate) fn protect_current_user_directory(directory: &std::fs::File) -> Result<()> {
    use windows::Win32::Security::Authorization::{SE_FILE_OBJECT, SetSecurityInfo};

    let sid = current_user_sid()?;
    let descriptor = parse_security_descriptor(&format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})"))?;
    let mut present = false.into();
    let mut defaulted = false.into();
    let mut dacl = std::ptr::null_mut();
    unsafe {
        GetSecurityDescriptorDacl(
            PSECURITY_DESCRIPTOR(descriptor.0),
            &mut present,
            &mut dacl,
            &mut defaulted,
        )?;
    }
    ensure!(
        present.as_bool() && !dacl.is_null(),
        "Missing private directory DACL"
    );
    // Updating only the DACL leaves the owner and mandatory integrity label intact.
    unsafe {
        SetSecurityInfo(
            HANDLE(directory.as_raw_handle()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
    }
    .ok()
    .context("Setting the private Windows directory permissions")
}

fn ensure_directory_label(
    dir: &std::fs::File,
    path: &std::path::Path,
    user_sid: &str,
    allow_user_owner: bool,
    minimum_integrity: u32,
) -> Result<()> {
    let mut label = trusted_directory_label(dir, path, user_sid, allow_user_owner)?;
    if let Some(rid) = legacy_directory_integrity(&label, minimum_integrity) {
        upgrade_directory_label(dir, path, rid)
            .with_context(|| format!("updating mandatory label on {}", path.display()))?;
        label = trusted_directory_label(dir, path, user_sid, allow_user_owner)?;
    }
    ensure!(
        hardened_directory_label(&label, minimum_integrity),
        "elevated directory {} requires an inheritable No-Write-Up, No-Read-Up and No-Execute-Up label at integrity {minimum_integrity} or higher ({label})",
        path.display()
    );
    Ok(())
}

fn trusted_directory_label(
    dir: &std::fs::File,
    path: &std::path::Path,
    user_sid: &str,
    allow_user_owner: bool,
) -> Result<String> {
    use windows::Win32::{
        Foundation::ERROR_SUCCESS,
        Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
    };
    let mut owner_sid = PSID::default();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let status = unsafe {
        GetSecurityInfo(
            HANDLE(dir.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION,
            Some(&mut owner_sid),
            None,
            None,
            None,
            Some(&mut sd),
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "reading security descriptor of {}: {status:?}",
        path.display()
    );
    let _sd = LocalMemory(sd.0);

    ensure!(
        !owner_sid.0.is_null() && unsafe { IsValidSid(owner_sid).as_bool() },
        "elevated directory {} has invalid owner SID",
        path.display()
    );
    let owner_text = unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(owner_sid, &mut text)?;
        let _text = LocalMemory(text.0.cast());
        text.to_string()?
    };
    let trusted_owner = owner_text == "S-1-5-18"
        || owner_text == "S-1-5-32-544"
        || (allow_user_owner && owner_text == user_sid);
    ensure!(
        trusted_owner,
        "elevated directory {} has unexpected owner {owner_text}",
        path.display()
    );

    label_sddl_string(sd)
}

fn upgrade_directory_label(
    directory: &std::fs::File,
    path: &std::path::Path,
    rid: u32,
) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::{
        Security::Authorization::{SE_FILE_OBJECT, SetSecurityInfo},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ID_INFO, FileIdInfo,
            GetFileInformationByHandleEx, WRITE_OWNER,
        },
    };
    let descriptor = parse_security_descriptor(&format!("S:(ML;OICI;NWNRNX;;;S-1-16-{rid})"))?;
    let mut present = false.into();
    let mut defaulted = false.into();
    let mut sacl = std::ptr::null_mut();
    unsafe {
        GetSecurityDescriptorSacl(
            PSECURITY_DESCRIPTOR(descriptor.0),
            &mut present,
            &mut sacl,
            &mut defaulted,
        )
    }?;
    ensure!(
        present.as_bool() && !sacl.is_null(),
        "missing replacement label"
    );

    // Obtain WRITE_OWNER while retaining the original pin and matching the exact directory.
    let repair = open_pinned_directory_for_label(path, WRITE_OWNER)
        .context("reopening the pinned directory for a label update")?;
    let identity = |file: &std::fs::File| -> Result<_> {
        let mut id = FILE_ID_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileIdInfo,
                (&raw mut id).cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        }?;
        ensure!(
            id.FileId.Identifier != [0; 16],
            "missing directory identity"
        );
        Ok((id.VolumeSerialNumber, id.FileId.Identifier))
    };
    ensure!(
        identity(directory)? == identity(&repair)?
            && repair.metadata()?.file_attributes()
                & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT).0
                == FILE_ATTRIBUTE_DIRECTORY.0,
        "the pinned directory identity changed during the label update"
    );
    // Windows applies the inheritable label to existing descendants that inherit it.
    // The app-owned directory components carry explicit labels and are checked individually.
    unsafe {
        SetSecurityInfo(
            HANDLE(repair.as_raw_handle()),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            None,
            None,
            None,
            Some(sacl),
        )
        .ok()
    }
    .context("setting the inheritable mandatory label")
}

fn label_sddl_string(sd: PSECURITY_DESCRIPTOR) -> Result<String> {
    use windows::Win32::Security::Authorization::ConvertSecurityDescriptorToStringSecurityDescriptorW;
    let mut text = PWSTR::null();
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            sd,
            1,
            LABEL_SECURITY_INFORMATION,
            &mut text,
            None,
        )?;
    }
    ensure!(!text.0.is_null(), "missing label SDDL string");
    let _text = LocalMemory(text.0.cast());
    Ok(unsafe { text.to_string()? })
}

const NO_WRITE_UP: u32 = 1;
const NO_READ_UP: u32 = 2;
const NO_EXECUTE_UP: u32 = 4;
const LEGACY_LABEL_MASK: u32 = NO_WRITE_UP | NO_READ_UP;
const HARDENED_LABEL_MASK: u32 = LEGACY_LABEL_MASK | NO_EXECUTE_UP;

fn label_mask(rights: &str) -> Option<u32> {
    if let Some(hex) = rights
        .strip_prefix("0x")
        .or_else(|| rights.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16).ok();
    }
    let (pairs, rem) = rights.as_bytes().as_chunks::<2>();
    if !rem.is_empty() {
        return None;
    }
    pairs.iter().try_fold(0, |mask, right| {
        Some(
            mask | match right {
                b"NW" => NO_WRITE_UP,
                b"NR" => NO_READ_UP,
                b"NX" => NO_EXECUTE_UP,
                _ => return None,
            },
        )
    })
}

struct MandatoryLabel<'a> {
    rid: u32,
    mask: u32,
    flags: &'a [[u8; 2]],
}

fn mandatory_label(sddl: &str) -> Option<MandatoryLabel<'_>> {
    let (_, mut slice) = sddl.split_once("S:")?;
    let mut label = None;
    while let Some(start) = slice.find('(') {
        let after = &slice[start + 1..];
        let end = after.find(')')?;
        let ace = &after[..end];
        slice = &after[end + 1..];
        let mut parts = ace.split(';');
        if parts.next() != Some("ML") {
            continue;
        }
        if label.is_some() {
            return None;
        }
        let (flags, remainder) = parts.next()?.as_bytes().as_chunks::<2>();
        if !remainder.is_empty() {
            return None;
        }
        let mask = label_mask(parts.next()?)?;
        if parts.next() != Some("") || parts.next() != Some("") {
            return None;
        }
        let rid = match parts.next()? {
            "LW" => 0x1000,
            "ME" => 0x2000,
            "MP" => 0x2100,
            "HI" => HIGH_INTEGRITY_RID,
            "SI" => 0x4000,
            sid => sid.strip_prefix("S-1-16-")?.parse().ok()?,
        };
        if parts.next().is_some() {
            return None;
        }
        label = Some(MandatoryLabel { rid, mask, flags });
    }
    label
}

fn directory_label(sddl: &str) -> Option<(u32, u32)> {
    let MandatoryLabel { rid, mask, flags } = mandatory_label(sddl)?;
    (flags.contains(b"OI")
        && flags.contains(b"CI")
        && flags
            .iter()
            .all(|flag| matches!(flag, b"OI" | b"CI" | b"ID")))
    .then_some((rid, mask))
}

fn legacy_directory_integrity(sddl: &str, minimum: u32) -> Option<u32> {
    let (rid, mask) = directory_label(sddl)?;
    (rid >= minimum && mask == LEGACY_LABEL_MASK).then_some(rid)
}

fn hardened_directory_label(sddl: &str, minimum: u32) -> bool {
    directory_label(sddl).is_some_and(|(rid, mask)| rid >= minimum && mask == HARDENED_LABEL_MASK)
}

pub(super) fn current_scope() -> Result<(String, u32, u32)> {
    let user = Identity::current()?;
    let mut session = 0;
    unsafe {
        windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(
            std::process::id(),
            &mut session,
        )?;
    }
    Ok((user.sid, user.integrity, session))
}

/// Create the empty staging file with its final protected DACL. Never
/// reopen a pathname to grant access after writing private data.
pub(crate) fn private_tempfile(directory: &std::path::Path) -> Result<tempfile::NamedTempFile> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use windows::Win32::{
        Foundation::{GENERIC_READ, GENERIC_WRITE},
        Storage::FileSystem::{
            CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_SHARE_DELETE,
        },
    };
    let sid = current_user_sid()?;
    let descriptor = parse_security_descriptor(&format!("O:{sid}D:P(A;;FA;;;SY)(A;;FA;;;{sid})"))?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    Ok(tempfile::Builder::new().make_in(directory, |path| {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if wide[..wide.len() - 1].contains(&0) {
            return Err(std::io::ErrorKind::InvalidInput.into());
        }
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_DELETE,
                Some(&attributes),
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(|_| std::io::Error::last_os_error())?;
        Ok(unsafe { std::fs::File::from_raw_handle(handle.0) })
    })?)
}

pub(crate) fn current_user_sid() -> Result<String> {
    Ok(Identity::current()?.sid)
}

impl Identity {
    fn current() -> Result<Self> {
        let mut token = HANDLE::default();
        unsafe {
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        }
        Self::token(&Handle(token))
    }
    fn process(pid: u32) -> Result<Self> {
        let process =
            Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)? });
        let mut token = HANDLE::default();
        unsafe {
            OpenProcessToken(process.0, TOKEN_QUERY, &mut token)?;
        }
        Self::token(&Handle(token))
    }
    fn token(token: &Handle) -> Result<Self> {
        fn information<T>(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> Result<Vec<usize>> {
            let mut length = 0;
            unsafe {
                let _ = GetTokenInformation(token, class, None, 0, &mut length);
            }
            ensure!(
                length as usize >= size_of::<T>(),
                "unable to size token information"
            );
            let mut storage =
                vec![0usize; (length as usize).div_ceil(std::mem::size_of::<usize>())];
            unsafe {
                GetTokenInformation(
                    token,
                    class,
                    Some(storage.as_mut_ptr().cast()),
                    length,
                    &mut length,
                )?;
            }
            ensure!(
                length as usize >= size_of::<T>(),
                "truncated token information"
            );
            Ok(storage)
        }
        let user = information::<TOKEN_USER>(token.0, TokenUser)?;
        let label = information::<TOKEN_MANDATORY_LABEL>(token.0, TokenIntegrityLevel)?;
        // SAFETY: the OS populated aligned buffers for the requested token classes;
        // each embedded SID remains alive until conversion/extraction completes.
        unsafe {
            let user = &*user.as_ptr().cast::<TOKEN_USER>();
            let label = &*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text)?;
            let _text = LocalMemory(text.0.cast());
            let sid = text.to_string()?;
            let count = *GetSidSubAuthorityCount(label.Label.Sid);
            ensure!(count > 0, "invalid integrity SID");
            let integrity = *GetSidSubAuthority(label.Label.Sid, u32::from(count - 1));
            Ok(Self { sid, integrity })
        }
    }
    fn authorize_client(&self, client: &Self) -> Result<()> {
        ensure!(
            client.sid == self.sid || client.sid == "S-1-5-18",
            "control client belongs to another user"
        );
        ensure!(
            client.integrity >= self.integrity,
            "control client has lower integrity than the server"
        );
        Ok(())
    }
}

// No await or dispatch may occur while impersonating. Failure to revert must
// terminate the process, rather than let a worker continue in the wrong context.
struct Impersonation;
impl Drop for Impersonation {
    fn drop(&mut self) {
        if unsafe { RevertToSelf() }.is_err() {
            std::process::abort();
        }
    }
}

pub(super) struct PipeSecurity {
    descriptor: PSECURITY_DESCRIPTOR,
    identity: Identity,
}
// The descriptor and identity are immutable and live through each CreateNamedPipe.
unsafe impl Send for PipeSecurity {}
unsafe impl Sync for PipeSecurity {}
impl PipeSecurity {
    pub(super) fn new() -> Result<Self> {
        let identity = Identity::current()?;
        let sddl: Vec<u16> = format!(
            "D:P(A;;GA;;;SY)(A;;GA;;;{})S:(ML;;NWNR;;;S-1-16-{})",
            identity.sid, identity.integrity
        )
        .encode_utf16()
        .chain(Some(0))
        .collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self {
            descriptor,
            identity,
        })
    }
    pub(super) fn create(&self, name: &str, first: bool) -> Result<NamedPipeServer> {
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor.0,
            bInheritHandle: false.into(),
        };
        // SAFETY: both descriptor and attributes outlive the synchronous create.
        Ok(unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
                )?
        })
    }
    pub(super) fn authorize(&self, pipe: &NamedPipeServer) -> Result<()> {
        // Read at least one request byte before this call so Windows can identify
        // the client. Scope is synchronous and the guard always reverts it.
        unsafe {
            ImpersonateNamedPipeClient(HANDLE(pipe.as_raw_handle()))?;
        }
        let _revert = Impersonation;
        let mut token = HANDLE::default();
        unsafe {
            OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token)?;
        }
        self.identity
            .authorize_client(&Identity::token(&Handle(token))?)
    }
}
impl Drop for PipeSecurity {
    fn drop(&mut self) {
        unsafe {
            LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

pub(super) fn verify_server(pipe: &NamedPipeClient, expected_pid: u32) -> Result<()> {
    let mut actual_pid = 0;
    unsafe {
        GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut actual_pid)?;
    }
    ensure!(
        actual_pid == expected_pid,
        "control pipe server PID differs from discovery record"
    );
    let server = Identity::process(actual_pid).context("unable to verify control server token")?;
    let caller = Identity::current()?;
    ensure!(
        server.sid == caller.sid,
        "control pipe server belongs to another user"
    );
    ensure!(
        server.integrity >= caller.integrity,
        "control pipe server has lower integrity than the client"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::windows::named_pipe::ClientOptions,
    };
    use windows::Win32::{
        Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT},
        Storage::FileSystem::SECURITY_IDENTIFICATION,
        System::SystemServices::{
            SE_GROUP_INTEGRITY, SYSTEM_MANDATORY_LABEL_ACE_TYPE, SYSTEM_MANDATORY_LABEL_NO_READ_UP,
            SYSTEM_MANDATORY_LABEL_NO_WRITE_UP,
        },
    };
    #[test]
    fn policy_rejects_lower_integrity_and_other_users() {
        let id = |sid: &str, integrity| Identity {
            sid: sid.into(),
            integrity,
        };
        let server = id("owner", 12288);
        assert!(server.authorize_client(&id("owner", 8192)).is_err());
        assert!(server.authorize_client(&id("other", 12288)).is_err());
        assert!(server.authorize_client(&id("owner", 12288)).is_ok());
        assert!(server.authorize_client(&id("owner", 16384)).is_ok());
        assert!(server.authorize_client(&id("S-1-5-18", 16384)).is_ok());
    }
    #[tokio::test]
    async fn native_pipe_has_mandatory_policy_and_authenticates_both_ends() {
        let mut security = PipeSecurity::new().unwrap();
        let name = format!("\\\\.\\pipe\\w11term-security-test-{}", std::process::id());
        let mut server = security.create(&name, true).unwrap();
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            let mut sacl = std::ptr::null_mut();
            GetSecurityInfo(
                HANDLE(server.as_raw_handle()),
                SE_KERNEL_OBJECT,
                LABEL_SECURITY_INFORMATION,
                None,
                None,
                None,
                Some(&mut sacl),
                Some(&mut sd),
            )
            .ok()
            .unwrap();
            let _sd = LocalMemory(sd.0);
            assert!(!sacl.is_null());
            let label =
                crate::windows_acl::sid_ace(sacl, 0, SYSTEM_MANDATORY_LABEL_ACE_TYPE).unwrap();
            assert_eq!(
                label.mask,
                SYSTEM_MANDATORY_LABEL_NO_WRITE_UP | SYSTEM_MANDATORY_LABEL_NO_READ_UP
            );
            let sid = label.sid;
            let count = *GetSidSubAuthorityCount(sid);
            assert!(count > 0);
            assert_eq!(
                *GetSidSubAuthority(sid, u32::from(count - 1)),
                security.identity.integrity
            );
        }
        let mut client = ClientOptions::new()
            .security_qos_flags(SECURITY_IDENTIFICATION.0)
            .open(&name)
            .unwrap();
        verify_server(&client, std::process::id()).unwrap();
        assert!(verify_server(&client, std::process::id().wrapping_add(1)).is_err());
        client.write_all(b"x").await.unwrap();
        server.connect().await.unwrap();
        let mut byte = [0];
        server.read_exact(&mut byte).await.unwrap();
        security.authorize(&server).unwrap();
        security.identity.integrity += 1;
        assert!(
            security.authorize(&server).is_err(),
            "authorization failure must also revert impersonation"
        );
        let mut token = HANDLE::default();
        assert!(
            unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) }.is_err(),
            "impersonation must be reverted"
        );
    }

    fn lower_integrity_open_is_denied(server_level: u32, client_level: u32) {
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_SHARE_NONE, OPEN_EXISTING,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _enter = runtime.enter();
        let security = PipeSecurity::new().unwrap();
        assert!(
            security.identity.integrity >= server_level,
            "this native test requires a server token at integrity {server_level}"
        );
        let name = format!(
            "\\\\.\\pipe\\w11term-integrity-test-{}-{client_level}",
            std::process::id()
        );
        let _server = security.create(&name, true).unwrap();
        with_lower_integrity(client_level, move || unsafe {
            let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let result = CreateFileW(
                PCWSTR(name.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(SECURITY_IDENTIFICATION.0 | 0x0010_0000),
                None,
            );
            if let Ok(handle) = result {
                let _handle = Handle(handle);
                panic!("lower-integrity client opened protected pipe");
            }
            assert_eq!(
                result.unwrap_err().code().0 as u32,
                0x80070005,
                "must fail with access denied"
            );
        });
    }

    fn with_lower_integrity(client_level: u32, action: impl FnOnce() + Send + 'static) {
        use windows::Win32::{
            Security::Authorization::ConvertStringSidToSidW, System::Threading::SetThreadToken,
        };
        std::thread::spawn(move || unsafe {
            let mut original = HANDLE::default();
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_QUERY | TOKEN_DUPLICATE,
                &mut original,
            )
            .unwrap();
            let original = Handle(original);
            let mut duplicate = HANDLE::default();
            DuplicateTokenEx(
                original.0,
                TOKEN_QUERY | TOKEN_ADJUST_DEFAULT | TOKEN_IMPERSONATE,
                None,
                SecurityImpersonation,
                TokenImpersonation,
                &mut duplicate,
            )
            .unwrap();
            let duplicate = Handle(duplicate);
            let text: Vec<u16> = format!("S-1-16-{client_level}")
                .encode_utf16()
                .chain(Some(0))
                .collect();
            let mut sid = PSID::default();
            ConvertStringSidToSidW(PCWSTR(text.as_ptr()), &mut sid).unwrap();
            let _sid = LocalMemory(sid.0);
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES {
                    Sid: sid,
                    Attributes: SE_GROUP_INTEGRITY as u32,
                },
            };
            SetTokenInformation(
                duplicate.0,
                TokenIntegrityLevel,
                (&label as *const TOKEN_MANDATORY_LABEL).cast(),
                std::mem::size_of_val(&label) as u32 + GetLengthSid(sid),
            )
            .unwrap();
            SetThreadToken(None, Some(duplicate.0)).unwrap();
            let _revert = Impersonation;
            action();
        })
        .join()
        .unwrap();
    }
    #[test]
    fn elevated_dacl_checks_existing_directories_before_reuse() -> Result<()> {
        use windows::Win32::Storage::FileSystem::FILE_ACCESS_RIGHTS;
        let root = tempfile::tempdir()?;
        let sid = current_user_sid()?;
        let grants = format!("(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FA;;;{sid})");
        for (name, dacl, accepted) in [
            ("valid", format!("D:P{grants}"), true),
            ("inheriting", String::new(), false),
            ("broad", format!("D:P{grants}(A;OICI;FA;;;WD)"), false),
            (
                "wrong-flags",
                format!("D:P{}", grants.replace("OICI", "OI")),
                false,
            ),
            (
                "partial",
                format!("D:P{}", grants.replacen("FA", "FR", 1)),
                false,
            ),
        ] {
            let path = root.path().join(name);
            if dacl.is_empty() {
                std::fs::create_dir(&path)?;
            } else {
                create_labeled_directory(&path, &dacl)?;
            }
            create_labeled_directory(&path, &format!("D:P{grants}"))?;
            let dir = open_pinned_directory_for_label(&path, FILE_ACCESS_RIGHTS(0))?;
            assert_eq!(
                verify_elevated_dacl(&dir, Some(&sid)).is_ok(),
                accepted,
                "{name}"
            );
            if sid != "S-1-5-18" {
                assert!(verify_elevated_dacl(&dir, None).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn mandatory_directory_label_covers_read_write_and_execute_on_descendants() {
        for label in [
            "S:(ML;OICI;NWNRNX;;;HI)",
            "S:AI(ML;OICIID;0x7;;;S-1-16-12288)",
            "S:(ML;CIOI;NXNRNW;;;SI)",
        ] {
            assert!(hardened_directory_label(label, HIGH_INTEGRITY_RID));
            assert_eq!(legacy_directory_integrity(label, HIGH_INTEGRITY_RID), None);
        }
        for label in ["S:(ML;OICI;NWNR;;;HI)", "S:(ML;OICI;0x3;;;S-1-16-12288)"] {
            assert_eq!(
                legacy_directory_integrity(label, HIGH_INTEGRITY_RID),
                Some(HIGH_INTEGRITY_RID)
            );
            assert!(!hardened_directory_label(label, HIGH_INTEGRITY_RID));
        }
        for label in [
            "",
            "S:(ML;OICI;NW;;;HI)",
            "S:(ML;OICI;NWNX;;;HI)",
            "S:(ML;CI;NWNRNX;;;HI)",
            "S:(ML;OICIIO;NWNRNX;;;HI)",
            "S:(ML;OICINP;NWNRNX;;;HI)",
            "S:(ML;OICI;NWNRNX;;;ME)",
            "S:(ML;OICI;NWNRNX;;;HI)(ML;OICI;NWNR;;;ME)",
        ] {
            assert!(!hardened_directory_label(label, HIGH_INTEGRITY_RID));
            assert_eq!(legacy_directory_integrity(label, HIGH_INTEGRITY_RID), None);
        }
    }

    #[test]
    fn native_directory_label_upgrades_existing_files_and_denies_lower_execution() -> Result<()> {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        use windows::Win32::{
            Foundation::ERROR_ACCESS_DENIED,
            Storage::FileSystem::{
                FILE_ACCESS_RIGHTS, FILE_EXECUTE, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE,
                FILE_SHARE_READ, FILE_SHARE_WRITE, READ_CONTROL,
            },
        };
        let identity = Identity::current()?;
        assert!(
            identity.integrity >= 0x2000,
            "requires a normal Windows token"
        );
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("legacy");
        let explicit = root.join("explicit-label");
        let inherited = root.join("inherited");
        let file_path = inherited.join("profiles.json");
        let newer = explicit.join("settings.json");
        let sddl = format!(
            "O:{sid}D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid})S:(ML;OICI;NWNR;;;S-1-16-{rid})",
            sid = identity.sid,
            rid = identity.integrity,
        );
        create_labeled_directory(&root, &sddl)?;
        create_labeled_directory(&explicit, &sddl)?;
        fs::create_dir(&inherited)?;
        fs::write(&file_path, b"saved profiles")?;
        let open = |path: &std::path::Path| {
            fs::OpenOptions::new()
                .access_mode(READ_CONTROL.0)
                .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                .open(path)
        };
        let label = |path: &std::path::Path| {
            trusted_directory_label(&open(path)?, path, &identity.sid, true)
        };
        let root_dir = open_pinned_directory_for_label(&root, FILE_ACCESS_RIGHTS(0))?;
        let explicit_dir = open_pinned_directory_for_label(&explicit, FILE_ACCESS_RIGHTS(0))?;
        assert!(legacy_directory_integrity(&label(&root)?, identity.integrity).is_some());
        assert!(legacy_directory_integrity(&label(&explicit)?, identity.integrity).is_some());
        ensure_directory_label(&root_dir, &root, &identity.sid, true, identity.integrity)?;
        assert!(hardened_directory_label(
            &label(&inherited)?,
            identity.integrity
        ));
        assert!(legacy_directory_integrity(&label(&explicit)?, identity.integrity).is_some());

        for _ in 0..2 {
            ensure_directory_label(
                &explicit_dir,
                &explicit,
                &identity.sid,
                true,
                identity.integrity,
            )?;
        }
        fs::write(&newer, b"settings")?;
        assert_eq!(fs::read(&file_path)?, b"saved profiles");
        assert_eq!(fs::read(&newer)?, b"settings");
        for path in [&file_path, &newer] {
            let sddl = label(path)?;
            let label = mandatory_label(&sddl).context("checking the inherited file label")?;
            assert_eq!(label.rid, identity.integrity);
            assert_eq!(label.mask, HARDENED_LABEL_MASK);
            assert_eq!(label.flags, [*b"ID"]);
        }
        assert!(hardened_directory_label(
            &label(&explicit)?,
            identity.integrity
        ));
        drop(explicit_dir);
        drop(root_dir);

        let lower = if identity.integrity >= HIGH_INTEGRITY_RID {
            0x2000
        } else {
            0x1000
        };
        with_lower_integrity(lower, move || {
            for path in [root, explicit, file_path, newer] {
                let result = fs::OpenOptions::new()
                    .access_mode(FILE_EXECUTE.0)
                    .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
                    .open(&path);
                assert_eq!(
                    result.unwrap_err().raw_os_error(),
                    Some(ERROR_ACCESS_DENIED.0 as i32),
                    "lower-integrity execute open for {}",
                    path.display()
                );
            }
        });
        Ok(())
    }
    #[test]
    fn program_data_known_folder_and_root_pinning_work() {
        let root = program_data_dir().expect("FOLDERID_ProgramData must resolve");
        assert!(root.is_absolute() && root.is_dir());
        let (_pinned_root, final_path) =
            verify_non_reparse_root(&root).expect("ProgramData must pin as a real directory");
        assert!(!final_path.is_empty());

        // Retaining the verified root handle must prevent renaming that directory.
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("pinned-root");
        std::fs::create_dir(&target).unwrap();
        let (handle, _) = verify_non_reparse_root(&target).unwrap();
        assert!(std::fs::rename(&target, temp.path().join("moved")).is_err());
        drop(handle);
        std::fs::rename(&target, temp.path().join("moved")).unwrap();
    }
    #[test]
    fn native_medium_server_refuses_low_integrity_client() {
        lower_integrity_open_is_denied(8192, 4096);
    }
    #[test]
    #[ignore = "requires an elevated test process; run explicitly from an administrator terminal"]
    fn native_high_server_refuses_medium_integrity_client() {
        lower_integrity_open_is_denied(12288, 8192);
    }
}
