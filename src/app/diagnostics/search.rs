use super::*;
use command_palette::{CommandId, Row, query::Query};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeploymentInput {
    EarlierEvidence,
    SettingsPackage,
}

impl DeploymentInput {
    fn path(self, artifact: &Artifact) -> Option<&Path> {
        let kind = match self {
            Self::EarlierEvidence => Kind::DeploymentEvidence,
            Self::SettingsPackage => Kind::DeploymentSettingsPackage,
        };
        match artifact.paths.as_slice() {
            [path] if artifact.kind == kind => Some(path),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::app) enum HistorySearch<'a> {
    Open,
    Baseline,
    Candidate(&'a Arc<Entry>),
    Deployment(TabId, u64, DeploymentInput),
}

impl HistorySearch<'_> {
    fn result_id(self, entry: &Arc<Entry>) -> Option<CommandId> {
        Some(match self {
            Self::Open => CommandId::OpenHistoryDiagnostic(entry.clone()),
            Self::Baseline
                if entry.artifact.kind.supports_comparison()
                    && entry.artifact.packet_excerpt_pair().is_none() =>
            {
                CommandId::ChooseDiagnosticBaseline(entry.clone())
            }
            Self::Candidate(before) if can_compare_history(&before.artifact, &entry.artifact) => {
                CommandId::CompareHistoryDiagnostics([before.clone(), entry.clone()])
            }
            Self::Deployment(tab, revision, input) if input.path(&entry.artifact).is_some() => {
                CommandId::UseDeploymentInput(tab, revision, input, entry.clone())
            }
            _ => return None,
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn use_deployment_input_from_history(
        &mut self,
        tab: TabId,
        revision: u64,
        input: DeploymentInput,
        artifact: &Artifact,
        ctx: &ComponentContext<Self>,
    ) {
        if let Some(path) = self
            .history_diagnostic(artifact)
            .and_then(|entry| input.path(&entry.artifact).map(Path::to_path_buf))
        {
            match input {
                DeploymentInput::EarlierEvidence => {
                    self.apply_earlier_deployment(tab, revision, path)
                }
                DeploymentInput::SettingsPackage => {
                    self.restore_deployment_package(tab, revision, path, None, ctx);
                }
            }
        }
    }

    pub(in crate::app) fn saved_diagnostic_rows(
        &self,
        query: &str,
        scope: HistorySearch<'_>,
    ) -> Vec<Row> {
        let history = &self.diagnostics_recent;
        if history.pending || history.catalog_error.is_some() {
            return Vec::new();
        }
        if let HistorySearch::Candidate(before) = scope
            && self.history_diagnostic(&before.artifact).is_none()
        {
            return Vec::new();
        }
        search_rows(
            history.entries.iter().map(|row| &row.entry),
            history.comparisons.iter().map(|row| &row.comparison),
            query,
            scope,
        )
    }

    pub(in crate::app) fn saved_diagnostic_search_status(&self) -> Option<&str> {
        let history = &self.diagnostics_recent;
        if history.pending {
            return Some("Loading saved diagnostics…");
        }
        history.catalog_error.as_deref()
    }
}

pub(in crate::app) fn baseline_caption(entry: &Entry) -> String {
    format!("Baseline · {}", artifact_filename(&entry.artifact))
}

fn search_rows<'a>(
    entries: impl Iterator<Item = &'a Arc<Entry>>,
    comparisons: impl Iterator<Item = &'a Arc<SavedComparison>>,
    query: &str,
    scope: HistorySearch<'_>,
) -> Vec<Row> {
    let pattern = Query::names_and_details(query);
    let mut matches: Vec<_> = entries
        .filter_map(|entry| {
            let id = scope.result_id(entry)?;
            let artifact = &entry.artifact;
            let label = artifact_filename(artifact);
            let kind = artifact_kind(artifact);
            let state = if entry.pinned { "Pinned" } else { "Recent" };
            let location = artifact_location(artifact);
            let fields = [
                (label.as_str(), true),
                (kind, false),
                (state, false),
                (location.as_str(), false),
            ]
            .into_iter()
            .map(|(text, fuzzy)| (Cow::Borrowed(text), fuzzy))
            .chain(
                artifact
                    .paths
                    .iter()
                    .chain(&entry.capture_report)
                    .map(|path| (path.to_string_lossy(), false)),
            );
            let rank = pattern.rank_text_fields(fields)?;
            let chord = triage::display_output(&format!("{kind} · {state} · {location}"));
            Some((
                rank,
                Row {
                    id,
                    label,
                    chord,
                    enabled: true,
                },
            ))
        })
        .collect();
    // Whole comparisons can be reopened, but can never stand in for one
    // source in a new comparison or a deployment review.
    if matches!(scope, HistorySearch::Open) {
        matches.extend(
            comparison_labels(comparisons)
                .into_iter()
                .filter_map(|(pair, label)| {
                    let kind = comparison_kind(pair.kind);
                    let paths = pair
                        .sides
                        .iter()
                        .flatten()
                        .chain(pair.capture_reports.iter().flatten());
                    let fields = [
                        (label.as_str(), true),
                        (kind, false),
                        ("Recent comparison", false),
                        ("Comparison", false),
                    ]
                    .into_iter()
                    .map(|(text, fuzzy)| (Cow::Borrowed(text), fuzzy))
                    .chain(paths.flat_map(|path| {
                        let name = path.file_name().unwrap_or(path.as_os_str());
                        [
                            (name.to_string_lossy(), true),
                            (path.to_string_lossy(), false),
                        ]
                    }));
                    let rank = pattern.rank_text_fields(fields)?;
                    Some((
                        rank,
                        Row {
                            id: CommandId::OpenHistoryComparison(pair.clone()),
                            label,
                            chord: format!("{kind} · Recent comparison"),
                            enabled: true,
                        },
                    ))
                }),
        );
    }
    // Stable sorting keeps single files first on a tie and retains MRU order.
    matches.sort_by_key(|(rank, _)| *rank);
    matches.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_input_search_keeps_each_kind_and_the_originating_review() {
        let root = std::path::absolute("saved diagnostics").unwrap();
        let entry = |kind, filename, pinned| {
            Arc::new(Entry {
                artifact: Artifact {
                    kind,
                    paths: vec![root.join(filename)],
                },
                pinned,
                capture_report: None,
            })
        };
        let before = entry(Kind::DeploymentEvidence, "first rollout.zip", true);
        let after = entry(Kind::DeploymentEvidence, "second rollout.zip", false);
        let package = entry(
            Kind::DeploymentSettingsPackage,
            "fleet rollout.w11rollout",
            true,
        );
        let entries = [
            before.clone(),
            entry(
                Kind::DeploymentComparisonBundle,
                "rollout.w11deployment",
                true,
            ),
            entry(Kind::CpuProfile, "rollout.folded", true),
            package.clone(),
            after.clone(),
        ];
        let search = |query, input| {
            search_rows(
                entries.iter(),
                [].iter(),
                query,
                HistorySearch::Deployment(41, 7, input),
            )
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>()
        };
        let evidence = DeploymentInput::EarlierEvidence;
        let settings = DeploymentInput::SettingsPackage;
        let expected_before = CommandId::UseDeploymentInput(41, 7, evidence, before);
        let expected_after = CommandId::UseDeploymentInput(41, 7, evidence, after);
        assert_eq!(
            search("", evidence),
            [expected_before.clone(), expected_after.clone()]
        );
        assert_eq!(search("rollout pinned", evidence), [expected_before]);
        assert_eq!(search("second .zip$", evidence), [expected_after]);
        assert!(search(".w11deployment$", evidence).is_empty());
        assert_eq!(
            search("rollout pinned .w11rollout$", settings),
            [CommandId::UseDeploymentInput(41, 7, settings, package)],
        );
        assert!(search(".zip$", settings).is_empty());
    }

    #[test]
    fn finds_pinned_pairs_by_title_kind_or_member_and_split_traces_by_pid() {
        let root = std::path::absolute("saved diagnostics").unwrap();
        let pair = Arc::new(Entry {
            artifact: Artifact {
                kind: Kind::PacketCapture,
                paths: [
                    "Copied packet pair/before.pcap",
                    "Copied packet pair/after.pcapng",
                ]
                .map(|path| root.join(path))
                .to_vec(),
            },
            pinned: true,
            capture_report: None,
        });
        let split = Arc::new(Entry {
            artifact: Artifact {
                kind: Kind::SyscallTrace,
                paths: ["capture/run.11", "capture/run.29"]
                    .map(|path| root.join(path))
                    .to_vec(),
            },
            pinned: false,
            capture_report: None,
        });
        let entries = [pair, split];
        let results = |query| {
            search_rows(entries.iter(), [].iter(), query, HistorySearch::Open)
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        let pair = CommandId::OpenHistoryDiagnostic(entries[0].clone());
        let split = CommandId::OpenHistoryDiagnostic(entries[1].clone());
        assert_eq!(results(""), [pair.clone(), split.clone()]);
        assert_eq!(
            results(r"cpdpr ^packet\ excerpts$ pinned").as_slice(),
            std::slice::from_ref(&pair),
        );
        assert_eq!(results("after.pcapng$ !recent"), [pair]);
        assert_eq!(results("run.29$ 'syscall'"), [split]);
        assert!(results("after.pcapng$ !pinned").is_empty());
    }

    #[test]
    fn comparison_matches_distinct_compatible_sources_in_selection_order() {
        let root = std::path::absolute("saved diagnostics").unwrap();
        let entry = |kind, names: &[&str]| {
            Arc::new(Entry {
                artifact: Artifact {
                    kind,
                    paths: names.iter().map(|name| root.join(name)).collect(),
                },
                pinned: false,
                capture_report: None,
            })
        };
        let before = entry(Kind::PacketCapture, &["network before.pcap"]);
        let after = entry(Kind::PacketCapture, &["network after.pcapng"]);
        let pair = entry(
            Kind::PacketCapture,
            &["test/before.pcap", "test/after.pcapng"],
        );
        let trace = entry(Kind::SyscallTrace, &["working.11", "working.22"]);
        let entries = [before.clone(), after.clone(), pair, trace.clone()];
        let results = |query, scope| {
            search_rows(entries.iter(), [].iter(), query, scope)
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            results("", HistorySearch::Baseline),
            [&before, &after, &trace]
                .map(|entry| CommandId::ChooseDiagnosticBaseline(entry.clone())),
        );
        assert_eq!(
            results("after.pcapng$", HistorySearch::Candidate(&before)),
            [CommandId::CompareHistoryDiagnostics([
                before.clone(),
                after
            ])],
        );
        assert!(results("before", HistorySearch::Candidate(&before)).is_empty());
        assert!(results("", HistorySearch::Candidate(&trace)).is_empty());
    }

    #[test]
    fn saved_diagnostic_search_finds_ordered_pairs_even_without_individual_history_entries() {
        let before = vec![
            std::path::PathBuf::from("january/baseline.1"),
            "january/child.29".into(),
        ];
        let after = vec![std::path::PathBuf::from("february/changed.2")];
        let pair = Arc::new(SavedComparison {
            kind: Kind::SyscallTrace,
            sides: [before.clone(), after.clone()],
            capture_reports: [Some("reports/working.json".into()), None],
        });
        let reverse = Arc::new(SavedComparison {
            kind: Kind::SyscallTrace,
            sides: [after, before.clone()],
            capture_reports: [None, Some("reports/working.json".into())],
        });
        let pairs = [pair.clone(), reverse.clone()];
        let baseline = Arc::new(Entry {
            artifact: Artifact {
                kind: pair.kind,
                paths: before,
            },
            pinned: true,
            capture_report: None,
        });
        let search = |query, scope| search_rows([].iter(), pairs.iter(), query, scope);
        let rows = search(
            "comparison ^child.29$ february working.json$",
            HistorySearch::Open,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, CommandId::OpenHistoryComparison(pair));
        assert_eq!(rows[0].label, "baseline.1 (+1) → changed.2");
        assert_eq!(rows[0].chord, "Syscall traces · Recent comparison");
        assert_eq!(rows[1].id, CommandId::OpenHistoryComparison(reverse));
        assert_eq!(rows[1].label, "changed.2 → baseline.1 (+1)");
        assert!(search("comparison !february", HistorySearch::Open).is_empty());
        for scope in [
            HistorySearch::Baseline,
            HistorySearch::Candidate(&baseline),
            HistorySearch::Deployment(1, 2, DeploymentInput::EarlierEvidence),
        ] {
            assert!(search("", scope).is_empty());
        }
    }

    #[test]
    fn saved_diagnostic_search_disambiguates_runs_with_the_same_two_filenames() {
        let pairs = ["January", "February"].map(|month| {
            Arc::new(SavedComparison {
                kind: Kind::CpuProfile,
                sides: ["before", "after"]
                    .map(|name| vec![format!("{month}/{name}.folded").into()]),
                capture_reports: [None, None],
            })
        });
        let search = |query| search_rows([].iter(), pairs.iter(), query, HistorySearch::Open);
        let rows = search("^comparison$ before after");
        assert_eq!(rows.len(), 2);
        assert!(rows[0].label.contains("January/"));
        assert!(rows[1].label.contains("February/"));
        assert_eq!(search("February")[0].label, rows[1].label);
    }

    #[test]
    fn saved_diagnostic_search_keeps_individual_files_first_and_distinguishes_equal_names() {
        let pair = Arc::new(SavedComparison {
            kind: Kind::CpuProfile,
            sides: [
                vec!["dev/perf.folded".into()],
                vec!["test/perf.folded".into()],
            ],
            capture_reports: [None, None],
        });
        let file = Arc::new(Entry {
            artifact: Artifact {
                kind: pair.kind,
                paths: pair.sides[0].clone(),
            },
            pinned: true,
            capture_report: None,
        });
        let rows = search_rows(
            [&file].into_iter(),
            [&pair].into_iter(),
            "",
            HistorySearch::Open,
        );
        assert_eq!(rows[0].id, CommandId::OpenHistoryDiagnostic(file));
        assert_eq!(rows[1].label, "dev/perf.folded → test/perf.folded");
    }
}
