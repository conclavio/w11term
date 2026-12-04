use super::{
    BaselineChanges, Comparison, EarlierChange, Inspection, PolicyChanges, ValueChange,
    policy::SourceChanges,
};
use crate::{
    diagnostic_text::{markdown_literal, safe_text},
    sftp::{FolderChange, FolderEntry, TransferCancel},
};
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};

impl Comparison {
    /// Write a review of both verified packages and all recorded differences.
    pub fn write_markdown(
        &self,
        output: impl Write,
        sources: [&Path; 2],
        cancel: &TransferCancel,
    ) -> io::Result<()> {
        active(cancel)?;
        let mut output = BufWriter::new(output);
        let state = if self.identical {
            "Package inputs match."
        } else {
            "Package inputs differ."
        };
        writeln!(output, "# Deployment settings comparison\n\n{state}")?;
        for ((side, inspection), source) in [("Before", &self.before), ("After", &self.after)]
            .into_iter()
            .zip(sources)
        {
            write_input(&mut output, side, inspection, source, cancel)?;
        }

        let changes = &self.changes;
        let verdict = |changed| if changed { "Changed" } else { "Same" };
        let earlier = match changes.earlier_evidence {
            EarlierChange::Absent => "Absent from both",
            EarlierChange::Same => "Same",
            EarlierChange::Added => "Added",
            EarlierChange::Removed => "Removed",
            EarlierChange::Replaced => "Replaced",
        };
        writeln!(
            output,
            "\n## Settings changes\n\n- Remote folder: {}\n- Timeout: {}\n- Baseline archive: {}\n- Policy file: {}\n- Policy criteria: {}\n- Earlier evidence: {earlier}",
            verdict(changes.remote_folder),
            verdict(changes.timeout),
            verdict(changes.baseline_archive),
            verdict(changes.policy_file),
            verdict(changes.policy_criteria),
        )?;
        writeln!(
            output,
            "\n## Policy assessment\n\n{}.",
            self.policy_assessment.status.label(),
        )?;
        if !self.policy_assessment.findings.is_empty() {
            writeln!(output)?;
            for finding in &self.policy_assessment.findings {
                writeln!(output, "- {}", finding.summary())?;
            }
        }
        write_policy(&mut output, self.policy_changes.as_ref(), cancel)?;
        write_baseline(&mut output, self.baseline_changes.as_ref(), cancel)?;
        active(cancel)?;
        output.flush()
    }

    /// Save the comparison without replacing an existing report.
    pub fn save_markdown(
        &self,
        destination: &Path,
        sources: [&Path; 2],
        cancel: &TransferCancel,
    ) -> anyhow::Result<()> {
        crate::transcript::save_with_before_publish(
            destination,
            false,
            |file| self.write_markdown(file, sources, cancel),
            || active(cancel).map_err(Into::into),
        )
    }
}

fn active(cancel: &TransferCancel) -> io::Result<()> {
    if cancel.is_cancelled() {
        return Err(io::Error::other(
            "Stopped exporting the deployment comparison",
        ));
    }
    Ok(())
}

fn literal(value: &str) -> String {
    markdown_literal(&safe_text(value).replace('\t', "\\t"))
}

fn optional_value(value: Option<&str>, absent: &str) -> String {
    value.map_or_else(|| absent.to_owned(), literal)
}

fn write_input(
    output: &mut impl Write,
    side: &str,
    input: &Inspection,
    source: &Path,
    cancel: &TransferCancel,
) -> io::Result<()> {
    let name = source
        .file_name()
        .map(|name| literal(&name.to_string_lossy()))
        .unwrap_or_else(|| "Package".into());
    let check = &input.check;
    let readiness = if check.ready {
        "Ready"
    } else {
        "Needs attention"
    };
    writeln!(
        output,
        "\n## {side} package\n\n- File: {name}\n- Preflight: **{readiness}**\n- Remote folder: {}\n- Timeout: {} s\n- Captured baseline root: {}\n- Captured SSH destination: {}\n- Baseline SHA-256: {}\n- Policy SHA-256: {}\n- Earlier evidence SHA-256: {}",
        literal(&input.current_root),
        input.timeout_seconds,
        literal(&check.baseline.path),
        optional_value(check.baseline.ssh_destination.as_deref(), "Unrecorded"),
        literal(&input.sha256.baseline),
        literal(&input.sha256.policy),
        optional_value(input.sha256.earlier_evidence.as_deref(), "Absent"),
    )?;
    for issue in &check.source_issues {
        active(cancel)?;
        writeln!(
            output,
            "- {} {} mismatch: expected {}, recorded {}",
            issue.side,
            issue.field,
            literal(&issue.expected),
            optional_value(issue.recorded.as_deref(), "Unrecorded"),
        )?;
    }
    for path in &check.missing_baseline_sha256 {
        active(cancel)?;
        writeln!(
            output,
            "- Required baseline SHA-256 missing: {}",
            literal(path)
        )?;
    }
    if let Some(earlier) = &check.earlier_comparison {
        writeln!(
            output,
            "- Earlier evidence: baseline {}, policy {}, {} eligible reports",
            earlier.baseline_match.label(),
            earlier.policy_match.label(),
            earlier.eligible_reports,
        )?;
    }
    Ok(())
}

