use super::*;
use crate::sftp::text_preview::{PreviewLimit, read_local_bytes};
use std::{io::Write, time::SystemTime};

const FORMAT: &str = "w11term-folder-reference";
const VERSION: u32 = 1;
// The scans allow 8 MiB of relative paths, which may double when escaped as JSON.
const LIMIT: PreviewLimit = PreviewLimit {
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

pub fn open_folder_reference(path: &Path) -> Result<FolderInventory> {
    let bytes = read_local_bytes(path, &LIMIT)?;
    let archive: Archive<Vec<(String, FolderEntry)>> =
        serde_json::from_slice(&bytes).context("Invalid saved folder reference")?;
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
    for (path, entry) in archive.entries {
        ensure!(
            entries.insert(path, entry).is_none(),
            "Duplicate path in saved folder reference"
        );
    }
    check_entries(&entries, archive.origin)?;
    Ok(FolderInventory {
        root: archive.root,
        origin: archive.origin,
        entries,
        saved_source: Some(archive.source),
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
    let source = match &inventory.saved_source {
        Some(source) => source.clone(),
        None => FolderReferenceSource {
            endpoint,
            saved_unix_seconds: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
        },
    };
    check_source(&inventory.root, inventory.origin, &source)?;
    check_entries(&inventory.entries, inventory.origin)?;
    let archive = Archive {
        format: FORMAT.into(),
        version: VERSION,
        source,
        root: inventory.root.clone(),
        origin: inventory.origin,
        entries: inventory.entries.iter().collect::<Vec<_>>(),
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
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            fs::write(&path, serde_json::to_vec(&invalid)?)?;
            assert!(open_folder_reference(&path).is_err(), "{field}");
        }
        fs::File::create(&path)?.set_len(LIMIT.bytes + 1)?;
        assert!(
            open_folder_reference(&path)
                .unwrap_err()
                .to_string()
                .contains("20 MiB")
        );
        Ok(())
    }
}
