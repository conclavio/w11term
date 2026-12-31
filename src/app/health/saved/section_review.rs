use super::*;
use w11term::diagnostic_text::approval_reply_text;
use w11term::openrouter::HARD_INPUT;

impl TerminalApp {
    pub(in crate::app::health) fn review_saved_health_section(
        &mut self,
        visit: &Arc<()>,
        index: usize,
        filtered: bool,
        target: Option<openrouter_assistance::QuoteTarget>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(ViewState::Ready {
            visit: current,
            loaded,
            expanded,
            changes_only,
        }) = &self.health.saved
        else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(visit, current)
            || *changes_only != filtered
            || expanded.get(index) != Some(&true)
        {
            return;
        }
        if let Some(text) = section_text(&loaded.document, index, filtered) {
            self.stage_health_section(visit, target, text, ctx);
        }
    }
}

fn sample(text: &mut String, label: &str, header: &document::Header) {
    text.push_str(label);
    text.push_str(&header.sampled_at);
    if header.stale {
        text.push_str(" (stale)");
    }
    if let Some(previous) = &header.previous_sampled_at {
        text.push_str(" · Previous sample ");
        text.push_str(previous);
    }
    text.push('\n');
}

fn section_text(doc: &document::Document, index: usize, filtered: bool) -> Option<String> {
    let section = doc.sections.get(index)?;
    if filtered
        && section
            .changes
            .as_ref()
            .is_none_or(|changes| !changes.any())
    {
        return None;
    }
    // Only display readings belong in a draft. The archive, endpoint, paths
    // to saved files and other sections stay on this machine.
    let mut text = String::new();
    if let Some(after) = &doc.after {
        text.push_str("SSH Health snapshot comparison\n");
        sample(&mut text, "Before · Sampled ", &doc.header);
        sample(&mut text, "After · Sampled ", &after.header);
        if !after.same_endpoint {
            text.push_str("Different SSH endpoints\n");
        }
        if filtered {
            text.push_str("Changes only · Unchanged rows are hidden\n");
        }
    } else {
        text.push_str("SSH Health snapshot\n");
        sample(&mut text, "Sampled ", &doc.header);
    }
    text.push_str(&format!("\n{}\n", section.title));
    if !section.summary.is_empty() {
        text.push_str(&section.summary);
        text.push('\n');
    }

    // Match the virtual list, including entries reported on only one side.
    // Leave room for a notice and never split a reading or a UTF-8 character.
    // Budget the escaped representation shown in the approval field.
    let mut text = approval_reply_text(&text);
    let changed = changed_rows(section, filtered);
    let count = changed
        .as_ref()
        .map_or(section.rows.len(), |rows| rows.len());
    for ordinal in 0..count {
        let row = changed.as_ref().map_or(ordinal, |rows| rows[ordinal]);
        let (label, reading) = section.rows.get(row)?;
        let line = approval_reply_text(&format!("{label} · {reading}\n"));
        if text.len() + line.len() > HARD_INPUT - 96 {
            let remaining = count - ordinal;
            let noun = if remaining == 1 { "row" } else { "rows" };
            text.push_str(&format!(
                "{remaining} more {noun} omitted at the preview size limit.\n"
            ));
            break;
        }
        text.push_str(&line);
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(stale: bool) -> document::Header {
        document::Header {
            endpoint: "ops@private-host:22".into(),
            sampled_at: if stale { "second" } else { "first" }.into(),
            previous_sampled_at: Some("prior".into()),
            stale,
            host_summary: "unrelated host details".into(),
        }
    }

    fn snapshot() -> document::Document {
        document::Document {
            header: header(false),
            after: None,
            sections: vec![
                document::Section {
                    title: "Memory",
                    summary: "0 available".into(),
                    rows: vec![
                        ("Swap total".into(), "0 B".into()),
                        ("Available".into(), "Unavailable".into()),
                    ]
                    .into(),
                    changes: None,
                },
                document::Section {
                    title: "Processes",
                    summary: "private worker".into(),
                    rows: Arc::from([]),
                    changes: None,
                },
            ],
            archive: None,
        }
    }

    #[test]
    fn single_snapshot_includes_only_the_selected_section_and_sample_context() {
        let doc = snapshot();
        let text = section_text(&doc, 0, false).unwrap();
        assert_eq!(
            text,
            "SSH Health snapshot\nSampled first · Previous sample prior\n\nMemory\n0 available\nSwap total · 0 B\nAvailable · Unavailable\n"
        );
        assert!(section_text(&doc, 0, true).is_none());
        assert!(section_text(&doc, 2, false).is_none());
    }

    #[test]
    fn comparison_reuses_changed_rows_and_carries_warnings_without_endpoints() {
        let mut doc = snapshot();
        doc.after = Some(document::ComparisonHeader {
            header: header(true),
            same_endpoint: false,
        });
        doc.sections[0].changes = Some(document::Changes {
            summary: false,
            rows: Arc::from([1]),
        });
        let text = section_text(&doc, 0, true).unwrap();
        for marker in [
            "Before · Sampled first",
            "After · Sampled second (stale)",
            "Different SSH endpoints",
            "Changes only",
            "Available · Unavailable",
        ] {
            assert!(text.contains(marker));
        }
        for hidden in ["private-host", "private worker", "Swap total"] {
            assert!(!text.contains(hidden));
        }
        assert!(section_text(&doc, 0, false).unwrap().contains("Swap total"));
        doc.sections[0].changes = Some(document::Changes {
            summary: true,
            rows: Arc::from([]),
        });
        assert!(section_text(&doc, 0, true).unwrap().contains("0 available"));
    }

    #[test]
    fn invisible_characters_are_expanded_before_budgeting_a_row() {
        let mut doc = snapshot();
        doc.sections[0].rows = vec![
            ("x\u{200b}".into(), "ok".into()),
            ("Large".into(), "\u{200b}".repeat(HARD_INPUT / 5)),
        ]
        .into();
        let text = section_text(&doc, 0, false).unwrap();
        assert_eq!(approval_reply_text(&text), text);
        assert!(text.contains("ok\n1 more row omitted"));
        assert!(!text.contains("Large"));
    }

    #[test]
    fn oversize_sections_only_include_whole_rows_with_an_omission_count() {
        let mut doc = snapshot();
        doc.sections[0].rows = vec![
            ("First".into(), "0 B".into()),
            ("Too large".into(), "雪".repeat(HARD_INPUT / 3)),
            ("Last".into(), "2 B".into()),
        ]
        .into();
        let text = section_text(&doc, 0, false).unwrap();
        assert!(text.len() < HARD_INPUT);
        assert!(text.contains("First · 0 B\n2 more rows omitted"));
        assert!(!text.contains("Too large"));
    }
}
