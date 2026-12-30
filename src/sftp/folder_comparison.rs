use super::*;
use std::collections::{BTreeMap, BTreeSet};

const TYPE_MASK: u32 = 0o170000;
const DIRECTORY: u32 = 0o040000;
const REGULAR: u32 = 0o100000;
const SYMBOLIC_LINK: u32 = 0o120000;
const WINDOWS_REPARSE: u32 = 1 << 31;
const WINDOWS_SPECIAL: u32 = 1 << 30;

mod archive;
mod local;
mod report;
pub(super) mod scope;
mod verify;
pub(super) use archive::REFERENCE_LIMIT;
pub use archive::{
    FolderReferenceSource, open_folder_reference, open_folder_reference_input,
    write_folder_reference,
};
pub use local::capture_local_folder;
pub(super) use report::REPORT_LIMIT;
pub use report::{
    FolderComparisonReport, FolderFileCheck, FolderReportEndpoint, write_folder_comparison_report,
};
pub use verify::{
    ComparedFolderText, ComparedRemoteContent, FILE_VERIFICATION_LIMIT, VerifiedFolderFile,
    valid_comparison_file_path, valid_folder_comparison_root,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum FolderOrigin {
    #[default]
    Remote,
    Windows,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FolderEntry {
    kind: u32,
    pub size: Option<u64>,
    pub mtime: Option<u32>,
}

impl FolderEntry {
    pub fn measured_file(size: u64) -> Self {
        Self {
            kind: REGULAR,
            size: Some(size),
            mtime: None,
        }
    }

    pub fn is_file(self) -> bool {
        self.kind == REGULAR
    }

    pub fn kind_label(self) -> &'static str {
        match self.kind {
            DIRECTORY => "Folder",
            REGULAR => "File",
            SYMBOLIC_LINK => "Symbolic link",
            WINDOWS_REPARSE => "Windows reparse point",
            _ => "Special entry",
        }
    }

    pub fn kind_key(self) -> &'static str {
        match self.kind {
            DIRECTORY => "directory",
            REGULAR => "file",
            SYMBOLIC_LINK => "symbolic_link",
            WINDOWS_REPARSE => "windows_reparse_point",
            0o010000 => "fifo",
            0o020000 => "character_device",
            0o060000 => "block_device",
            0o140000 => "socket",
            _ => "special",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct FolderInventory {
    pub root: String,
    #[serde(default)]
    pub origin: FolderOrigin,
    pub entries: BTreeMap<String, FolderEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_source: Option<FolderReferenceSource>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sha256: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory_scope: Option<scope::FolderComparisonScope>,
}

#[derive(Default)]
pub(super) struct InventoryBuilder {
    entries: BTreeMap<String, FolderEntry>,
    path_bytes: usize,
}

impl InventoryBuilder {
    pub(super) fn insert(&mut self, path: &str, attrs: &FileAttributes) -> Result<()> {
        let kind = attrs.permissions.unwrap_or_default() & TYPE_MASK;
        ensure!(kind != 0, "The server did not report the type of {path}");
        let entry = FolderEntry {
            kind,
            size: attrs.size.filter(|_| kind == REGULAR),
            mtime: attrs.mtime.filter(|_| kind == REGULAR),
        };
        self.insert_entry(path, entry)
    }

    fn insert_entry(&mut self, path: &str, entry: FolderEntry) -> Result<()> {
        self.path_bytes += path.len();
        ensure!(
            self.path_bytes <= directory::MAX_NAME_BYTES,
            "The folder inventory exceeded the path size limit"
        );
        ensure!(
            self.entries.insert(path.to_owned(), entry).is_none(),
            "The server returned a duplicate folder entry for {path}"
        );
        Ok(())
    }

    pub(super) fn finish(self, root: String, origin: FolderOrigin) -> FolderInventory {
        FolderInventory {
            root,
            origin,
            entries: self.entries,
            saved_source: None,
            sha256: BTreeMap::new(),
            inventory_scope: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum FolderChange {
    ReferenceOnly,
    CurrentOnly,
    Type,
    Metadata,
    Unknown,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct FolderDifference {
    pub path: String,
    pub change: FolderChange,
    pub reference: Option<FolderEntry>,
    pub current: Option<FolderEntry>,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct FolderMatchedFile {
    pub path: String,
    pub reference: FolderEntry,
    pub current: FolderEntry,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct FolderComparison {
    pub reference_root: String,
    #[serde(default)]
    pub reference_origin: FolderOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_saved_source: Option<FolderReferenceSource>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reference_sha256: BTreeMap<String, String>,
    pub current_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory_scope: Option<scope::FolderComparisonScope>,
    pub reference_only: usize,
    pub current_only: usize,
    pub types_changed: usize,
    pub metadata_changed: usize,
    pub unknown: usize,
    pub matching: usize,
    pub differences: Vec<FolderDifference>,
    #[serde(default)]
    pub matching_files: Vec<FolderMatchedFile>,
}

pub(super) fn entry_change(reference: FolderEntry, current: FolderEntry) -> Option<FolderChange> {
    if reference.kind == WINDOWS_REPARSE && current.kind == SYMBOLIC_LINK {
        return Some(FolderChange::Unknown);
    }
    if reference.kind != current.kind {
        return Some(FolderChange::Type);
    }
    match reference.kind {
        DIRECTORY => None,
        REGULAR => {
            let size = reference.size.zip(current.size);
            let mtime = reference.mtime.zip(current.mtime);
            if size.is_some_and(|(before, after)| before != after)
                || mtime.is_some_and(|(before, after)| before != after)
            {
                Some(FolderChange::Metadata)
            } else if size.is_none() || mtime.is_none() {
                Some(FolderChange::Unknown)
            } else {
                None
            }
        }
        _ => Some(FolderChange::Unknown),
    }
}

impl Engine {
    pub(super) async fn reveal_compared_entry(
        &self,
        path: &str,
        expected: FolderEntry,
        cancel: Option<&TransferCancel>,
    ) -> Result<Value> {
        ensure!(
            !cancel.is_some_and(TransferCancel::is_cancelled),
            "Remote entry lookup cancelled"
        );
        ensure!(
            path.len() <= find::MAX_PATH_BYTES,
            "The remote entry path is too long"
        );
        let (parent, name) = self.checked_source_folder(path).await?;
        let live = self
            .raw
            .lstat(path)
            .await
            .context("The remote entry is no longer available. Run the scan again")?;
        ensure!(
            live.attrs
                .permissions
                .is_some_and(|mode| mode & TYPE_MASK == expected.kind),
            "The remote entry type changed or could not be verified. Run the scan again"
        );
        let entries = self.read_directory(parent, cancel, true).await?;
        let mut matches = entries.iter().filter(|entry| entry.filename == name);
        ensure!(
            matches.next().is_some_and(|entry| {
                entry.attrs.permissions.is_none_or(|mode| {
                    let kind = mode & TYPE_MASK;
                    kind == 0 || kind == expected.kind
                })
            }) && matches.next().is_none(),
            "The remote entry changed while listing its folder. Run the scan again"
        );
        ensure!(
            self.canonical_remote_path(parent).await? == parent,
            "The containing folder changed. Run the scan again"
        );
        Ok(json!({"directory": parent, "selected": name, "entries": entries}))
    }
}

pub(crate) fn compare(reference: &FolderInventory, current: FolderInventory) -> FolderComparison {
    let mut report = FolderComparison {
        reference_root: reference.root.clone(),
        reference_origin: reference.origin,
        reference_saved_source: reference.saved_source.clone(),
        reference_sha256: reference.sha256.clone(),
        current_root: current.root,
        inventory_scope: current.inventory_scope,
        ..Default::default()
    };
    let paths: BTreeSet<_> = reference
        .entries
        .keys()
        .chain(current.entries.keys())
        .collect();
    for path in paths {
        if report
            .inventory_scope
            .as_ref()
            .is_some_and(|scope| !scope.includes(path))
        {
            continue;
        }
        let before = reference.entries.get(path).copied();
        let after = current.entries.get(path).copied();
        let change = match (before, after) {
            (Some(before), Some(after)) => entry_change(before, after),
            (Some(_), None) => Some(FolderChange::ReferenceOnly),
            (None, Some(_)) => Some(FolderChange::CurrentOnly),
            (None, None) => unreachable!("comparison paths come from the two inventories"),
        };
        let Some(change) = change else {
            report.matching += 1;
            if let (Some(reference), Some(current)) = (before, after)
                && reference.is_file()
            {
                report.matching_files.push(FolderMatchedFile {
                    path: path.clone(),
                    reference,
                    current,
                });
            }
            continue;
        };
        match change {
            FolderChange::ReferenceOnly => report.reference_only += 1,
            FolderChange::CurrentOnly => report.current_only += 1,
            FolderChange::Type => report.types_changed += 1,
            FolderChange::Metadata => report.metadata_changed += 1,
            FolderChange::Unknown => report.unknown += 1,
        }
        report.differences.push(FolderDifference {
            path: path.clone(),
            change,
            reference: before,
            current: after,
        });
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_metadata_does_not_mask_a_known_difference_or_prove_a_match() {
        let file = FolderEntry {
            kind: REGULAR,
            size: Some(4),
            mtime: Some(7),
        };
        let partial = FolderEntry {
            mtime: None,
            ..file
        };
        assert_eq!(entry_change(file, file), None);
        assert_eq!(entry_change(file, partial), Some(FolderChange::Unknown));
        assert_eq!(
            entry_change(
                file,
                FolderEntry {
                    size: Some(5),
                    ..partial
                }
            ),
            Some(FolderChange::Metadata)
        );
        let link = FolderEntry {
            kind: SYMBOLIC_LINK,
            size: None,
            mtime: None,
        };
        assert_eq!(entry_change(link, link), Some(FolderChange::Unknown));
        assert_eq!(entry_change(file, link), Some(FolderChange::Type));
    }

    #[test]
    fn comparison_keeps_every_difference_in_path_order() {
        let reference = InventoryBuilder::default().finish("/a".into(), FolderOrigin::Remote);
        let mut builder = InventoryBuilder::default();
        let attrs = FileAttributes {
            permissions: Some(REGULAR),
            ..Default::default()
        };
        for index in 0..250 {
            builder.insert(&format!("file{index:03}"), &attrs).unwrap();
        }
        let report = compare(
            &reference,
            builder.finish("/b".into(), FolderOrigin::Remote),
        );
        assert_eq!(report.current_only, 250);
        assert_eq!(report.differences.len(), 250);
        assert_eq!(report.differences[0].path, "file000");
        assert_eq!(report.differences[249].path, "file249");
    }

    #[test]
    fn matching_file_rows_include_only_regular_files_with_complete_metadata() {
        let mut before = InventoryBuilder::default();
        let mut after = InventoryBuilder::default();
        let attrs = FileAttributes {
            permissions: Some(REGULAR),
            size: Some(4),
            mtime: Some(10),
            ..Default::default()
        };
        let directory = FileAttributes {
            permissions: Some(DIRECTORY),
            ..Default::default()
        };
        let missing = FileAttributes {
            mtime: None,
            ..attrs.clone()
        };
        for inventory in [&mut before, &mut after] {
            inventory.insert("nested", &directory).unwrap();
            inventory.insert("nested/known.txt", &attrs).unwrap();
            inventory.insert("nested/unknown.txt", &missing).unwrap();
        }
        let report = compare(
            &before.finish("/before".into(), FolderOrigin::Remote),
            after.finish("/after".into(), FolderOrigin::Remote),
        );
        assert_eq!(report.matching, 2);
        assert_eq!(report.matching_files.len(), 1);
        assert_eq!(report.matching_files[0].path, "nested/known.txt");
        assert_eq!(report.differences[0].change, FolderChange::Unknown);
    }
}
