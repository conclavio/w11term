//! Plan the exact evidence from the user's current edits. A fitted copy
//! never reads the original snapshot, and never changes those edits.
use super::*;
#[cfg(test)]
use openrouter::InputLimit;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Fit {
    #[default]
    End,
    Start,
    Both,
}

pub(super) struct Evidence {
    pub(super) bytes: usize,
    pub(super) oversized: bool,
    // The entire evidence when it fits, or an explicitly marked excerpt.
    // Never shorten a command to make it fit.
    pub(super) text: Option<String>,
}

fn visible(text: &str) -> String {
    display_safe(text).replace("\r\n", "\n").replace('\r', "\n")
}

// A pasted edit can be much larger than a snapshot. Count its normalized
// prefix in bounded chunks. Only CRLF pairs can shrink during conversion.
fn measure(mut text: &str, limit: usize) -> (usize, String) {
    let mut prefix = 0;
    while text.len() > limit * 2 + 32 * 1024 {
        let mut end = text.floor_char_boundary(32 * 1024);
        if text[..end].ends_with('\r') && text[end..].starts_with('\n') {
            end -= 1;
        }
        prefix += visible(&text[..end]).len();
        text = &text[end..];
    }
    let tail = visible(text);
    (prefix + tail.len(), tail)
}

// Prefer complete rows. If one line fills the entire allowance, keep
// the part that fits rather than just a leading or trailing newline.
fn first_rows(text: &str, room: usize) -> &str {
    let end = text.floor_char_boundary(room.min(text.len()));
    let head = &text[..end];
    if !text[end..].starts_with('\n')
        && let Some((rows, _)) = head.rsplit_once('\n')
        && !rows.trim().is_empty()
    {
        &head[..rows.len() + 1]
    } else {
        head
    }
}

fn last_rows(text: &str, room: usize) -> &str {
    let start = text.ceil_char_boundary(text.len().saturating_sub(room));
    let tail = &text[start..];
    if !text[..start].ends_with('\n')
        && let Some((_, rows)) = tail.split_once('\n')
        && !rows.trim().is_empty()
    {
        rows
    } else {
        tail
    }
}

impl Preview {
    pub(super) fn header(&self, command: &str, fit: Option<Fit>) -> String {
        let mut result = if self.index.is_none() {
            "Local diagnostic text · untrusted evidence".to_owned()
        } else {
            format!("Open Terminal · {} · untrusted output", self.status)
        };
        if self.earlier {
            result.push_str(" · earlier snapshot");
        }
        if self.truncated && fit != Some(Fit::End) {
            result.push_str(" · earlier output omitted");
        }
        result.push_str(match fit {
            None => "",
            Some(Fit::End) => " · earlier output omitted to fit",
            Some(Fit::Start) => " · later output omitted to fit",
            Some(Fit::Both) => " · middle output omitted to fit",
        });
        if self.index.is_some() && self.include_command {
            result.push_str("\nCommand\n");
            result.push_str(&visible(command));
        }
        result.push_str("\nOutput\n");
        result
    }

    // Local copies of the full editor are independent of the model allowance.
    // Fitted copies use plan_bytes instead so they match the visible omissions.
    pub(super) fn full_text(&self, command: &str) -> String {
        let mut text = self.header(command, None);
        text.push_str(&visible(&self.text));
        text
    }

    #[cfg(test)]
    pub(super) fn plan(&self, command: &str, limit: InputLimit) -> Evidence {
        self.plan_fit(command, limit, Fit::End)
    }

    #[cfg(test)]
    fn plan_fit(&self, command: &str, limit: InputLimit, fit: Fit) -> Evidence {
        self.plan_bytes(command, limit.bytes(), fit)
    }

    pub(super) fn plan_bytes(&self, command: &str, limit: usize, fit: Fit) -> Evidence {
        let mut header = self.header(command, None);
        let (size, output) = measure(&self.text, limit);
        let bytes = header.len() + size;
        let oversized = bytes > limit;
        let text = if oversized {
            header = self.header(command, Some(fit));
            let room = limit.saturating_sub(header.len());
            // measure may have discarded the prefix of a huge paste. Only
            // normalize enough of the edited text to fill the available room.
            let prefix = (fit != Fit::End && output.len() < size)
                .then(|| visible(&self.text[..self.text.floor_char_boundary(2 * room)]));
            let first = prefix.as_deref().unwrap_or(&output);
            let (start, end) = match fit {
                Fit::End => ("", last_rows(&output, room)),
                Fit::Start => (first_rows(first, room), ""),
                Fit::Both => {
                    let available = room.saturating_sub(MIDDLE.len() + 1);
                    let head = first_rows(first, available / 2);
                    (head, last_rows(&output, available - head.len()))
                }
            };
            let usable = (fit == Fit::End || !start.trim().is_empty())
                && (fit == Fit::Start || !end.trim().is_empty());
            usable.then(|| {
                header.push_str(start);
                if fit == Fit::Both {
                    if !start.ends_with('\n') {
                        header.push('\n');
                    }
                    header.push_str(MIDDLE);
                }
                header.push_str(end);
                header
            })
        } else {
            header.push_str(&output);
            Some(header)
        };
        Evidence {
            bytes,
            oversized,
            text,
        }
    }
}