fn write_policy(
    output: &mut impl Write,
    policy: Option<&PolicyChanges>,
    cancel: &TransferCancel,
) -> io::Result<()> {
    writeln!(output, "\n## Policy rule changes\n")?;
    let Some(policy) = policy else {
        return writeln!(output, "No policy criteria changes.");
    };
    if let Some(limit) = &policy.max_changed_paths {
        writeln!(
            output,
            "- Maximum changed paths: {} → {}",
            limit.before, limit.after
        )?;
    }
    for (label, changes) in [
        ("Include prefix", &policy.path_prefixes),
        ("Exclude prefix", &policy.exclude_path_prefixes),
        ("SHA-256 requirement", &policy.require_matching_sha256),
    ] {
        for (verb, paths) in [("added", &changes.added), ("removed", &changes.removed)] {
            for path in paths {
                active(cancel)?;
                writeln!(output, "- {label} {verb}: {}", literal(path))?;
            }
        }
    }
    for (side, SourceChanges { root, destination }) in [
        ("Reference", &policy.reference),
        ("Current", &policy.current),
    ] {
        for (label, change) in [("root", root), ("SSH destination", destination)] {
            if let Some(ValueChange { before, after }) = change {
                writeln!(
                    output,
                    "- {side} {label}: {} → {}",
                    optional_value(before.as_deref(), "Any"),
                    optional_value(after.as_deref(), "Any"),
                )?;
            }
        }
    }
    Ok(())
}

fn write_baseline(
    output: &mut impl Write,
    changes: Option<&BaselineChanges>,
    cancel: &TransferCancel,
) -> io::Result<()> {
    writeln!(output, "\n## Baseline inventory changes\n")?;
    let Some(changes) = changes else {
        return writeln!(output, "Baseline archives match.");
    };
    let counts = &changes.counts;
    writeln!(
        output,
        "Entries: {} → {}. Files with SHA-256: {} → {}.\n\nPaths: {} added, {} removed, {} type changes, {} metadata changes, {} need inspection.\n\nRecorded SHA-256: {} changed, {} added, {} removed.\n",
        changes.before_entries,
        changes.after_entries,
        changes.before_hashed_files,
        changes.after_hashed_files,
        counts.added,
        counts.removed,
        counts.types_changed,
        counts.metadata_changed,
        counts.needs_inspection,
        counts.sha256_changed,
        counts.sha256_added,
        counts.sha256_removed,
    )?;
    if changes.paths.is_empty() {
        return writeln!(output, "No recorded path or SHA-256 changes.");
    }
    for path in &changes.paths {
        active(cancel)?;
        write!(output, "- {}", literal(&path.path))?;
        if let Some(change) = path.entry_change {
            let label = match change {
                FolderChange::CurrentOnly => "Added",
                FolderChange::ReferenceOnly => "Removed",
                FolderChange::Type => "Type changed",
                FolderChange::Metadata => "Metadata changed",
                FolderChange::Unknown => "Needs inspection",
            };
            write!(output, " · {label}")?;
        }
        if let Some(change) = &path.sha256_change {
            let label = match (&change.before, &change.after) {
                (None, Some(_)) => "SHA-256 added",
                (Some(_), None) => "SHA-256 removed",
                _ => "SHA-256 changed",
            };
            write!(output, " · {label}")?;
        }
        writeln!(output)?;
        write_entry(output, "Before", path.before, path.before_sha256.as_deref())?;
        write_entry(output, "After", path.after, path.after_sha256.as_deref())?;
    }
    Ok(())
}

fn write_entry(
    output: &mut impl Write,
    side: &str,
    entry: Option<FolderEntry>,
    digest: Option<&str>,
) -> io::Result<()> {
    let Some(entry) = entry else {
        return writeln!(output, "  - {side}: Path absent");
    };
    write!(output, "  - {side}: {}", entry.kind_label())?;
    if let Some(bytes) = entry.size {
        write!(output, ", {bytes} B")?;
    }
    if let Some(time) = entry
        .mtime
        .and_then(|seconds| chrono::DateTime::from_timestamp(i64::from(seconds), 0))
    {
        write!(
            output,
            ", modified {}",
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z"),
        )?;
    }
    if let Some(digest) = digest {
        write!(output, ", SHA-256 {}", literal(digest))?;
    }
    writeln!(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_values_cannot_start_new_lines_or_escape_the_literal() {
        let value = literal("a``b\n<script>\t\u{202e}");
        assert_eq!(value, "``` a``b\\n<script>\\t\\u{202e} ```");
    }
}
