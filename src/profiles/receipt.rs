use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::Duration,
};
use windows::Win32::Foundation::ERROR_SHARING_VIOLATION;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 1024 * 1024;
const KEY_FILE: &str = "rollout-receipt-key.dpapi";
const KEY_MAGIC: &[u8] = b"W11TERM-ROLLOUT-RECEIPT-KEY-V1\n";
const MAX_KEY_BYTES: u64 = 16 * 1024;

pub(super) enum Kind {
    Dotfile,
    Tool,
}

impl Kind {
    fn domain(self) -> &'static [u8] {
        match self {
            Self::Dotfile => b"w11term-dotfile-rollout-receipt-v1\0",
            Self::Tool => b"w11term-tool-rollout-receipt-v1\0",
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct Seal(String);

pub(super) fn seal(kind: Kind, payload: &impl Serialize) -> Result<Seal> {
    let key = installed_key(true)?;
    let tag = authentication_code(&*key, kind, payload)?.finalize();
    Ok(Seal(STANDARD.encode(tag.into_bytes())))
}

pub(super) fn verify(kind: Kind, payload: &impl Serialize, seal: Option<&Seal>) -> Result<()> {
    let seal = seal.context(
        "This rollout receipt has no local authentication. Select the original bundle or manifest and profiles in a new reviewed rollout to restore them.",
    )?;
    let tag = STANDARD
        .decode(&seal.0)
        .context("Rollout receipt authentication failed.")?;
    let key = installed_key(false)?;
    authentication_code(&*key, kind, payload)?
        .verify_slice(&tag)
        .context("Rollout receipt authentication failed.")
}

fn authentication_code(key: &[u8], kind: Kind, payload: &impl Serialize) -> Result<Hmac<Sha256>> {
    Ok(Hmac::<Sha256>::new_from_slice(key)?
        .chain_update(kind.domain())
        .chain_update(serde_json::to_vec(payload)?))
}

#[cfg(not(test))]
fn installed_key(create: bool) -> Result<Zeroizing<[u8; 32]>> {
    key_in(&crate::keys::data_dir()?, create)
}

#[cfg(test)]
fn installed_key(_create: bool) -> Result<Zeroizing<[u8; 32]>> {
    static KEY: std::sync::OnceLock<Zeroizing<[u8; 32]>> = std::sync::OnceLock::new();
    Ok(KEY.get_or_init(random_key).clone())
}

fn key_in(directory: &Path, create: bool) -> Result<Zeroizing<[u8; 32]>> {
    let path = directory.join(KEY_FILE);
    if let Some(key) = read_key(&path)? {
        return Ok(key);
    }
    ensure!(
        create,
        "Rollout receipt authentication failed. The local receipt key is unavailable. Select the original bundle or manifest and profiles in a new reviewed rollout to restore them."
    );
    fs::create_dir_all(directory).context("Creating the local rollout receipt key directory")?;
    let key = random_key();
    let protected = crate::keys::crypt(&*key, true)?;
    let mut staged = crate::control::security::private_tempfile(directory)?;
    staged.write_all(KEY_MAGIC)?;
    staged.write_all(&protected)?;
    staged.as_file().sync_all()?;
    match staged.persist_noclobber(&path) {
        Ok(_) => Ok(key),
        // A second rollout may create the key while this one stages it.
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            read_key(&path)?.context("The newly created rollout receipt key is unavailable")
        }
        Err(error) => Err(error.error).context("Saving the local rollout receipt key"),
    }
}

fn random_key() -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0; 32]);
    rand::fill(&mut *key);
    key
}

fn open_key(path: &Path, mut wait: impl FnMut(Duration)) -> std::io::Result<File> {
    // The winner of persist_noclobber briefly owns a handle that shares
    // deletion only. Another rollout can already see the name at that point.
    let mut options = OpenOptions::new();
    options
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    for delay in [10, 25, 50].map(Duration::from_millis) {
        match options.open(path) {
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) => {
                wait(delay)
            }
            result => return result,
        }
    }
    options.open(path)
}

fn read_key(path: &Path) -> Result<Option<Zeroizing<[u8; 32]>>> {
    let file = match open_key(path, crate::stored_json::wait_before_retry) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        file => file.context("Opening the local rollout receipt key")?,
    };
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.file_attributes()
                & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DEVICE).0
                == 0,
        "The local rollout receipt key must be an ordinary file"
    );
    let mut bytes = Vec::new();
    file.take(MAX_KEY_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_KEY_BYTES,
        "The local rollout receipt key is too large"
    );
    let protected = bytes
        .strip_prefix(KEY_MAGIC)
        .context("Unrecognized local rollout receipt key")?;
    let plain = crate::keys::crypt(protected, false)?;
    let mut key = Zeroizing::new([0; 32]);
    ensure!(
        plain.len() == key.len(),
        "Invalid local rollout receipt key"
    );
    key.copy_from_slice(&plain);
    Ok(Some(key))
}

#[derive(Deserialize)]
struct Envelope<T> {
    version: u32,
    ok: bool,
    result: Option<T>,
}

