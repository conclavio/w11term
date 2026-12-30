use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::OpenOptions,
    io::{self, Read},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{self, Component, Path, Prefix},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{FILE_TYPE_DISK, GetFileType, SECURITY_IDENTIFICATION},
};
use zeroize::Zeroizing;

const MAX_BYTES: u64 = 1024 * 1024;
const REGULAR_FILE: &str = "Choose a regular file for the SSH key or certificate";
const FILE_CHANGED: &str = "The SSH key or certificate changed while reading. Try reconnecting.";

pub(crate) fn read(path: &Path) -> Result<Zeroizing<Vec<u8>>> {
    let path = path::absolute(path).context("Resolving the SSH key or certificate path")?;
    ensure!(file_namespace(&path), REGULAR_FILE);
    let mut file = OpenOptions::new()
        .read(true)
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(&path)
        .with_context(|| format!("Opening SSH key or certificate {}", path.display()))?;
    ensure!(
        unsafe { GetFileType(HANDLE(file.as_raw_handle())) } == FILE_TYPE_DISK,
        REGULAR_FILE
    );
    let meta = file
        .metadata()
        .context("Checking the SSH key or certificate")?;
    ensure!(meta.is_file(), REGULAR_FILE);
    read_contents(&mut file, meta.len())
}

fn read_contents(mut file: impl Read, size: u64) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(size <= MAX_BYTES, "SSH key or certificate exceeds 1 MiB");
    // Allocate once so there is no old allocation containing private key bytes.
    let mut bytes = Zeroizing::new(vec![0; size as usize]);
    if let Err(error) = file.read_exact(&mut bytes) {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            bail!(FILE_CHANGED);
        }
        return Err(error).context("Reading the SSH key or certificate");
    }
    let mut extra = Zeroizing::new([0u8; 1]);
    match file.read_exact(&mut *extra) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(bytes),
        Err(error) => Err(error).context("Reading the SSH key or certificate"),
        Ok(()) => bail!(FILE_CHANGED),
    }
}

pub(crate) fn file_namespace(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => true,
        Prefix::UNC(_, share) | Prefix::VerbatimUNC(_, share) => {
            let share = share.to_string_lossy();
            let share = share.trim_end_matches(['.', ' ']);
            !share.is_empty()
                && !["pipe", "mailslot", "IPC$"]
                    .iter()
                    .any(|name| share.eq_ignore_ascii_case(name))
        }
        Prefix::Verbatim(name) => name.to_str().is_some_and(|name| {
            name.get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("Volume{"))
                && name
                    .get(7..)
                    .and_then(|guid| guid.strip_suffix('}'))
                    .is_some_and(|guid| {
                        guid.len() == 36 && guid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                    })
        }),
        Prefix::DeviceNS(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reads_relative_and_linked_regular_files() -> Result<()> {
        let cwd = std::env::current_dir()?;
        let dir = tempfile::tempdir_in(&cwd)?;
        let path = dir.path().join("credential");
        let link = dir.path().join("linked-credential");
        fs::write(&path, b"credential fixture")?;
        fs::hard_link(&path, &link)?;

        for path in [&path, &link] {
            assert_eq!(&*read(path.strip_prefix(&cwd)?)?, b"credential fixture");
        }
        assert!(read(dir.path()).is_err());
        assert!(read(&dir.path().join("missing-credential")).is_err());
        Ok(())
    }

    #[test]
    fn caps_credential_files_and_detects_size_changes() -> Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        file.as_file().set_len(MAX_BYTES)?;
        assert_eq!(read(file.path())?.len() as u64, MAX_BYTES);
        file.as_file().set_len(MAX_BYTES + 1)?;
        assert!(read(file.path()).unwrap_err().to_string().contains("1 MiB"));

        for (contents, size) in [(b"ab".as_slice(), 1), (b"a".as_slice(), 2)] {
            assert_eq!(
                read_contents(contents, size).unwrap_err().to_string(),
                FILE_CHANGED
            );
        }
        Ok(())
    }

    #[test]
    fn checks_namespaces_without_opening_devices_or_network_shares() {
        for candidate in [
            r"C:\key",
            r"\\?\C:\key",
            r"\\files.example.test\keys\key",
            r"\\?\UNC\files.example.test\keys\key",
            r"\\?\Volume{00000000-0000-0000-0000-000000000000}\key",
        ] {
            assert!(file_namespace(Path::new(candidate)), "{candidate}");
        }
        for candidate in [
            r"\\.\pipe\key",
            r"\\?\GLOBALROOT\key",
            r"\\.\PhysicalDrive0",
            r"\\files.example.test\PIpe\key",
            r"\\?\UNC\files.example.test\mailslot\key",
            r"\\files.example.test\IPC$\key",
            r"\\files.example.test\pipe.\key",
        ] {
            assert!(!file_namespace(Path::new(candidate)), "{candidate}");
        }
    }
}
