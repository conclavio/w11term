//! Keep the recorded gate separate from the viewer's filtered list of targets.
use super::{Change, Observation, Side, status_label};
use std::fmt::Write;
use w11term::sftp::deployment_evidence::compare::{Comparison, Row, Unidentified};

pub(super) fn visible(change: Change, changes_only: bool) -> bool {
    !changes_only || change != Change::Unchanged
}

pub(super) fn text(comparison: &Comparison, changes_only: bool) -> String {
    let mut text = format!(
        "SSH deployment comparison\nBefore · {}\nAfter · {}\nBaseline archive · {} · Policy criteria · {}\n{}\nThe gate covers both full runs. Target numbers refer to the same destination and folder across runs when available.",
        status_label(Some(comparison.before.status)),
        status_label(Some(comparison.after.status)),
        comparison.baseline_match.label(),
        comparison.policy_match.label(),
        comparison.regression_gate,
    );
    append_targets(
        &mut text,
        &comparison.rows,
        &comparison.unidentified,
        changes_only,
    );
    text
}

fn append_targets(
    text: &mut String,
    rows: &[Row],
    unidentified: &Unidentified,
    changes_only: bool,
) {
    text.push_str(if changes_only {
        "\nChanges only"
    } else {
        "\nAll targets"
    });
    let start = text.len();
    for (index, row) in rows.iter().enumerate() {
        if visible(row.change, changes_only) {
            let _ = write!(text, "\nTarget {} · {}", index + 1, row.change.label());
            observations(text, Side::Before, &row.before);
            observations(text, Side::After, &row.after);
        }
    }
    // Missing destinations cannot safely be paired, even when pane IDs match.
    let mut number = rows.len();
    for (side, items) in [
        (Side::Before, &unidentified.before),
        (Side::After, &unidentified.after),
    ] {
        for item in items {
            number += 1;
            let _ = write!(text, "\nTarget {number} · Destination unavailable");
            observations(text, side, std::slice::from_ref(item));
        }
    }
    if start == text.len() {
        text.push_str(if changes_only {
            "\nNo changed results"
        } else {
            "\nNo targets"
        });
    }
}

fn observations(text: &mut String, side: Side, items: &[Observation]) {
    if items.is_empty() {
        let _ = write!(text, "\n  {} · No result", side.label());
    }
    for item in items {
        let _ = write!(text, "\n  {} · {}", side.label(), status_label(item.status));
        if let Some(count) = item.changed_path_count {
            let _ = write!(text, " · Changed paths {count}");
        }
        text.push_str(if item.report_verified {
            " · Report verified"
        } else {
            " · No verified report"
        });
        if item.error.is_some() {
            text.push_str(" · Error details omitted");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::sftp::folder_check::Status;

    fn observed(status: Option<Status>) -> Observation {
        Observation {
            pane: std::num::NonZeroU64::new(7129).unwrap(),
            path: "/private/results".into(),
            status,
            changed_path_count: status.map(|_| 3),
            report_verified: status.is_some(),
            error: status.is_none().then(|| "private transport details".into()),
        }
    }

    fn row(change: Change) -> Row {
        Row {
            ssh_destination: "private@host".into(),
            path: "/private".into(),
            change,
            before: vec![observed(Some(Status::Passed))],
            after: vec![observed(Some(Status::Passed))],
        }
    }

    #[test]
    fn filtering_keeps_stable_numbers_and_separate_unpaired_observations() {
        let mut ambiguous = row(Change::Ambiguous);
        ambiguous.before.push(observed(Some(Status::Exceeded)));
        ambiguous.after.clear();
        let rows = [row(Change::Unchanged), ambiguous];
        let missing = Unidentified {
            before: vec![observed(None)],
            after: vec![observed(None)],
        };
        let mut text = String::new();
        append_targets(&mut text, &rows, &missing, true);
        assert!(!text.contains("Target 1"));
        assert!(text.contains("Target 2 · Ambiguous"));
        assert!(text.contains("Before · Policy exceeded · Changed paths 3 · Report verified"));
        assert!(text.contains("After · No result"));
        assert!(text.contains("Target 3 · Destination unavailable\n  Before · Unavailable"));
        assert!(text.contains("Target 4 · Destination unavailable\n  After · Unavailable"));
        assert_eq!(
            text.matches("No verified report · Error details omitted")
                .count(),
            2
        );
        assert!(!text.contains("private") && !text.contains("7129"));
        text.clear();
        append_targets(&mut text, &rows, &missing, false);
        assert!(text.contains("Target 1 · Unchanged") && text.contains("Target 2 · Ambiguous"));
    }

    #[test]
    fn empty_filter_results_do_not_expand_to_the_whole_comparison() {
        let mut text = String::new();
        append_targets(
            &mut text,
            &[row(Change::Unchanged)],
            &Unidentified::default(),
            true,
        );
        assert_eq!(text, "\nChanges only\nNo changed results");
    }
}
