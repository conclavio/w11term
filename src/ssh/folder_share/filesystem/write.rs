//! Mutations on an explicitly approved local NTFS directory. Every file-data
//! operation takes a transactional writer before checking its one primary link.
//! NTFS locks the object's contents and namespace against competing writers
//! through commit; failure rolls the private change back. No pathname-based
//! fallback is used if the volume does not provide TxF.
//! See Microsoft's [transactional locking rules](https://learn.microsoft.com/windows/win32/fileio/txf-basic-concepts#transactional-locking).
use super::*;
use std::os::windows::{fs::FileExt, io::FromRawHandle};
use std::sync::{Mutex, MutexGuard};
use windows::Wdk::Storage::FileSystem::{
    FILE_CREATE, FILE_DIRECTORY_FILE, FILE_RENAME_INFORMATION, FileRenameInformation,
    NtSetInformationFile,
};

fn file_id(file: &File) -> io::Result<(u64, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle(file), &mut info) }.map_err(win_error)?;
    Ok((
        info.dwVolumeSerialNumber as u64,
        ((info.nFileIndexHigh as u64) << 32) | u64::from(info.nFileIndexLow),
    ))
}

fn volume_path(file: &File) -> io::Result<String> {
    let mut buffer = vec![0; 32768];
    let count =
        unsafe { GetFinalPathNameByHandleW(handle(file), &mut buffer, VOLUME_NAME_GUID) } as usize;
    if count == 0 {
        return Err(io::Error::last_os_error());
    }
    String::from_utf16(buffer.get(..count).ok_or_else(invalid)?).map_err(|_| excluded())
}

pub(super) struct PinnedDirectory {
    chain: Vec<File>,
    path: String,
    allocation: Arc<Mutex<()>>,
}
impl PinnedDirectory {
    fn select(root: &Root) -> io::Result<Arc<Self>> {
        if let Some(pinned) = &root.write_location {
            return Ok(pinned.clone());
        }
        // The consent root could have moved since selection. Reacquire every
        // ancestor without delete sharing and recheck the selected file ID.
        let selected = volume_path(&root.directory)?;
        let (volume, tail) = selected.split_once("}\\").ok_or_else(excluded)?;
        if !volume.starts_with(r"\\?\Volume{") {
            return Err(excluded());
        }
        let absolute = format!("{volume}}}\\");
        let volume_root = OpenOptions::new()
            .access_mode((FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE).0)
            .share_mode(SHARE_ALL.0)
            .custom_flags(OPEN_FLAGS.0)
            .open(&absolute)?;
        let mut chain = vec![volume_root];
        for name in tail.split('\\') {
            if !valid_component(name) {
                return Err(excluded());
            }
            let next = relative(chain.last().unwrap(), name, FILE_TRAVERSE, SHARE_IN_PLACE)?;
            describe(&next, name)?.directory()?;
            chain.push(next);
        }
        if file_id(chain.last().unwrap())? != file_id(&root.directory)? {
            return Err(excluded());
        }
        let allocation = volume_space::volume_gate(&absolute)?;
        Ok(Arc::new(Self {
            chain,
            path: selected,
            allocation,
        }))
    }
    fn selected(&self) -> &File {
        self.chain.last().unwrap()
    }

    fn lock_allocation(&self) -> io::Result<MutexGuard<'_, ()>> {
        self.allocation
            .lock()
            .map_err(|_| io::Error::other("Folder-share volume allocation lock failed"))
    }

    fn check_space(&self, root: &Root, planned_data: u64) -> io::Result<()> {
        volume_space::check(root, self.selected(), planned_data)
    }
}

