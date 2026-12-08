use super::*;
use crate::app::text_diff::{Difference, Edit as LineEdit};
use std::fmt::Write;
use w11term::diagnostic_text::approval_multiline_text;

#[derive(Deserialize)]
#[serde(from = "FragmentReport")]
pub(super) struct Comparison {
    baseline: Baseline,
    fragments: Vec<ReviewedFragment>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Baseline {
    Inactive,
    Verified,
    Unavailable,
}

#[derive(Deserialize)]
struct FragmentReport {
    baseline: Baseline,
    fragments: Vec<Fragment>,
}

#[derive(Deserialize)]
struct Fragment {
    role: String,
    before: Option<String>,
    after: Option<String>,
}

struct ReviewedFragment {
    role: String,
    changes: Option<String>,
    proposed: Option<String>,
}

impl From<FragmentReport> for Comparison {
    fn from(report: FragmentReport) -> Self {
        let fragments = report
            .fragments
            .into_iter()
            .map(|fragment| {
                let changes = diff_text(
                    fragment.before.as_deref().unwrap_or_default(),
                    fragment.after.as_deref().unwrap_or_default(),
                    report.baseline == Baseline::Unavailable,
                );
                ReviewedFragment {
                    role: fragment.role,
                    changes,
                    proposed: fragment.after,
                }
            })
            .collect();
        Self {
            baseline: report.baseline,
            fragments,
        }
    }
}

pub(in crate::app) fn diff_text(before: &str, after: &str, proposed_only: bool) -> Option<String> {
    let diff = Difference::compare_files(before, after);
    if diff.changes.is_empty() {
        return None;
    }
    let mut lines = Vec::with_capacity(diff.changes.len() + 2);
    if diff.unaligned {
        lines.push("Changed sections are too large to align. Lines are grouped by version.".into());
    }
    if diff.limited {
        lines.push("This view shows the first changed lines.".into());
    }
    lines.extend(diff.changes.iter().map(|change| {
        let verb = if proposed_only && change.edit == LineEdit::Added {
            "Proposed"
        } else {
            change.edit.verb()
        };
        let text = approval_multiline_text(&change.text);
        let mut line = format!("{verb} line {} · {text}", change.line);
        if change.omitted_bytes > 0 {
            let _ = write!(line, " [{} bytes omitted]", change.omitted_bytes);
        }
        line
    }));
    Some(lines.join("\n"))
}

impl Comparison {
    pub(super) fn describe(&self, fields: &mut Vec<KeyedView>) {
        if self.baseline == Baseline::Unavailable {
            fields.push(detail(
                "fragment-baseline",
                "The active managed fragments could not be verified. Only proposed lines are shown.".into(),
            ));
        } else if self
            .fragments
            .iter()
            .all(|fragment| fragment.changes.is_none())
        {
            fields.push(detail(
                "fragment-baseline",
                "No managed fragment lines will change.".into(),
            ));
        }
        for fragment in &self.fragments {
            let name = match fragment.role.as_str() {
                "environment" => "Environment fragment",
                "prompt" => "Prompt fragment",
                _ => &fragment.role,
            };
            if let Some(changes) = &fragment.changes {
                fields.push(code_details(
                    format!("fragment-changes-{}", fragment.role),
                    &format!("{name} changes"),
                    changes,
                ));
            }
            if let Some(source) = &fragment.proposed {
                fields.push(proposed_fragment_details(
                    format!("proposed-fragment-{}", fragment.role),
                    &format!("Proposed {} fragment", fragment.role),
                    source,
                ));
            }
        }
    }
}

pub(in crate::app) fn code_details(key: String, label: &str, code: &str) -> KeyedView {
    code_details_view(key, label, code, false)
}

pub(in crate::app) fn proposed_fragment_details(
    key: String,
    label: &str,
    source: &str,
) -> KeyedView {
    code_details_view(key, label, source, true)
}

fn code_details_view(key: String, label: &str, code: &str, approval_source: bool) -> KeyedView {
    KeyedView::new(
        key,
        View::component::<CodeDetails>(Code {
            label: label.into(),
            text: code.into(),
            approval_source,
        }),
    )
}

#[derive(Clone, PartialEq)]
struct Code {
    label: String,
    text: String,
    approval_source: bool,
}

#[derive(Default)]
struct CodeDetails {
    expanded: bool,
}

impl Component for CodeDetails {
    type Input = Code;
    type Message = bool;

    fn create(_: &Code, _: &ComponentContext<Self>) -> Self {
        Self::default()
    }

    fn update(&mut self, expanded: bool, _: &ComponentContext<Self>) {
        self.expanded = expanded;
    }

    fn view(&self, code: &Code, ctx: &mut ViewContext<Self>) -> View {
        let code_text = |text: &str| -> View {
            TextBlock::new()
                .text_wrapping(TextWrapping::Wrap)
                .is_text_selection_enabled(true)
                .text(text)
                .into()
        };
        let content = if !code.approval_source {
            code_text(&code.text)
        } else if !self.expanded {
            View::empty()
        } else if code.text.is_empty() {
            TextBlock::new().text("Empty fragment.").into()
        } else {
            StackPanel::new().spacing(4.0).children((
                TextBlock::new()
                    .text("Invisible characters and backslashes are shown as escapes.")
                    .text_wrapping(TextWrapping::Wrap),
                code_text(&approval_multiline_text(&code.text)),
            ))
        };
        Expander::new()
            .automation_name(&code.label)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.expanded)
            .on_is_expanded_changed(ctx.callback(|expanded| expanded))
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(&code.label)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_escapes_formatting_and_marks_a_utf8_safe_line_cutoff() {
        let start = "a\u{202e}\\u{202e}";
        let body = format!("{start}{}雪\tEND", " ".repeat(2047 - start.len()));
        let diff = diff_text("", &format!("{body}\n"), true).unwrap();

        assert!(diff.starts_with(r"Proposed line 1 · a\u{202e}\\u{202e}"));
        assert!(diff.ends_with("[7 bytes omitted]"));
        assert!(!diff.contains(['\u{202e}', '雪', '\t']));
        assert!(!diff.contains("END"));
    }

    #[test]
    fn keeps_complete_proposed_source_alongside_an_empty_or_limited_diff() {
        let existing = "first line\n";
        let proposed = format!("{existing}{}last line\n", "new line\n".repeat(270));
        let review: Comparison = FragmentReport {
            baseline: Baseline::Verified,
            fragments: vec![
                Fragment {
                    role: "prompt".into(),
                    before: Some(existing.into()),
                    after: Some(proposed.clone()),
                },
                Fragment {
                    role: "environment".into(),
                    before: Some(existing.into()),
                    after: Some(existing.into()),
                },
                Fragment {
                    role: "absent".into(),
                    before: Some(existing.into()),
                    after: None,
                },
            ],
        }
        .into();

        let diff = review.fragments[0].changes.as_deref().unwrap();
        assert!(diff.contains("first changed lines"));
        assert!(!diff.contains("last line"));
        assert_eq!(
            review.fragments[0].proposed.as_deref(),
            Some(proposed.as_str())
        );
        assert!(review.fragments[1].changes.is_none());
        assert_eq!(review.fragments[1].proposed.as_deref(), Some(existing));
        assert!(review.fragments[2].proposed.is_none());
    }
}
