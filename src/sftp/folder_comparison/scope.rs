use super::valid_comparison_file_path;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, iter};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FolderComparisonScope {
    pub path_prefixes: BTreeSet<String>,
    pub exclude_path_prefixes: BTreeSet<String>,
}

impl FolderComparisonScope {
    pub fn is_full(&self) -> bool {
        self.path_prefixes.is_empty() && self.exclude_path_prefixes.is_empty()
    }

    pub fn includes(&self, path: &str) -> bool {
        includes_path(&self.path_prefixes, &self.exclude_path_prefixes, path)
    }

    pub(in crate::sftp) fn validate(&self) -> Result<()> {
        let mut path_bytes = 0;
        for path in self.path_prefixes.iter().chain(&self.exclude_path_prefixes) {
            path_bytes += path.len();
            ensure!(
                path_bytes <= 1024 * 1024 && valid_comparison_file_path(path),
                "Invalid folder comparison scope path"
            );
        }
        Ok(())
    }

    pub(in crate::sftp) fn has_included_descendants(&self, path: &str) -> bool {
        if has_prefix(&self.exclude_path_prefixes, path) {
            return false;
        }
        let prefix = subtree_prefix(path);
        self.path_prefixes
            .range(prefix.clone()..)
            .take_while(|candidate| candidate.starts_with(&prefix))
            .any(|candidate| !has_prefix(&self.exclude_path_prefixes, candidate))
    }

    /// Every path selected by the requested scope must also be covered here.
    pub(in crate::sftp) fn covers(&self, requested: &Self) -> bool {
        let roots = requested
            .path_prefixes
            .iter()
            .map(String::as_str)
            .chain(requested.path_prefixes.is_empty().then_some(""));
        roots
            .filter(|path| !has_prefix(&requested.exclude_path_prefixes, path))
            .all(|path| self.covers_selected_subtree(requested, path))
    }

    /// Check coverage below a root that the requested scope includes.
    pub(in crate::sftp) fn covers_selected_subtree(&self, requested: &Self, path: &str) -> bool {
        if !self.includes(path) {
            return false;
        }
        let prefix = subtree_prefix(path);
        self.exclude_path_prefixes
            .range(prefix.clone()..)
            .take_while(|excluded| excluded.starts_with(&prefix))
            .all(|excluded| has_prefix(&requested.exclude_path_prefixes, excluded))
    }
}

pub(in crate::sftp) fn includes_path(
    included: &BTreeSet<String>,
    excluded: &BTreeSet<String>,
    path: &str,
) -> bool {
    (included.is_empty() || has_prefix(included, path)) && !has_prefix(excluded, path)
}

pub(in crate::sftp) fn path_prefixes(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .map(move |(index, _)| &path[..index])
        .chain(iter::once(path))
}

fn has_prefix(paths: &BTreeSet<String>, path: &str) -> bool {
    path_prefixes(path).any(|prefix| paths.contains(prefix))
}

fn subtree_prefix(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(included: &[&str], excluded: &[&str]) -> FolderComparisonScope {
        FolderComparisonScope {
            path_prefixes: included.iter().map(|path| (*path).into()).collect(),
            exclude_path_prefixes: excluded.iter().map(|path| (*path).into()).collect(),
        }
    }

    #[test]
    fn traversal_distinguishes_ancestors_from_siblings_and_exclusions() {
        let captured = scope(
            &["apps/service", "apps/unused"],
            &["apps/service/cache", "apps/unused"],
        );
        assert!(captured.has_included_descendants("apps"));
        assert!(!captured.includes("apps"));
        assert!(captured.includes("apps/service"));
        assert!(captured.includes("apps/service/config"));
        assert!(!captured.includes("apps/service/cache/file"));
        assert!(!captured.has_included_descendants("apps/unused"));
        assert!(!captured.has_included_descendants("app"));
        assert!(!captured.includes("apps/services"));
    }

    #[test]
    fn coverage_requires_all_requested_subtrees_and_their_effective_exclusions() {
        let captured = scope(&["apps/service"], &["apps/service/cache"]);
        assert!(captured.covers(&captured));
        assert!(captured.covers(&scope(&["apps/service/config"], &[])));
        assert!(!captured.covers(&scope(&["apps/service"], &[])));
        assert!(!captured.covers(&scope(&["apps"], &["apps/service/cache"])));
        assert!(!captured.covers(&FolderComparisonScope::default()));
        assert!(captured.covers(&scope(
            &["apps/service", "apps/other"],
            &["apps/service/cache", "apps/other"]
        )));
        assert!(scope(&[], &["cache"]).covers(&scope(&[], &["cache", "vendor"])));
        assert!(!scope(&[], &["cache"]).covers(&scope(&[], &["cache/tmp"])));
    }
}
