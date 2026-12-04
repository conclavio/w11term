use crate::sftp::folder_check::{Criteria, SourcePolicy};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct PolicyChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_changed_paths: Option<ValueChange<usize>>,
    #[serde(skip_serializing_if = "PathChanges::is_empty")]
    pub path_prefixes: PathChanges,
    #[serde(skip_serializing_if = "PathChanges::is_empty")]
    pub exclude_path_prefixes: PathChanges,
    #[serde(skip_serializing_if = "PathChanges::is_empty")]
    pub require_matching_sha256: PathChanges,
    #[serde(skip_serializing_if = "SourceChanges::is_empty")]
    pub reference: SourceChanges,
    #[serde(skip_serializing_if = "SourceChanges::is_empty")]
    pub current: SourceChanges,
}

#[derive(Serialize)]
pub struct ValueChange<T> {
    pub before: T,
    pub after: T,
}

impl<T: PartialEq + Clone> ValueChange<T> {
    fn between(before: &T, after: &T) -> Option<Self> {
        (before != after).then(|| Self {
            before: before.clone(),
            after: after.clone(),
        })
    }
}

#[derive(Serialize)]
pub struct PathChanges {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

impl PathChanges {
    fn between(before: &BTreeSet<String>, after: &BTreeSet<String>) -> Self {
        Self {
            added: after.difference(before).cloned().collect(),
            removed: before.difference(after).cloned().collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty()
    }
}

#[derive(Serialize)]
pub struct SourceChanges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<ValueChange<Option<String>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<ValueChange<Option<String>>>,
}

impl SourceChanges {
    fn between(before: &SourcePolicy, after: &SourcePolicy) -> Self {
        let SourcePolicy { root, destination } = before;
        Self {
            root: ValueChange::between(root, &after.root),
            destination: ValueChange::between(destination, &after.destination),
        }
    }

    fn is_empty(&self) -> bool {
        self.root.is_none() && self.destination.is_none()
    }
}

impl PolicyChanges {
    pub(super) fn between(before: &Criteria, after: &Criteria) -> Option<Self> {
        if before == after {
            return None;
        }
        let Criteria {
            max_changed_paths,
            path_prefixes,
            exclude_path_prefixes,
            require_matching_sha256,
            reference,
            current,
        } = before;
        Some(Self {
            max_changed_paths: ValueChange::between(max_changed_paths, &after.max_changed_paths),
            path_prefixes: PathChanges::between(path_prefixes, &after.path_prefixes),
            exclude_path_prefixes: PathChanges::between(
                exclude_path_prefixes,
                &after.exclude_path_prefixes,
            ),
            require_matching_sha256: PathChanges::between(
                require_matching_sha256,
                &after.require_matching_sha256,
            ),
            reference: SourceChanges::between(reference, &after.reference),
            current: SourceChanges::between(current, &after.current),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_ordered_path_changes_and_distinguishes_adding_and_removing_source_constraints() {
        let before = Criteria {
            max_changed_paths: 4,
            path_prefixes: ["app", "retired"].map(String::from).into(),
            exclude_path_prefixes: ["app/cache", "retired/tmp"].map(String::from).into(),
            require_matching_sha256: ["app/version", "app/removed"].map(String::from).into(),
            reference: SourcePolicy {
                root: Some("/previous".into()),
                destination: None,
            },
            current: SourcePolicy {
                root: Some("/release".into()),
                destination: Some("ops@old.example:22".into()),
            },
        };
        let after = Criteria {
            max_changed_paths: 2,
            path_prefixes: ["app", "zeta", "alpha"].map(String::from).into(),
            exclude_path_prefixes: ["app/tmp", "app/cache"].map(String::from).into(),
            require_matching_sha256: ["app/version", "app/fresh"].map(String::from).into(),
            reference: SourcePolicy {
                root: None,
                destination: Some("ops@baseline.example:22".into()),
            },
            current: SourcePolicy {
                root: Some("/release".into()),
                destination: Some("ops@new.example:22".into()),
            },
        };
        assert!(PolicyChanges::between(&before, &before).is_none());
        let changes = PolicyChanges::between(&before, &after).unwrap();
        assert_eq!(
            serde_json::to_value(changes).unwrap(),
            json!({
                "max_changed_paths": { "before": 4, "after": 2 },
                "path_prefixes": { "added": ["alpha", "zeta"], "removed": ["retired"] },
                "exclude_path_prefixes": { "added": ["app/tmp"], "removed": ["retired/tmp"] },
                "require_matching_sha256": { "added": ["app/fresh"], "removed": ["app/removed"] },
                "reference": {
                    "root": { "before": "/previous", "after": null },
                    "destination": { "before": null, "after": "ops@baseline.example:22" }
                },
                "current": {
                    "destination": { "before": "ops@old.example:22", "after": "ops@new.example:22" }
                }
            })
        );
    }
}
