use super::*;
use command_palette::{CommandId, Row, query::Query};
use std::borrow::Cow;

impl TerminalApp {
    pub(in crate::app) fn saved_diagnostic_rows(&self, query: &str) -> Vec<Row> {
        let history = &self.diagnostics_recent;
        if history.pending || history.catalog_error.is_some() {
            return Vec::new();
        }
        search_rows(history.entries.iter().map(|row| &row.entry), query)
    }

    pub(in crate::app) fn saved_diagnostic_search_status(&self) -> Option<&str> {
        let history = &self.diagnostics_recent;
        if history.pending {
            return Some("Loading saved diagnostics…");
        }
        history.catalog_error.as_deref()
    }
}

fn search_rows<'a>(entries: impl Iterator<Item = &'a Arc<Entry>>, query: &str) -> Vec<Row> {
    let pattern = Query::names_and_details(query);
    let mut matches: Vec<_> = entries
        .filter_map(|entry| {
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
                    id: CommandId::OpenHistoryDiagnostic(entry.clone()),
                    label,
                    chord,
                    enabled: true,
                },
            ))
        })
        .collect();
    matches.sort_by_key(|(rank, _)| *rank);
    matches.into_iter().map(|(_, row)| row).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
            search_rows(entries.iter(), query)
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
}
