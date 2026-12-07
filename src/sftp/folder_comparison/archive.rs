use super::*;
use crate::sftp::{
    deployment_settings::{DeploymentInput, open_referenced},
    text_preview::{PreviewLimit, read_local_bytes, read_local_handle},
};
use std::{borrow::Cow, io::Write, path::PathBuf, time::SystemTime};

const FORMAT: &str = "w11term-folder-reference";
const VERSION: u32 = 1;
// The scans allow 8 MiB of relative paths, which may double when escaped as JSON.
pub(in crate::sftp) const REFERENCE_LIMIT: PreviewLimit = PreviewLimit {
    bytes: 20 * 1024 * 1024,
    name: "Folder reference",
    limit: "the 20 MiB folder reference limit",
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct FolderReferenceSource {
    pub endpoint: Option<String>,
    pub saved_unix_seconds: u64,
}

#[derive(Deserialize, Serialize)]
struct Archive<T> {
    format: String,
    version: u32,
    source: FolderReferenceSource,
    root: String,
    origin: FolderOrigin,
    entries: T,
}

#[derive(Deserialize, Serialize)]
struct ArchiveEntry<'a> {
    #[serde(flatten)]
    metadata: FolderEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<Cow<'a, str>>,
}

pub fn open_folder_reference(path: &Path) -> Result<FolderInventory> {
    parse_folder_reference(&read_local_bytes(path, &REFERENCE_LIMIT)?)
}

fn open_folder_reference_with_digest(path: &Path) -> Result<(FolderInventory, String)> {
    let bytes = read_local_bytes(path, &REFERENCE_LIMIT)?;
    reference_with_digest(&bytes)
}

pub fn open_folder_reference_input(
    input: &DeploymentInput<PathBuf>,
) -> Result<(FolderInventory, String)> {
    match input {
        DeploymentInput::Selected(path) => open_folder_reference_with_digest(path),
        DeploymentInput::Referenced(path) => {
            let file = open_referenced(path)?;
            let size = file.metadata()?.len();
            reference_with_digest(&read_local_handle(file, size, &REFERENCE_LIMIT)?)
        }
    }
}

fn reference_with_digest(bytes: &[u8]) -> Result<(FolderInventory, String)> {
    let inventory = parse_folder_reference(bytes)?;
    Ok((inventory, digest_hex(Sha256::new_with_prefix(bytes))))
}

