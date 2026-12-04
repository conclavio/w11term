use super::super::active;
use crate::sftp::{
    FolderChange, FolderEntry, FolderInventory, TransferCancel, folder_comparison::entry_change,
};
use anyhow::Result;
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct BaselineChanges {
    pub before_entries: usize,
    pub after_entries: usize,
    pub before_hashed_files: usize,
    pub after_hashed_files: usize,
    pub counts: Counts,
    pub paths: Vec<PathChange>,
}

#[derive(Default, Serialize)]
pub struct Counts {
    pub added: usize,
    pub removed: usize,
    pub types_changed: usize,
    pub metadata_changed: usize,
    pub needs_inspection: usize,
    pub sha256_changed: usize,
    pub sha256_added: usize,
    pub sha256_removed: usize,
}

#[derive(Serialize)]
pub struct PathChange {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_change: Option<FolderChange>,
    pub before: Option<FolderEntry>,
    pub after: Option<FolderEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256_change: Option<Sha256Change>,
}

#[derive(Serialize)]
pub struct Sha256Change {
    pub before: Option<String>,
    pub after: Option<String>,
}

impl BaselineChanges {
    pub(super) fn between(
        before: &FolderInventory,
        after: &FolderInventory,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let mut counts = Counts::default();
        let mut paths = Vec::new();
        let names: BTreeSet<_> = before.entries.keys().chain(after.entries.keys()).collect();
        for path in names {
            active(cancel)?;
            let previous = before.entries.get(path).copied();
            let current = after.entries.get(path).copied();
            let entry_change = match (previous, current) {
                (Some(previous), Some(current)) => match entry_change(previous, current) {
                    Some(FolderChange::Type)
                        if entry_change(current, previous) == Some(FolderChange::Unknown) =>
                    {
                        Some(FolderChange::Unknown)
                    }
                    change => change,
                },
                (Some(_), None) => Some(FolderChange::ReferenceOnly),
                (None, Some(_)) => Some(FolderChange::CurrentOnly),
                (None, None) => unreachable!("comparison paths come from the two baselines"),
            };
            match entry_change {
                Some(FolderChange::CurrentOnly) => counts.added += 1,
                Some(FolderChange::ReferenceOnly) => counts.removed += 1,
                Some(FolderChange::Type) => counts.types_changed += 1,
                Some(FolderChange::Metadata) => counts.metadata_changed += 1,
                Some(FolderChange::Unknown) => counts.needs_inspection += 1,
                None => {}
            }
            // A path added or removed already has an inventory finding. Digest
            // coverage changes here describe entries present on both sides.
            let previous_digest = before.sha256.get(path);
            let current_digest = after.sha256.get(path);
            let sha256_change = if previous.is_some() && current.is_some() {
                match (previous_digest, current_digest) {
                    (Some(before), Some(after)) if before != after => counts.sha256_changed += 1,
                    (None, Some(_)) => counts.sha256_added += 1,
                    (Some(_), None) => counts.sha256_removed += 1,
                    _ => {}
                }
                (previous_digest != current_digest).then(|| Sha256Change {
                    before: previous_digest.cloned(),
                    after: current_digest.cloned(),
                })
            } else {
                None
            };
            if entry_change.is_some() || sha256_change.is_some() {
                paths.push(PathChange {
                    path: path.clone(),
                    entry_change,
                    before: previous,
                    after: current,
                    before_sha256: previous_digest.cloned(),
                    after_sha256: current_digest.cloned(),
                    sha256_change,
                });
            }
        }
        Ok(Self {
            before_entries: before.entries.len(),
            after_entries: after.entries.len(),
            before_hashed_files: before.sha256.len(),
            after_hashed_files: after.sha256.len(),
            counts,
            paths,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::FolderOrigin;
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn a_windows_reparse_point_and_ssh_symlink_need_inspection_in_both_orders() {
        let inventory = |kind: u32, origin| FolderInventory {
            root: "/".into(),
            origin,
            entries: BTreeMap::from([(
                "link".into(),
                serde_json::from_value(json!({ "kind": kind })).unwrap(),
            )]),
            saved_source: None,
            sha256: BTreeMap::new(),
            inventory_scope: None,
        };
        let windows = inventory(1 << 31, FolderOrigin::Windows);
        let remote = inventory(0o120000, FolderOrigin::Remote);
        let cancel = TransferCancel::default();
        for (before, after) in [(&windows, &remote), (&remote, &windows)] {
            let diff = BaselineChanges::between(before, after, &cancel).unwrap();
            assert_eq!(diff.counts.needs_inspection, 1);
            assert_eq!(diff.counts.types_changed, 0);
            assert_eq!(diff.paths[0].entry_change, Some(FolderChange::Unknown));
        }
    }
}