struct Location {
    root: Arc<PinnedDirectory>,
    directories: Vec<File>,
    name: String,
    absolute: Vec<u16>,
}
impl Location {
    fn new(root: &Root, path: &str) -> io::Result<Self> {
        root.check_write()?;
        let names = virtual_path(path)?;
        let (leaf, subdirs) = names.split_last().ok_or_else(invalid)?;
        let root = PinnedDirectory::select(root)?;
        let mut absolute = root.path.clone();
        let mut directories = Vec::new();
        for name in subdirs {
            let parent = directories.last().unwrap_or_else(|| root.selected());
            let next = relative(parent, name, FILE_TRAVERSE, SHARE_IN_PLACE)?;
            describe(&next, name)?.directory()?;
            if primary_link(&next)?.1 != *name {
                return Err(excluded());
            }
            directories.push(next);
            absolute.push('\\');
            absolute.push_str(name);
        }
        absolute.push('\\');
        absolute.push_str(leaf);
        Ok(Self {
            root,
            directories,
            name: (*leaf).to_owned(),
            absolute: absolute.encode_utf16().chain(Some(0)).collect(),
        })
    }
    fn parent(&self) -> &File {
        self.directories
            .last()
            .unwrap_or_else(|| self.root.selected())
    }
    fn entry(
        &self,
        rights: FILE_ACCESS_RIGHTS,
        share: FILE_SHARE_MODE,
    ) -> io::Result<(File, Entry)> {
        let file = relative(self.parent(), &self.name, rights, share)?;
        let entry = describe(&file, &self.name)?;
        self.verify_leaf(&file)?;
        Ok((file, entry))
    }
    fn verify_leaf(&self, file: &File) -> io::Result<u64> {
        let id = file_id(file)?;
        let parent = file_id(self.parent())?;
        let (actual_parent, primary) = primary_link(file)?;
        // This is a Windows volume-GUID path. Verify the resulting link even
        // when a local directory changes reparse metadata during path lookup.
        if id.0 != parent.0 || actual_parent != parent.1 || primary != self.name {
            return Err(excluded());
        }
        Ok(id.1)
    }
}

struct Transaction(File);
impl Transaction {
    fn new() -> io::Result<Self> {
        let h = unsafe {
            CreateTransaction(
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                PCWSTR::null(),
            )
        }
        .map_err(win_error)?;
        Ok(Self(unsafe { File::from_raw_handle(h.0) }))
    }
    fn open(&self, path: &Location, disposition: FILE_CREATION_DISPOSITION) -> io::Result<File> {
        // OPEN_ALWAYS never truncates. Reject links, streams, alternate names
        // and a different parent *before* writing, including after creation.
        let h = unsafe {
            CreateFileTransactedW(
                PCWSTR(path.absolute.as_ptr()),
                (FILE_READ_DATA | FILE_WRITE_DATA | FILE_READ_ATTRIBUTES | SYNCHRONIZE).0,
                SHARE_ALL,
                None,
                disposition,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_POSIX_SEMANTICS,
                None,
                handle(&self.0),
                None,
                None,
            )
        }
        .map_err(win_error)?;
        Ok(unsafe { File::from_raw_handle(h.0) })
    }
    fn commit(self, root: &Root) -> io::Result<()> {
        root.check_write()?;
        unsafe { CommitTransaction(handle(&self.0)) }.map_err(win_error)
    }
}
// Closing the last uncommitted KTM handle automatically rolls it back.