fn parse_folder_reference(bytes: &[u8]) -> Result<FolderInventory> {
    let archive: Archive<Vec<(String, ArchiveEntry<'static>)>> =
        serde_json::from_slice(bytes).context("Invalid saved folder reference")?;
    ensure!(
        archive.format == FORMAT,
        "Unrecognized folder reference format"
    );
    ensure!(
        archive.version == VERSION,
        "Unsupported folder reference version {}",
        archive.version,
    );
    check_source(&archive.root, archive.origin, &archive.source)?;
    ensure!(
        archive.entries.len() <= find::MAX_ENTRIES,
        "Too many folder reference entries"
    );
    let mut entries = BTreeMap::new();
    let mut sha256 = BTreeMap::new();
    for (path, entry) in archive.entries {
        if let Some(digest) = entry.sha256 {
            ensure!(
                entry.metadata.is_file(),
                "SHA-256 requires a regular file in the saved folder reference"
            );
            sha256.insert(
                path.clone(),
                normalize_sha256(&digest).context("Invalid saved folder SHA-256")?,
            );
        }
        ensure!(
            entries.insert(path, entry.metadata).is_none(),
            "Duplicate path in saved folder reference"
        );
    }
    check_entries(&entries, archive.origin)?;
    Ok(FolderInventory {
        root: archive.root,
        origin: archive.origin,
        entries,
        saved_source: Some(archive.source),
        sha256,
        inventory_scope: None,
    })
}

fn check_entries(entries: &BTreeMap<String, FolderEntry>, origin: FolderOrigin) -> Result<()> {
    ensure!(
        entries.len() <= find::MAX_ENTRIES,
        "Too many folder reference entries"
    );
    let mut path_bytes = 0;
    for (path, entry) in entries {
        path_bytes += path.len();
        ensure!(
            path_bytes <= directory::MAX_NAME_BYTES && valid_comparison_file_path(path),
            "Invalid relative path in saved folder reference"
        );
        ensure!(
            (entry.kind != 0 && entry.kind & !TYPE_MASK == 0)
                || (origin == FolderOrigin::Windows
                    && matches!(entry.kind, WINDOWS_REPARSE | WINDOWS_SPECIAL)),
            "Invalid entry type in saved folder reference"
        );
        ensure!(
            entry.is_file() || (entry.size.is_none() && entry.mtime.is_none()),
            "Unexpected file metadata in saved folder reference"
        );
        if let Some((parent, _)) = path.rsplit_once('/') {
            ensure!(
                entries
                    .get(parent)
                    .is_some_and(|entry| entry.kind == DIRECTORY),
                "Missing parent folder in saved folder reference"
            );
        }
    }
    Ok(())
}

pub fn write_folder_reference(
    output: impl Write,
    inventory: &FolderInventory,
    endpoint: Option<String>,
) -> Result<()> {
    ensure!(
        inventory.inventory_scope.is_none(),
        "A saved folder reference needs a complete inventory"
    );
    let source = match &inventory.saved_source {
        Some(source) => source.clone(),
        None => FolderReferenceSource {
            endpoint,
            saved_unix_seconds: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        },
    };
    check_source(&inventory.root, inventory.origin, &source)?;
    check_entries(&inventory.entries, inventory.origin)?;
    for (path, digest) in &inventory.sha256 {
        ensure!(
            inventory
                .entries
                .get(path)
                .is_some_and(|entry| entry.is_file()),
            "SHA-256 requires a regular file in the saved folder reference"
        );
        normalize_sha256(digest).context("Invalid saved folder SHA-256")?;
    }
    let archive = Archive {
        format: FORMAT.into(),
        version: VERSION,
        source,
        root: inventory.root.clone(),
        origin: inventory.origin,
        entries: inventory
            .entries
            .iter()
            .map(|(path, metadata)| {
                (
                    path,
                    ArchiveEntry {
                        metadata: *metadata,
                        sha256: inventory
                            .sha256
                            .get(path)
                            .map(|digest| Cow::Borrowed(digest.as_str())),
                    },
                )
            })
            .collect::<Vec<_>>(),
    };
    serde_json::to_writer(output, &archive).context("Writing the saved folder reference")
}

fn check_source(root: &str, origin: FolderOrigin, source: &FolderReferenceSource) -> Result<()> {
    let valid_root = match origin {
        FolderOrigin::Remote => {
            root.len() <= find::MAX_PATH_BYTES
                && (root == "/"
                    || root.strip_prefix('/').is_some_and(|path| {
                        !path.contains('\\')
                            && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
                    }))
        }
        FolderOrigin::Windows => root.len() <= 128 * 1024 && Path::new(root).is_absolute(),
    };
    ensure!(
        valid_root && !root.contains('\0'),
        "Invalid source path in saved folder reference"
    );
    ensure!(
        match (origin, source.endpoint.as_deref()) {
            (FolderOrigin::Remote, Some(endpoint)) => {
                !endpoint.is_empty()
                    && endpoint.len() <= find::MAX_PATH_BYTES
                    && !endpoint.contains('\0')
            }
            (FolderOrigin::Windows, None) => true,
            _ => false,
        },
        "Invalid endpoint in saved folder reference"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn saved_inventory_preserves_the_windows_baseline_after_source_changes() -> Result<()> {
        let state = tempfile::tempdir()?;
        let source = state.path().join("source");
        fs::create_dir(&source)?;
        let original = source.join("rules.txt");
        fs::write(&original, "old")?;
        let inventory = capture_local_folder(&source, &TransferCancel::default())?;
        let archive = state.path().join("baseline.w11folder");
        write_folder_reference(fs::File::create(&archive)?, &inventory, None)?;
        fs::write(&original, "longer replacement")?;

        let saved = open_folder_reference(&archive)?;
        assert_eq!(saved.root, inventory.root);
        assert_eq!(saved.entries, inventory.entries);
        assert!(saved.sha256.is_empty());
        assert!(
            saved
                .saved_source
                .as_ref()
                .is_some_and(|source| source.endpoint.is_none())
        );
        let report = compare(
            &saved,
            capture_local_folder(&source, &TransferCancel::default())?,
        );
        assert_eq!(report.metadata_changed, 1);
        assert_eq!(report.reference_saved_source, saved.saved_source);
        Ok(())
    }

    #[test]
    fn optional_digests_round_trip_with_saved_provenance() -> Result<()> {
        let state = tempfile::tempdir()?;
        let path = state.path().join("baseline.w11folder");
        let endpoint = "ops@baseline.example:22";
        let digest = "a".repeat(64);
        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "format": FORMAT,
                "version": VERSION,
                "origin": "Remote",
                "root": "/releases/current",
                "source": {"endpoint": endpoint, "saved_unix_seconds": 42},
                "entries": [["rules.txt", {"kind": REGULAR, "size": 3, "mtime": 123, "sha256": digest.to_uppercase()}]],
            }))?,
        )?;
        let saved = open_folder_reference(&path)?;
        assert_eq!(saved.sha256["rules.txt"], digest);
        let exported = state.path().join("again.w11folder");
        write_folder_reference(fs::File::create(&exported)?, &saved, None)?;
        let reopened = open_folder_reference(&exported)?;
        assert_eq!(reopened.sha256, saved.sha256);
        assert_eq!(reopened.saved_source, saved.saved_source);
        Ok(())
    }

    #[test]
    fn archive_rejects_other_formats_and_invalid_or_ambiguous_paths() -> Result<()> {
        let state = tempfile::tempdir()?;
        let path = state.path().join("invalid.w11folder");
        let entry = json!({"kind": REGULAR, "size": 3, "mtime": 123});
        let valid = json!({
            "format": FORMAT,
            "version": VERSION,
            "origin": "Remote",
            "root": "/etc",
            "source": {"endpoint": "test@host:22", "saved_unix_seconds": 42},
            "entries": [["rules.txt", entry]],
        });
        for (field, value) in [
            ("format", json!("invalid")),
            ("version", json!(2)),
            ("entries", json!([["../rules.txt", entry]])),
            (
                "entries",
                json!([["rules.txt", entry], ["rules.txt", entry]]),
            ),
            ("entries", json!([["missing-parent/rules.txt", entry]])),
            (
                "entries",
                json!([["rules.txt", {"kind": REGULAR, "sha256": "invalid"}]]),
            ),
            (
                "entries",
                json!([["folder", {"kind": DIRECTORY, "sha256": "a".repeat(64)}]]),
            ),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            fs::write(&path, serde_json::to_vec(&invalid)?)?;
            assert!(open_folder_reference(&path).is_err(), "{field}");
        }
        fs::File::create(&path)?.set_len(REFERENCE_LIMIT.bytes + 1)?;
        assert!(
            open_folder_reference(&path)
                .unwrap_err()
                .to_string()
                .contains("20 MiB")
        );
        Ok(())
    }
}
