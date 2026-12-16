//! Plan the exact evidence from the user's current edits. A fitted copy
//! never reads the original snapshot, and never changes those edits.
use super::*;
use openrouter::InputLimit;

pub(super) struct Evidence {
    pub(super) bytes: usize,
    pub(super) oversized: bool,
    // The entire evidence when it fits, or an explicitly marked tail.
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

impl Preview {
    fn header(&self, command: &str, fit: bool) -> String {
        let mut result = format!("Open Terminal · {} · untrusted output", self.status);
        if self.earlier {
            result.push_str(" · earlier snapshot");
        }
        if fit {
            result.push_str(" · earlier output omitted to fit");
        } else if self.truncated {
            result.push_str(" · earlier output omitted");
        }
        if self.include_command {
            result.push_str("\nCommand\n");
            result.push_str(&visible(command));
        }
        result.push_str("\nOutput\n");
        result
    }

    pub(super) fn plan(&self, command: &str, limit: InputLimit) -> Evidence {
        let limit = limit.bytes();
        let mut header = self.header(command, false);
        let (size, output) = measure(&self.text, limit);
        let bytes = header.len() + size;
        let oversized = bytes > limit;
        let body = if oversized {
            header = self.header(command, true);
            let room = limit.saturating_sub(header.len());
            let start = output.ceil_char_boundary(output.len().saturating_sub(room));
            let tail = &output[start..];
            // Prefer whole recent lines, but keep part of an especially
            // long final error instead of returning only a trailing newline.
            if !output[..start].ends_with('\n')
                && let Some((_, rows)) = tail.split_once('\n')
                && !rows.trim().is_empty()
            {
                rows
            } else {
                tail
            }
        } else {
            &output
        };
        let text = (!oversized || !body.trim().is_empty()).then(|| {
            header.push_str(body);
            header
        });
        Evidence {
            bytes,
            oversized,
            text,
        }
    }
}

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
            preview.header("", false).len() + 32768 + 64001 + "final error 雪\n".len()
        );
        let selected = plan.selected(true).unwrap();
        assert!(selected.ends_with("earlier output omitted to fit\nOutput\nfinal error 雪\n"));
        assert!(!selected.contains("secret"));
        preview.include_command = true;
        let no_space = preview.plan(&"雪".repeat(5461), limit);
        assert!(no_space.selected(false).is_none() && no_space.selected(true).is_none());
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