pub(in crate::ssh::folder_share) struct PendingWrite {
    path: Location,
    // Keep the original file record alive so a recycled NTFS file ID cannot
    // authorize data access after a delete or replace.
    original: File,
    id: u64,
    grant: Arc<AtomicBool>,
    known_vdl: u64,
}
impl PendingWrite {
    pub(in crate::ssh::folder_share) fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len)
    }

    pub(in crate::ssh::folder_share) fn metadata(&self) -> io::Result<Entry> {
        check_active(&self.grant)?;
        self.path.verify_leaf(&self.original)?;
        describe(&self.original, &self.path.name)
    }
    pub(in crate::ssh::folder_share) fn read_at(
        &self,
        data: &mut [u8],
        offset: u64,
    ) -> io::Result<usize> {
        self.len()?;
        self.original.seek_read(data, offset)
    }
    fn modify(
        &mut self,
        root: &Root,
        change: impl FnOnce(&File, &PinnedDirectory, u64, u64) -> io::Result<u64>,
    ) -> io::Result<()> {
        if !Arc::ptr_eq(&self.grant, &root.revoked) {
            return Err(excluded());
        }
        // Keep the check and the transactional commit within the same
        // volume lock across all writable shares in this process.
        let _allocation = self.path.root.lock_allocation()?;
        root.check_write()?;
        let tx = Transaction::new()?;
        let file = tx.open(&self.path, OPEN_EXISTING)?;
        let info = describe(&file, &self.path.name)?;
        if info.is_dir || self.path.verify_leaf(&file)? != self.id {
            return Err(excluded());
        }
        let vdl = proven_valid_data_length(&file, info.len, self.known_vdl);
        let new_vdl = change(&file, &self.path.root, info.len, vdl)?;
        drop(file);
        tx.commit(root)?;
        self.known_vdl = new_vdl;
        Ok(())
    }
    pub(in crate::ssh::folder_share) fn write_at(
        &mut self,
        root: &Root,
        bytes: &[u8],
        offset: u64,
    ) -> io::Result<()> {
        self.modify(root, |file, pinned, current_len, known_vdl| {
            let payload = bytes.len() as u64;
            let end = offset.checked_add(payload).ok_or_else(invalid)?;
            check_length(end)?;
            if bytes.is_empty() {
                return Ok(known_vdl);
            }
            let vdl = probe_vdl_near(file, current_len, offset, known_vdl);
            check_extension(vdl, end)?;
            // Even an overwrite can allocate clusters for a sparse file and
            // TxF may save the old bytes until commit.
            let overlap = current_len.saturating_sub(offset).min(payload);
            pinned.check_space(root, end.saturating_sub(vdl).max(payload) + overlap)?;
            if offset > vdl && offset > current_len {
                zero_fill_gap(file, root, current_len.max(vdl), offset)?;
            } else if offset > vdl {
                // Target is within current_len, but VDL was not proven near offset;
                // offset - vdl <= MAX_VDL_EXTENSION holds so any kernel zero-fill is bounded.
            }
            put(file, bytes, offset)?;
            Ok(vdl.max(end))
        })
    }
    pub(in crate::ssh::folder_share) fn append(
        &mut self,
        root: &Root,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.modify(root, |file, pinned, current_len, known_vdl| {
            let end = current_len
                .checked_add(bytes.len() as u64)
                .ok_or_else(invalid)?;
            check_length(end)?;
            if bytes.is_empty() {
                return Ok(known_vdl);
            }
            let vdl = probe_vdl_near(file, current_len, current_len, known_vdl);
            check_extension(vdl, end)?;
            pinned.check_space(root, end.saturating_sub(vdl))?;
            put(file, bytes, current_len)?;
            Ok(vdl.max(end))
        })
    }
    pub(in crate::ssh::folder_share) fn set_len(
        &mut self,
        root: &Root,
        len: u64,
    ) -> io::Result<()> {
        check_length(len)?;
        self.modify(root, |file, pinned, current_len, known_vdl| {
            if len > current_len {
                let vdl = probe_vdl_near(file, current_len, len, known_vdl);
                check_extension(vdl, len)?;
                pinned.check_space(root, len.saturating_sub(vdl))?;
                // Zero-fill in revocation-checked chunks so NTFS Valid Data Length
                // advances incrementally without stalling Forget/Revoke locks or
                // accumulating a deferred zero-fill bomb across SETSTAT calls.
                zero_fill_gap(file, root, current_len, len)?;
                return Ok(len);
            }
            if len < current_len {
                file.set_len(len)?;
            }
            Ok(known_vdl.min(len))
        })
    }
}
/// NTFS keeps a single Valid Data Length (VDL) high-water mark per stream; all
/// bytes at or past VDL read as zero. Because user-mode Win32 does not expose
/// VDL directly without `SeManageVolumePrivilege`, we prove a conservative lower
/// bound on VDL by checking whether any byte near EOF or near the target offset
/// is non-zero. Pre-existing files created with `SetEndOfFile` (`VDL == 0`,
/// `EOF >> MAX_VDL_EXTENSION`) read as all zeros and therefore keep `vdl == 0`,
/// blocking unbounded synchronous kernel zero-fills while allowing edits on
/// genuinely populated large files.
fn proven_valid_data_length(file: &File, eof: u64, known_vdl: u64) -> u64 {
    let base = known_vdl.min(eof);
    if eof == 0 || eof.saturating_sub(base) <= MAX_VDL_EXTENSION {
        return base;
    }
    base.max(highest_nonzero_in_window(file, eof))
}
fn probe_vdl_near(file: &File, eof: u64, target: u64, known_vdl: u64) -> u64 {
    let mut vdl = known_vdl.min(eof);
    if target.saturating_sub(vdl) <= MAX_VDL_EXTENSION {
        return vdl;
    }
    let window_end = target.min(eof);
    vdl = vdl.max(highest_nonzero_in_window(file, window_end));
    if target.saturating_sub(vdl) > MAX_VDL_EXTENSION && eof > window_end {
        vdl = vdl.max(highest_nonzero_in_window(file, eof));
    }
    vdl
}
fn highest_nonzero_in_window(file: &File, window_end: u64) -> u64 {
    if window_end == 0 {
        return 0;
    }
    let start = window_end.saturating_sub(4096);
    let len = (window_end - start) as usize;
    let mut buf = [0u8; 4096];
    let Ok(read) = file.seek_read(&mut buf[..len], start) else {
        return 0;
    };
    buf[..read]
        .iter()
        .rposition(|&b| b != 0)
        .map_or(0, |index| start + index as u64 + 1)
}
/// Maximum bytes a single SFTP WRITE or SETSTAT/FSETSTAT request may extend a
/// non-sparse NTFS file beyond its current Valid Data Length. Bounding each
/// extension prevents a single tiny packet from forcing gigabytes of synchronous
/// kernel zero-filling while holding the shared folder revocation lock.
const MAX_VDL_EXTENSION: u64 = 32 * 1024 * 1024;
fn check_extension(current_len: u64, target_len: u64) -> io::Result<()> {
    check_length(target_len)?;
    if target_len.saturating_sub(current_len) > MAX_VDL_EXTENSION {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "file extension exceeds the per-request NTFS allocation bound",
        ));
    }
    Ok(())
}
fn zero_fill_gap(file: &File, root: &Root, mut offset: u64, target_len: u64) -> io::Result<()> {
    static CHUNK: [u8; 64 * 1024] = [0; 64 * 1024];
    while offset < target_len {
        root.check_write()?;
        let step = (target_len - offset).min(CHUNK.len() as u64) as usize;
        put(file, &CHUNK[..step], offset)?;
        offset += step as u64;
    }
    Ok(())
}
fn check_length(len: u64) -> io::Result<()> {
    if len > i64::MAX as u64 {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "file offset exceeds the signed NTFS range",
        ));
    }
    Ok(())
}
fn put(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    check_length(offset.checked_add(bytes.len() as u64).ok_or_else(invalid)?)?;
    while !bytes.is_empty() {
        let n = file.seek_write(bytes, offset)?;
        if n == 0 {
            return Err(ErrorKind::WriteZero.into());
        }
        offset += n as u64;
        bytes = &bytes[n..];
    }
    Ok(())
}

