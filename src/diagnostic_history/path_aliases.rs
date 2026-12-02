use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{Win32::Storage::FileSystem::GetDriveTypeW, core::PCWSTR};

/// Resolve aliases once per catalog operation, leaving the original paths for reopening.
#[derive(Default)]
pub(super) struct PathAliases {
    resolved: HashMap<PathBuf, Option<PathBuf>>,
    local_drives: HashMap<u8, bool>,
}

impl PathAliases {
    pub(super) fn same(&mut self, left: &[PathBuf], right: &[PathBuf]) -> bool {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| left == right || self.same_resolved_path(left, right))
    }

    fn same_resolved_path(&mut self, left: &Path, right: &Path) -> bool {
        let drives = &mut self.local_drives;
        for path in [left, right] {
            if !self.resolved.contains_key(path) {
                let resolved = local_drive(path, drives)
                    .then(|| fs::canonicalize(path).ok())
                    .flatten();
                self.resolved.insert(path.to_path_buf(), resolved);
            }
        }
        self.resolved[left]
            .as_ref()
            .is_some_and(|left| self.resolved[right].as_ref() == Some(left))
    }
}

fn local_drive(path: &Path, drives: &mut HashMap<u8, bool>) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    *drives.entry(letter).or_insert_with(|| {
        let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
        // Skip UNC paths and mapped network drives during background catalog operations.
        matches!(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }, 2 | 3)
    })
}
