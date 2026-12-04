use crate::sftp::{folder_check::Criteria, folder_comparison::scope::path_prefixes};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct PolicyAssessment {
    pub status: PolicyAssessmentStatus,
    pub findings: Vec<PolicyFinding>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyAssessmentStatus {
    Preserved,
    Weakened,
    ReviewRequired,
}

impl PolicyAssessmentStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preserved => "Policy checks preserved",
            Self::Weakened => "Policy checks weakened",
            Self::ReviewRequired => "Policy source changes need review",
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PolicyFinding {
    ChangeLimitIncreased { before: usize, after: usize },
    PathCoverageReduced,
    RequiredObservationReduced { count: usize },
    Sha256RequirementsRemoved { count: usize },
    SourceConstraintRemoved { field: &'static str },
    SourceConstraintReplaced { field: &'static str },
}

impl PolicyFinding {
    pub fn summary(&self) -> String {
        match self {
            Self::ChangeLimitIncreased { before, after } => {
                format!("Maximum changed paths increased from {before} to {after}")
            }
            Self::PathCoverageReduced => {
                "Some previously checked paths are outside the new scope".into()
            }
            Self::RequiredObservationReduced { count: 1 } => {
                "Evidence is no longer guaranteed for a previously required path prefix".into()
            }
            Self::RequiredObservationReduced { count } => {
                format!(
                    "Evidence is no longer guaranteed for {count} previously required path prefixes"
                )
            }
            Self::Sha256RequirementsRemoved { count: 1 } => {
                "One required SHA-256 check was removed".into()
            }
            Self::Sha256RequirementsRemoved { count } => {
                format!("{count} required SHA-256 checks were removed")
            }
            Self::SourceConstraintRemoved { field } => format!("{field} requirement removed"),
            Self::SourceConstraintReplaced { field } => format!("{field} requirement replaced"),
        }
    }
}

impl PolicyAssessment {
    pub(super) fn between(before: &Criteria, after: &Criteria) -> Self {
        let mut findings = Vec::new();
        if after.max_changed_paths > before.max_changed_paths {
            findings.push(PolicyFinding::ChangeLimitIncreased {
                before: before.max_changed_paths,
                after: after.max_changed_paths,
            });
        }
        if before.path_prefixes != after.path_prefixes
            || before.exclude_path_prefixes != after.exclude_path_prefixes
        {
            assess_scope(before, after, &mut findings);
        }
        let removed = before
            .require_matching_sha256
            .difference(&after.require_matching_sha256)
            .count();
        if removed != 0 {
            findings.push(PolicyFinding::Sha256RequirementsRemoved { count: removed });
        }
        for (field, old, new) in [
            (
                "Baseline root",
                &before.reference.root,
                &after.reference.root,
            ),
            (
                "Baseline SSH destination",
                &before.reference.destination,
                &after.reference.destination,
            ),
            ("Current root", &before.current.root, &after.current.root),
            (
                "Current SSH destination",
                &before.current.destination,
                &after.current.destination,
            ),
        ] {
            match (old, new) {
                (Some(_), None) => findings.push(PolicyFinding::SourceConstraintRemoved { field }),
                (Some(old), Some(new)) if old != new => {
                    findings.push(PolicyFinding::SourceConstraintReplaced { field });
                }
                _ => {}
            }
        }
        let status = if findings.is_empty() {
            PolicyAssessmentStatus::Preserved
        } else if findings
            .iter()
            .all(|finding| matches!(finding, PolicyFinding::SourceConstraintReplaced { .. }))
        {
            PolicyAssessmentStatus::ReviewRequired
        } else {
            PolicyAssessmentStatus::Weakened
        };
        Self { status, findings }
    }

    pub fn preserves_checks(&self) -> bool {
        self.status == PolicyAssessmentStatus::Preserved
    }
}

fn assess_scope(before: &Criteria, after: &Criteria, findings: &mut Vec<PolicyFinding>) {
    let before_scope = before.inventory_scope();
    let after_scope = after.inventory_scope();
    if !after_scope.covers(&before_scope) {
        findings.push(PolicyFinding::PathCoverageReduced);
    }
    if before.path_prefixes.is_empty() {
        return;
    }
    // Every explicit include prefix requires evidence in its subtree. Only
    // count a candidate prefix if its evidence would also be in the old scope.
    let mut observed: BTreeSet<_> = after
        .path_prefixes
        .iter()
        .filter(|path| {
            after_scope.includes(path) && before_scope.covers_selected_subtree(&after_scope, path)
        })
        .flat_map(|path| path_prefixes(path))
        .collect();
    // Passing a required digest also proves an observation of that path.
    observed.extend(
        after
            .require_matching_sha256
            .iter()
            .filter(|path| before_scope.includes(path))
            .flat_map(|path| path_prefixes(path)),
    );
    let count = before
        .path_prefixes
        .iter()
        .filter(|path| !observed.contains(path.as_str()))
        .count();
    if count != 0 {
        findings.push(PolicyFinding::RequiredObservationReduced { count });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(includes: &[&str], excludes: &[&str]) -> Criteria {
        Criteria {
            path_prefixes: includes.iter().map(|path| (*path).into()).collect(),
            exclude_path_prefixes: excludes.iter().map(|path| (*path).into()).collect(),
            ..Criteria::default()
        }
    }

    #[test]
    fn losing_covered_paths_uses_component_boundaries_and_effective_exclusions() {
        let before = scope(&["app"], &["app/cache"]);
        let excluded = scope(&["app"], &["app/cache", "app/config"]);
        let sibling = scope(&["application"], &[]);
        for candidate in [&excluded, &sibling] {
            let result = PolicyAssessment::between(&before, candidate);
            assert_eq!(result.status, PolicyAssessmentStatus::Weakened);
            assert!(
                result
                    .findings
                    .iter()
                    .any(|finding| matches!(finding, PolicyFinding::PathCoverageReduced))
            );
        }
        let redundant = scope(&["app", "app/config"], &["app/cache", "app/cache/tmp"]);
        assert!(PolicyAssessment::between(&before, &redundant).preserves_checks());
    }

    #[test]
    fn broader_scope_must_still_require_evidence_in_the_old_scope() {
        let before = scope(&["app"], &["app/cache"]);
        for after in [scope(&[], &[]), scope(&["app"], &[])] {
            let assessment = PolicyAssessment::between(&before, &after);
            assert_eq!(assessment.status, PolicyAssessmentStatus::Weakened);
            assert!(matches!(
                assessment.findings.as_slice(),
                [PolicyFinding::RequiredObservationReduced { count: 1 }]
            ));
        }
        let after = scope(&["app", "app/config"], &[]);
        assert!(PolicyAssessment::between(&before, &after).preserves_checks());
        let mut after = scope(&[], &[]);
        after
            .require_matching_sha256
            .insert("app/config/release".into());
        assert!(PolicyAssessment::between(&before, &after).preserves_checks());
    }

    #[test]
    fn source_replacement_requires_review_and_removal_weakens_the_policy() {
        let mut before = Criteria::default();
        before.current.root = Some("/approved".into());
        before.require_matching_sha256.insert("release".into());
        let mut after = before.clone();
        after.current.root = Some("/candidate".into());
        let assessment = PolicyAssessment::between(&before, &after);
        assert_eq!(assessment.status, PolicyAssessmentStatus::ReviewRequired);
        assert!(matches!(
            assessment.findings.as_slice(),
            [PolicyFinding::SourceConstraintReplaced {
                field: "Current root"
            }]
        ));
        after.current.root = None;
        after.require_matching_sha256.clear();
        let assessment = PolicyAssessment::between(&before, &after);
        assert_eq!(assessment.status, PolicyAssessmentStatus::Weakened);
        assert!(matches!(
            assessment.findings.as_slice(),
            [
                PolicyFinding::Sha256RequirementsRemoved { count: 1 },
                PolicyFinding::SourceConstraintRemoved {
                    field: "Current root"
                },
            ]
        ));
    }
}