impl Root {
    pub fn with_write_access(mut self, enabled: bool) -> Self {
        self.writable = enabled;
        if !enabled {
            self.write_location = None;
        }
        self
    }
    /// Keep the consented Windows location stable across the protected-path
    /// check and the entire writable export, including periods with no files open.
    pub(crate) fn pin_write_location(&mut self) -> io::Result<()> {
        if self.writable && self.write_location.is_none() {
            self.write_location = Some(PinnedDirectory::select(self)?);
        }
        Ok(())
    }
    pub fn is_writable(&self) -> bool {
        self.writable
    }
    pub(in crate::ssh) fn check_write_support(&self) -> io::Result<()> {
        if !self.writable {
            return Ok(());
        }
        let mut flags = 0;
        unsafe {
            GetVolumeInformationByHandleW(
                handle(&self.directory),
                None,
                None,
                None,
                Some(&mut flags),
                None,
            )
        }
        .map_err(win_error)?;
        if flags & windows::Win32::System::SystemServices::FILE_SUPPORTS_TRANSACTIONS == 0 {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "Writable folder sharing requires NTFS transaction support on the selected volume",
            ));
        }
        Ok(())
    }
    fn check_write(&self) -> io::Result<()> {
        if !self.writable || !self.permits_request() {
            return Err(excluded());
        }
        Ok(())
    }
    pub(in crate::ssh::folder_share) fn lock_mutation(
        &self,
    ) -> io::Result<Option<crate::profiles::FolderMutationPermit>> {
        self.check_write()?;
        self.profile_permission
            .as_ref()
            .map(|gate| gate.lock_mutation().map_err(io::Error::other))
            .transpose()
    }
    pub(in crate::ssh::folder_share) fn open_write(
        &self,
        path: &str,
        create: bool,
        exclusive: bool,
        truncate: bool,
    ) -> io::Result<PendingWrite> {
        let path = Location::new(self, path)?;
        if exclusive && !create {
            return Err(invalid());
        }
        let allocation = create.then(|| path.root.lock_allocation()).transpose()?;
        self.check_write()?;
        let tx = Transaction::new()?;
        let file = if exclusive {
            path.root.check_space(self, 0)?;
            tx.open(&path, CREATE_NEW)?
        } else {
            match tx.open(&path, OPEN_EXISTING) {
                Err(error) if create && error.kind() == ErrorKind::NotFound => {
                    path.root.check_space(self, 0)?;
                    tx.open(&path, OPEN_ALWAYS)?
                }
                result => result?,
            }
        };
        let info = describe(&file, &path.name)?;
        if info.is_dir {
            return Err(ErrorKind::IsADirectory.into());
        }
        let id = path.verify_leaf(&file)?;
        if truncate {
            file.set_len(0)?;
        }
        drop(file);
        tx.commit(self)?;
        let (original, _) = path.entry(FILE_READ_DATA, SHARE_ALL)?;
        if file_id(&original)?.1 != id {
            return Err(excluded());
        }
        drop(allocation);
        Ok(PendingWrite {
            path,
            original,
            id,
            grant: self.revoked.clone(),
            known_vdl: 0,
        })
    }

    pub(in crate::ssh::folder_share) fn mkdir(&self, path: &str) -> io::Result<()> {
        let path = Location::new(self, path)?;
        let _allocation = path.root.lock_allocation()?;
        self.check_write()?;
        path.root.check_space(self, 0)?;
        open_relative(
            path.parent(),
            &path.name,
            FILE_TRAVERSE,
            SHARE_IN_PLACE,
            FILE_CREATE,
            FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT,
        )?;
        Ok(())
    }
    pub(in crate::ssh::folder_share) fn remove(&self, path: &str) -> io::Result<()> {
        self.unlink(path, false)
    }
    pub(in crate::ssh::folder_share) fn rmdir(&self, path: &str) -> io::Result<()> {
        self.unlink(path, true)
    }
    fn unlink(&self, path: &str, directory: bool) -> io::Result<()> {
        let path = Location::new(self, path)?;
        let (file, entry) = path.entry(DELETE, SHARE_IN_PLACE)?;
        if entry.is_dir != directory {
            return Err(if directory {
                ErrorKind::NotADirectory
            } else {
                ErrorKind::IsADirectory
            }
            .into());
        }
        self.check_write()?;
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        unsafe {
            SetFileInformationByHandle(
                handle(&file),
                FileDispositionInfo,
                (&raw const info).cast(),
                size_of_val(&info) as u32,
            )
        }
        .map_err(win_error)
    }
    pub(in crate::ssh::folder_share) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        let source = Location::new(self, from)?;
        let destination = Location::new(self, to)?;
        let _allocation = destination.root.lock_allocation()?;
        let (file, _) = source.entry(DELETE, SHARE_IN_PLACE)?;
        let wide: Vec<_> = destination.name.encode_utf16().collect();
        let bytes = offset_of!(FILE_RENAME_INFORMATION, FileName) + wide.len() * 2;
        // A u64 allocation meets the native structure alignment on Windows.
        let mut buffer = vec![0u64; bytes.max(size_of::<FILE_RENAME_INFORMATION>()).div_ceil(8)];
        let raw = buffer.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
        unsafe {
            (*raw).RootDirectory = handle(destination.parent());
            (*raw).FileNameLength = (wide.len() * 2) as u32;
            std::ptr::copy_nonoverlapping(
                wide.as_ptr(),
                (&raw mut (*raw).FileName).cast::<u16>(),
                wide.len(),
            );
        }
        self.check_write()?;
        destination.root.check_space(self, 0)?;
        let mut ios = IO_STATUS_BLOCK::default();
        // Zero flags means fail if an entry already exists.
        nt_result(unsafe {
            NtSetInformationFile(
                handle(&file),
                &mut ios,
                raw.cast(),
                (buffer.len() * 8) as u32,
                FileRenameInformation,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetKernelObjectSecurity, PSECURITY_DESCRIPTOR,
    };

    fn dacl(path: &Path) -> io::Result<Vec<u8>> {
        let file = File::open(path)?;
        let mut needed = 0;
        let _ = unsafe {
            GetKernelObjectSecurity(
                handle(&file),
                DACL_SECURITY_INFORMATION.0,
                None,
                0,
                &mut needed,
            )
        };
        if needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut descriptor = vec![0u8; needed as usize];
        unsafe {
            GetKernelObjectSecurity(
                handle(&file),
                DACL_SECURITY_INFORMATION.0,
                Some(PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast())),
                needed,
                &mut needed,
            )
        }
        .map_err(win_error)?;
        Ok(descriptor)
    }

    #[test]
    fn writes_are_committed_before_ack_and_preserve_other_streams() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = Root::open(dir.path())?.with_write_access(true);
        root.check_write_support()?;
        root.mkdir("assets")?;
        let path = dir.path().join("assets").join("tile.bin");
        let mut edit = root.open_write("assets/tile.bin", true, true, false)?;
        assert_eq!(fs::read(&path)?, b"");
        assert!(
            root.open_write("assets/tile.bin", true, true, false)
                .is_err()
        );
        edit.write_at(&root, b"hello", 0)?;
        assert_eq!(fs::read(&path)?, b"hello");
        edit.write_at(&root, b"X", 2)?;
        edit.append(&root, b"!")?;
        assert_eq!(fs::read(&path)?, b"heXlo!");
        edit.set_len(&root, 8)?;
        assert_eq!(fs::read(&path)?, b"heXlo!\0\0");
        edit.set_len(&root, 3)?;
        assert_eq!(fs::read(&path)?, b"heX");
        drop(edit);
        let stream = dir.path().join("assets").join("tile.bin:local-metadata");
        fs::write(&stream, b"local metadata")?;
        let security = dacl(&path)?;
        let original_id = file_id(&File::open(&path)?)?;
        let mut edit = root.open_write("/assets/tile.bin", false, false, true)?;
        assert!(fs::read(&path)?.is_empty());
        edit.write_at(&root, b"new", 0)?;
        assert_eq!(fs::read(stream)?, b"local metadata");
        assert_eq!(dacl(&path)?, security);
        assert_eq!(file_id(&File::open(&path)?)?, original_id);
        assert!(root.rmdir("assets").is_err());
        drop(edit);
        root.rename("assets/tile.bin", "tile.bin")?;
        fs::write(dir.path().join("other"), b"other")?;
        assert!(root.rename("tile.bin", "other").is_err());
        assert!(root.remove("assets").is_err());
        assert!(root.rmdir("tile.bin").is_err());
        root.rmdir("assets")?;
        root.remove("tile.bin")?;
        assert_eq!(fs::read(dir.path().join("other"))?, b"other");
        Ok(())
    }

    #[test]
    fn data_writes_require_a_single_live_original_link_and_the_original_grant() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("selected");
        fs::create_dir(&dir)?;
        let path = dir.join("live");
        fs::write(&path, b"old data")?;
        let root = Root::open(&dir)?.with_write_access(true);
        let mut edit = root.open_write("live", false, false, false)?;
        let outside = temp.path().join("external");
        fs::hard_link(&path, &outside)?;
        assert!(edit.write_at(&root, b"bad", 0).is_err());
        assert!(edit.set_len(&root, 0).is_err());
        assert!(root.open_write("live", false, false, true).is_err());
        assert!(root.remove("live").is_err());
        assert_eq!(fs::read(&outside)?, b"old data");
        fs::remove_file(&outside)?;
        fs::rename(&path, &outside)?;
        fs::write(&path, b"new identity")?;
        assert!(edit.write_at(&root, b"bad", 0).is_err());
        assert!(edit.read_at(&mut [0; 8], 0).is_err());
        assert!(edit.len().is_err());
        assert_eq!(fs::read(&outside)?, b"old data");
        assert_eq!(fs::read(&path)?, b"new identity");
        let mut fresh = root.open_write("live", false, false, false)?;
        let unrelated = Root::open(&dir)?.with_write_access(true);
        assert!(fresh.write_at(&unrelated, b"bad", 0).is_err());
        root.revoked.store(true, Ordering::Release);
        assert!(fresh.write_at(&root, b"bad", 0).is_err());
        assert_eq!(fs::read(&path)?, b"new identity");
        Ok(())
    }

    #[test]
    fn large_positional_write_and_append_preserve_prior_commits_on_failure() -> io::Result<()> {
        const OFFSET: u64 = 17 * 1024 * 1024;
        let dir = tempfile::tempdir()?;
        let root = Root::open(dir.path())?.with_write_access(true);
        let mut edit = root.open_write("large", true, true, false)?;
        edit.set_len(&root, OFFSET)?;
        edit.write_at(&root, b"kept", OFFSET)?;
        edit.append(&root, b"!")?;
        assert!(edit.write_at(&root, b"no", u64::MAX).is_err());
        assert!(edit.set_len(&root, (i64::MAX as u64) + 1).is_err());
        assert_eq!(edit.len()?, OFFSET + 5);
        let f = File::open(dir.path().join("large"))?;
        let mut tail = [0; 5];
        assert_eq!(f.seek_read(&mut tail, OFFSET)?, 5);
        assert_eq!(&tail, b"kept!");
        Ok(())
    }

    #[test]
    fn transactional_writer_excludes_new_hardlinks_and_rolls_back_before_publication()
    -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path().join("selected");
        fs::create_dir(&dir)?;
        let path = dir.join("existing");
        fs::write(&path, b"original")?;
        let outside = temp.path().join("outside");
        let root = Root::open(&dir)?.with_write_access(true);
        let mut approved = root.open_write("existing", false, false, false)?;
        approved.write_at(&root, b"previous", 0)?;
        let location = Location::new(&root, "existing")?;
        let tx = Transaction::new()?;
        let file = tx.open(&location, OPEN_EXISTING)?;
        location.verify_leaf(&file)?;
        assert!(fs::hard_link(&path, &outside).is_err());
        put(&file, b"private", 0)?;
        assert_eq!(fs::read(&path)?, b"previous");
        drop(file);
        assert!(fs::hard_link(&path, &outside).is_err());
        root.revoked.store(true, Ordering::Release);
        assert!(tx.commit(&root).is_err());
        assert_eq!(fs::read(path)?, b"previous");
        assert!(!outside.exists());
        Ok(())
    }

    #[test]
    fn read_only_and_invalid_namespace_requests_leave_the_tree_untouched() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let ro = Root::open(temp.path())?;
        assert!(!ro.is_writable());
        ro.check_write_support()?;
        assert!(ro.open_write("x", true, true, false).is_err());
        assert!(ro.mkdir("d").is_err());
        let root = ro.with_write_access(true);
        for invalid in [
            ".",
            "/",
            "../outside",
            "alias:stream",
            "NUL.txt",
            "a/../new",
            "\\\\server\\share",
        ] {
            assert!(root.open_write(invalid, true, true, false).is_err());
            assert!(root.mkdir(invalid).is_err());
        }
        assert!(fs::read_dir(temp.path())?.next().is_none());
        Ok(())
    }

    #[test]
    fn writable_paths_pin_ancestors_and_refuse_junctions_for_each_mutation() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let selected = temp.path().join("selected");
        let outside = temp.path().join("outside");
        fs::create_dir(&selected)?;
        fs::create_dir(&outside)?;
        fs::write(outside.join("secret"), b"outside")?;
        fs::write(selected.join("local"), b"local")?;
        assert!(
            std::process::Command::new("cmd.exe")
                .current_dir(temp.path())
                .args(["/d", "/c", "mklink", "/j", r"selected\alias", "outside"])
                .output()?
                .status
                .success()
        );
        let root = Root::open(&selected)?.with_write_access(true);
        assert!(root.open_write("alias/secret", false, false, true).is_err());
        assert!(root.open_write("alias/new", true, false, false).is_err());
        assert!(root.mkdir("alias/new-dir").is_err());
        assert!(root.rename("local", "alias/renamed").is_err());
        assert!(root.remove("alias/secret").is_err());
        assert!(root.rmdir("alias").is_err());
        assert_eq!(fs::read(outside.join("secret"))?, b"outside");
        assert_eq!(fs::read_dir(&outside)?.count(), 1);
        root.mkdir("sub")?;
        let edit = root.open_write("sub/new", true, true, false)?;
        assert!(fs::rename(selected.join("sub"), outside.join("moved")).is_err());
        assert!(fs::rename(&selected, temp.path().join("renamed")).is_err());
        drop(edit);
        fs::rename(&selected, temp.path().join("renamed"))?;
        root.open_write("after", true, true, false)?;
        assert!(temp.path().join("renamed/after").is_file());
        Ok(())
    }

    #[test]
    fn idle_writable_mount_pins_the_selected_location_until_teardown() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let parent = temp.path().join("parent");
        let selected = parent.join("selected");
        fs::create_dir_all(&selected)?;
        let mut root = Root::open(&selected)?.with_write_access(true);
        root.pin_write_location()?;
        root.pin_write_location()?;
        assert!(fs::rename(&selected, parent.join("other")).is_err());
        assert!(fs::rename(&parent, temp.path().join("elsewhere")).is_err());
        let mut read_only = root.with_write_access(false);
        read_only.pin_write_location()?;
        fs::rename(&selected, parent.join("other"))?;
        assert!(read_only.list("/")?.entries.is_empty());
        drop(read_only);
        fs::rename(&parent, temp.path().join("elsewhere"))?;
        Ok(())
    }

    #[test]
    fn checked_space_uses_the_pinned_directory_and_accounts_for_gap_growth() -> io::Result<()> {
        use std::sync::atomic::AtomicU64;

        const MIB: u64 = 1024 * 1024;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("existing");
        fs::write(&path, b"original")?;
        let mut root = Root::open(temp.path())?.with_write_access(true);
        let expected_id = file_id(&root.directory)?;
        let available = Arc::new(AtomicU64::new(257 * MIB));
        let reported = available.clone();
        root = root.with_test_volume_space(move |selected| {
            assert_eq!(file_id(selected)?, expected_id);
            let available_bytes = reported.load(Ordering::Relaxed);
            if available_bytes == 0 {
                return Err(io::Error::other("simulated volume query failure"));
            }
            Ok(VolumeSpace {
                total_bytes: 10 * 1024 * MIB,
                available_bytes,
                cluster_bytes: 4096,
            })
        });
        root.pin_write_location()?;

        let mut edit = root.open_write("existing", false, false, false)?;
        assert_eq!(
            edit.write_at(&root, b"x", 2 * MIB).unwrap_err().kind(),
            ErrorKind::StorageFull
        );
        assert_eq!(fs::read(&path)?, b"original");
        edit.write_at(&root, b"O", 0)?;
        assert_eq!(fs::read(&path)?, b"Original");

        available.store(0, Ordering::Relaxed);
        assert!(edit.append(&root, b"!").is_err());
        assert_eq!(fs::read(&path)?, b"Original");
        edit.set_len(&root, 3)?;
        assert_eq!(fs::read(&path)?, b"Ori");
        Ok(())
    }

    #[test]
    fn write_at_and_set_len_bound_single_request_ntfs_vdl_extension() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = Root::open(temp.path())?.with_write_access(true);
        let mut handle = root.open_write("bounded.bin", true, true, false)?;

        // Extending far past EOF in a single WRITE or SETSTAT must fail cleanly.
        let huge_offset = MAX_VDL_EXTENSION + 1;
        assert_eq!(
            handle
                .write_at(&root, b"x", huge_offset)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            handle.set_len(&root, huge_offset).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );

        // Bounded extensions succeed and advance file size accurately.
        handle.set_len(&root, 4096)?;
        assert_eq!(fs::metadata(temp.path().join("bounded.bin"))?.len(), 4096);
        handle.write_at(&root, b"ok", 4096)?;
        assert_eq!(fs::metadata(temp.path().join("bounded.bin"))?.len(), 4098);

        // A pre-existing file with EndOfFile > MAX_VDL_EXTENSION but ValidDataLength == 0
        // must still reject high-offset writes and appends so NTFS cannot stall zero-filling.
        let preallocated_path = temp.path().join("preallocated.bin");
        {
            let f = File::create(&preallocated_path)?;
            f.set_len(MAX_VDL_EXTENSION + 4096)?;
        }
        let mut existing = root.open_write("preallocated.bin", false, false, false)?;
        assert_eq!(
            existing
                .write_at(&root, b"x", MAX_VDL_EXTENSION + 1024)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            existing.append(&root, b"x").unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        existing.write_at(&root, b"head", 0)?;
        assert_eq!(fs::read(&preallocated_path)?[..4], *b"head");

        // Shrinking, same-length set_len, and zero-byte writes write no data and
        // must never advance cached VDL past the verified lower bound.
        let uninit_path = temp.path().join("uninitialized.bin");
        {
            let f = File::create(&uninit_path)?;
            f.set_len(MAX_VDL_EXTENSION + 4096)?;
        }
        let mut uninit = root.open_write("uninitialized.bin", false, false, false)?;
        uninit.set_len(&root, MAX_VDL_EXTENSION)?;
        assert_eq!(uninit.known_vdl, 0);
        uninit.set_len(&root, MAX_VDL_EXTENSION)?;
        assert_eq!(uninit.known_vdl, 0);
        uninit.write_at(&root, b"", MAX_VDL_EXTENSION)?;
        assert_eq!(uninit.known_vdl, 0);
        uninit.append(&root, b"")?;
        assert_eq!(uninit.known_vdl, 0);
        assert_eq!(
            uninit
                .set_len(&root, MAX_VDL_EXTENSION + 1)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            uninit
                .write_at(&root, b"x", MAX_VDL_EXTENSION)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            uninit.append(&root, b"x").unwrap_err().kind(),
            ErrorKind::InvalidInput
        );

        // A genuinely populated large file (non-zero bytes near EOF) remains editable at the tail.
        let populated_path = temp.path().join("populated.bin");
        {
            let f = File::create(&populated_path)?;
            f.seek_write(b"real", MAX_VDL_EXTENSION + 4096)?;
        }
        let mut populated = root.open_write("populated.bin", false, false, false)?;
        populated.append(&root, b"!")?;
        assert_eq!(
            fs::metadata(&populated_path)?.len(),
            MAX_VDL_EXTENSION + 4101
        );
        Ok(())
    }
}