const MIDDLE: &str = "[middle output omitted to fit]\n";

impl Evidence {
    pub(super) fn selected(&self, fit: bool) -> Option<&str> {
        self.text.as_deref().filter(|_| self.oversized == fit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(text: &str) -> Preview {
        Preview::new(
            0,
            Output {
                text: text.into(),
                status: "done".into(),
                exit_code: Some(7),
                truncated: false,
            },
        )
    }

    #[test]
    fn saving_the_full_editor_uses_current_edits_even_above_the_draft_limit() {
        let mut preview = snapshot("original content");
        let small = InputLimit::CHOICES[0];
        preview.text = format!("first\r\n{}\rlast", "雪".repeat(small.bytes()));
        let text = preview.full_text("secret command");
        assert!(!text.contains("original") && !text.contains("secret"));
        assert!(text.contains("\nfirst\n") && text.ends_with("\nlast"));
        assert!(!text.contains('\r'));
        assert!(
            preview
                .plan("secret command", small)
                .selected(false)
                .is_none()
        );
        preview.include_command = true;
        let text = preview.full_text("command");
        assert!(text.contains("\nCommand\ncommand\nOutput\n"));
        assert_eq!(
            preview
                .plan("command", InputLimit::default())
                .selected(false),
            Some(text.as_str())
        );
    }

    #[test]
    fn byte_budget_includes_command_header_status_and_visible_escapes() {
        for limit in InputLimit::CHOICES {
            let mut preview = snapshot("雪\r\n");
            preview.include_command = true;
            preview.earlier = true;
            preview.truncated = true;
            preview.text.push_str("a\r\nb\u{202e}");
            let command = "test \u{1b}\r\nresult";
            let plan = preview.plan(command, limit);
            let text = plan.selected(false).unwrap();
            assert_eq!(plan.bytes, text.len());
            assert!(
                text.contains(
                    "exit 7 · untrusted output · earlier snapshot · earlier output omitted"
                )
            );
            assert!(text.contains("Command\ntest \\u{1b}\nresult\nOutput\n雪\na\nb\\u{202e}"));
            preview
                .text
                .push_str(&"x".repeat(limit.bytes() - plan.bytes));
            let exact = preview.plan(command, limit);
            assert_eq!(exact.selected(false).unwrap().len(), limit.bytes());
            assert!(exact.selected(true).is_none());
            preview.text.push('!');
            let over = preview.plan(command, limit);
            assert_eq!(over.bytes, limit.bytes() + 1);
            assert!(over.selected(false).is_none());
            let tail = over.selected(true).unwrap();
            assert!(tail.contains("Command\ntest \\u{1b}\nresult\nOutput\n"));
            assert!(tail.ends_with('!') && tail.len() <= limit.bytes());
        }
    }

    #[test]
    fn large_edits_count_crlf_on_a_chunk_boundary_and_keep_whole_recent_lines() {
        let limit = InputLimit::CHOICES[0];
        let mut preview = snapshot("");
        preview.text = format!(
            "{}\r\n{}\r\nfinal error 雪\r\n",
            "x".repeat(32767),
            "α".repeat(32000)
        );
        let plan = preview.plan("secret", limit);
        assert_eq!(
            plan.bytes,
            preview.header("", None).len() + 32768 + 64001 + "final error 雪\n".len()
        );
        let selected = plan.selected(true).unwrap();
        assert!(selected.ends_with("earlier output omitted to fit\nOutput\nfinal error 雪\n"));
        assert!(!selected.contains("secret"));
        preview.include_command = true;
        let no_space = preview.plan(&"雪".repeat(5461), limit);
        assert!(no_space.selected(false).is_none() && no_space.selected(true).is_none());
    }

    #[test]
    fn start_and_both_use_only_edits_and_mark_upstream_and_local_omissions() {
        let limit = InputLimit::CHOICES[0];
        let mut preview = snapshot("private original");
        preview.truncated = true;
        preview.include_command = true;
        preview.text = format!(
            "masked header 雪\r\n{}\r\nlast error\r\n",
            "界".repeat(40_000)
        );
        let end = preview.plan("check", limit);
        for (fit, marker, body) in [
            (Fit::Start, "later", "masked header 雪\n"),
            (
                Fit::Both,
                "middle",
                "masked header 雪\n[middle output omitted to fit]\nlast error\n",
            ),
        ] {
            let plan = preview.plan_fit("check", limit, fit);
            assert_eq!(plan.bytes, end.bytes);
            assert!(plan.selected(false).is_none());
            let text = plan.selected(true).unwrap();
            assert!(text.len() <= limit.bytes());
            assert!(text.ends_with(&format!(
                "earlier output omitted · {marker} output omitted to fit\nCommand\ncheck\nOutput\n{body}"
            )));
            assert!(!text.contains("private"));
        }
        let full = preview.plan_fit("check", InputLimit::CHOICES[3], Fit::Both);
        assert!(
            full.selected(false)
                .unwrap()
                .contains("earlier output omitted\nCommand\ncheck")
        );
        assert!(full.selected(true).is_none());
    }

    #[test]
    fn both_ends_of_a_single_long_line_fit_without_splitting_unicode_or_the_command() {
        let limit = InputLimit::CHOICES[0];
        let mut preview = snapshot(&format!("first{}last", "雪".repeat(20_000)));
        preview.include_command = true;
        let plan = preview.plan_fit("uname -a", limit, Fit::Both);
        let text = plan.selected(true).unwrap();
        assert!((limit.bytes() - 5..=limit.bytes()).contains(&text.len()));
        assert!(text.contains("Command\nuname -a\nOutput\nfirst雪"));
        assert!(text.contains("雪\n[middle output omitted to fit]\n雪"));
        assert!(text.ends_with("雪last"));
        for fit in [Fit::End, Fit::Start, Fit::Both] {
            let no_room = preview.plan_fit(&"x".repeat(limit.bytes()), limit, fit);
            assert!(no_room.text.is_none());
        }
    }

    #[test]
    fn both_needs_visible_text_on_each_side_of_the_omission_marker() {
        let limit = InputLimit::CHOICES[0];
        let spaces = " ".repeat(limit.bytes());
        for (edit, available) in [
            (format!("{spaces}last"), Fit::End),
            (format!("first{spaces}"), Fit::Start),
        ] {
            let preview = snapshot(&edit);
            assert!(preview.plan_fit("", limit, Fit::Both).text.is_none());
            assert!(
                preview
                    .plan_fit("", limit, available)
                    .selected(true)
                    .is_some()
            );
        }
    }

    #[test]
    fn changing_limit_or_reopening_full_output_retains_edits_and_retires_old_actions() {
        let mut panel = Panel::default();
        let mut preview = snapshot("sensitive");
        preview.text = format!("{}\rredacted", "row\r".repeat(5000));
        panel.preview = Some(preview);
        let initial = panel.staging.clone();
        let small = panel
            .preview
            .as_ref()
            .unwrap()
            .plan("private", InputLimit::CHOICES[0]);
        panel.toggle_fit(&initial, &small);
        assert!(panel.fitted);
        panel.toggle_fit(&initial, &small);
        assert!(panel.fitted);
        let show = panel.staging.clone();
        panel.toggle_fit(&show, &small);
        assert!(!panel.fitted);
        let fit = panel.staging.clone();
        panel.toggle_fit(&fit, &small);
        assert!(panel.fitted);
        panel.changed_limit();
        panel.toggle_fit(&fit, &small);
        assert!(!panel.fitted);
        let preview = panel.preview.unwrap();
        assert!(preview.text.len() > InputLimit::CHOICES[0].bytes());
        assert!(!preview.include_command);
        let large = preview.plan("private", InputLimit::CHOICES[3]);
        for text in [
            small.selected(true).unwrap(),
            large.selected(false).unwrap(),
        ] {
            assert!(text.ends_with("redacted"));
            assert!(!text.contains("sensitive") && !text.contains("private"));
        }
    }

    #[test]
    fn fresh_analysis_and_follow_up_keep_the_chosen_allowance() {
        let limit = InputLimit::CHOICES[3];
        let mut page = PageState::default();
        page.input_limit = limit;
        let text = format!("{}\nlast", "a".repeat(openrouter::MAX_INPUT));
        page.stage_terminal_output(text.clone());
        assert_eq!(page.input_limit, limit);
        assert_eq!(page.evidence, text.replace('\n', "\r"));
        assert!(page.attachment.is_none());
        page.task = Some(Task::Viewport);
        page.stage_terminal_output("next".into());
        assert_eq!(page.input_limit, limit);
        assert_eq!(page.attachment.as_deref(), Some("next"));
        assert_eq!(page.evidence, text.replace('\n', "\r"));
    }
}