pub(super) fn read<T: DeserializeOwned>(path: &Path, operation: &str) -> Result<T> {
    ensure!(
        path.metadata()
            .with_context(|| format!("Opening rollout receipt {}", path.display()))?
            .is_file(),
        "Choose a regular rollout receipt file"
    );
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("Opening rollout receipt {}", path.display()))?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_BYTES, "Rollout receipt exceeds 1 MiB");
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let reply: Envelope<T> = serde_json::from_slice(bytes)
        .with_context(|| format!("Reading the {operation} rollout receipt"))?;
    ensure!(
        reply.version == crate::control::VERSION && reply.ok,
        "Choose a successful {operation} rollout reply"
    );
    reply
        .result
        .with_context(|| format!("Choose the reply from an applied {operation} rollout"))
}

pub(super) fn check_catalog(recorded: &Path, current: &Path) -> Result<()> {
    ensure!(
        recorded == current
            || matches!(
                (recorded.canonicalize(), current.canonicalize()),
                (Ok(recorded), Ok(current)) if recorded == current
            ),
        "This rollout receipt is for a different profile catalog"
    );
    Ok(())
}

pub(super) fn write(path: &Path, report: &impl Serialize) -> Result<()> {
    let reply = crate::control::Reply::from_result(Ok(serde_json::to_value(report)?));
    let mut json = serde_json::to_string(&reply)?;
    json.push('\n');
    ensure!(json.len() <= MAX_BYTES, "Rollout receipt exceeds 1 MiB");
    crate::transcript::save(path, &json, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Barrier, thread};

    #[test]
    fn rollout_receipt_authentication_covers_kind_and_reviewed_payload() {
        let payload = ("Fleet", ["Build server", "Log server"]);
        let tag = seal(Kind::Dotfile, &payload).unwrap();
        let receipt = serde_json::to_vec(&tag).unwrap();
        let tag: Seal = serde_json::from_slice(&receipt).unwrap();
        verify(Kind::Dotfile, &payload, Some(&tag)).unwrap();
        assert!(verify(Kind::Dotfile, &payload, None).is_err());
        assert!(verify(Kind::Tool, &payload, Some(&tag)).is_err());
        assert!(
            verify(
                Kind::Dotfile,
                &("Fleet", ["Build server", "Cache server"]),
                Some(&tag)
            )
            .is_err()
        );
    }

    #[test]
    fn rollout_key_uses_dpapi_and_isolated_data_directories() {
        let data = tempfile::tempdir().unwrap();
        let other_data = tempfile::tempdir().unwrap();
        let path = data.path().join(KEY_FILE);
        assert!(key_in(data.path(), false).is_err());
        assert!(!path.exists());

        let key = key_in(data.path(), true).unwrap();
        let saved = fs::read(&path).unwrap();
        assert_eq!(&*key, &*key_in(data.path(), false).unwrap());
        assert_eq!(fs::read(&path).unwrap(), saved);
        assert_eq!(
            crate::keys::crypt(saved.strip_prefix(KEY_MAGIC).unwrap(), false)
                .unwrap()
                .as_slice(),
            &*key
        );

        let other_key = key_in(other_data.path(), true).unwrap();
        let payload = ["Fleet"];
        let tag = authentication_code(&*key, Kind::Tool, &payload)
            .unwrap()
            .finalize()
            .into_bytes();
        assert!(
            authentication_code(&*other_key, Kind::Tool, &payload)
                .unwrap()
                .verify_slice(&tag)
                .is_err()
        );
    }

    #[test]
    fn opening_a_just_published_key_waits_for_the_writers_handle() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(KEY_FILE);
        let mut staged = crate::control::security::private_tempfile(data.path()).unwrap();
        staged.write_all(b"fixture").unwrap();
        let mut publisher = Some(staged.persist_noclobber(&path).unwrap());
        let mut reader = open_key(&path, |_| {
            drop(
                publisher
                    .take()
                    .expect("only the first open should conflict"),
            );
        })
        .unwrap();
        assert!(publisher.is_none());
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"fixture");
    }

    #[test]
    fn opening_a_key_bounds_sharing_retries_and_never_waits_for_a_missing_file() {
        let data = tempfile::tempdir().unwrap();
        let path = data.path().join(KEY_FILE);
        let missing = open_key(&path, |_| panic!("missing keys need no retry")).unwrap_err();
        assert_eq!(missing.kind(), ErrorKind::NotFound);
        let _publisher = crate::control::security::private_tempfile(data.path())
            .unwrap()
            .persist_noclobber(&path)
            .unwrap();
        let mut delays = Vec::new();
        let error = open_key(&path, |delay| delays.push(delay.as_millis())).unwrap_err();
        assert_eq!(delays, [10, 25, 50]);
        assert_eq!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION.0 as i32));
    }

    #[test]
    fn concurrent_first_rollouts_use_the_same_receipt_key() {
        let data = tempfile::tempdir().unwrap();
        let start = Barrier::new(2);
        thread::scope(|scope| {
            let first = scope.spawn(|| {
                start.wait();
                key_in(data.path(), true).unwrap()
            });
            start.wait();
            let second = key_in(data.path(), true).unwrap();
            assert_eq!(&*first.join().unwrap(), &*second);
            assert_eq!(&*key_in(data.path(), false).unwrap(), &*second);
        });
    }
}
