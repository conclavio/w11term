use super::*;
use clipboard_paste::Origin;
use w11term::{diagnostic_text::approval_text_preview, sftp::ComparisonArchive, terminal};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Use,
    Compare,
    Clear,
}

impl Operation {
    pub(super) fn identity(self) -> &'static str {
        match self {
            Self::Use => "use_pane_text_reference",
            Self::Compare => "compare_pane_text",
            Self::Clear => "clear_pane_text_reference",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    operation: Operation,
    origin: Option<Origin>,
    revision: u64,
}

impl Request {
    pub(super) fn identity(self) -> &'static str {
        self.operation.identity()
    }
}

pub struct Capture {
    label: String,
    text: String,
}

#[derive(Default)]
pub(super) struct State {
    reference: Option<Arc<Capture>>,
    revision: u64,
    pending: bool,
}

impl State {
    pub(super) fn actions(
        &self,
        origin: Option<Origin>,
        available: bool,
    ) -> [(Request, &'static str, bool); 3] {
        let ready = available && origin.is_some() && !self.pending;
        [
            (Operation::Use, "Use visible pane text as reference", ready),
            (
                Operation::Compare,
                "Compare visible pane text with reference",
                ready && self.reference.is_some(),
            ),
            (
                Operation::Clear,
                "Clear pane text reference",
                self.pending || self.reference.is_some(),
            ),
        ]
        .map(|(operation, label, enabled)| {
            (
                Request {
                    operation,
                    origin,
                    revision: self.revision,
                },
                label,
                enabled,
            )
        })
    }

    fn begin(&mut self) -> u64 {
        self.revision += 1;
        self.pending = true;
        self.revision
    }

    fn clear(&mut self) {
        self.revision += 1;
        self.pending = false;
        self.reference = None;
    }

    pub(super) fn finish(
        &mut self,
        revision: u64,
        capture: Result<Capture, String>,
    ) -> Option<String> {
        if revision != self.revision || !self.pending {
            return None;
        }
        self.pending = false;
        self.revision += 1;
        Some(match capture {
            Ok(capture) => {
                let status = format!("Pane text reference set · {}", capture.label);
                self.reference = Some(Arc::new(capture));
                status
            }
            Err(error) => format!("Could not set pane text reference. {error}"),
        })
    }
}

fn capture(label: String, frame: &terminal::Snapshot) -> Result<Capture, String> {
    let text = terminal::comparison_viewport(frame)?;
    if text.is_empty() {
        return Err("The viewport contains no visible text.".into());
    }
    Ok(Capture { label, text })
}

impl TerminalApp {
    pub(super) fn compare_pane_text_action(
        &mut self,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if request.revision != self.pane_text.revision {
            return;
        }
        if request.operation == Operation::Clear {
            self.pane_text.clear();
            self.export.status = Some("Pane text reference cleared".into());
            return;
        }
        if self.pane_text.pending || !self.can_open_window_dialog() || self.export.pending.is_some()
        {
            return;
        }
        let Some(origin) = request
            .origin
            .filter(|origin| Some(*origin) == self.paste_origin())
        else {
            return;
        };
        let Some(app_tab) = self.tabs.active() else {
            return;
        };
        let Page::Terminal(tab) = &app_tab.page else {
            return;
        };
        let frame = tab.session.frames.load();
        if frame.connection_generation != origin.connection
            || frame.prompt.is_some()
            || tab.device_busy
            || tab.browsing_sessions()
        {
            return;
        }
        let name = app_tab
            .pane_name()
            .map_or(app_tab.label.as_str(), |name| name.as_str());
        let label = format!(
            "Pane {} · {}",
            origin.pane,
            approval_text_preview(name, 120)
        );
        self.export.status = None;
        match request.operation {
            Operation::Use => {
                let revision = self.pane_text.begin();
                ctx.spawn_background_with_rejection(
                    move |_| Message::PaneTextCaptured(revision, capture(label, &frame)),
                    Message::PaneTextCaptured(
                        revision,
                        Err("The text reader is unavailable.".into()),
                    ),
                );
            }
            Operation::Compare => {
                let Some(reference) = self.pane_text.reference.clone() else {
                    return;
                };
                self.inspect_pane_text(
                    move || {
                        let current = capture(label, &frame).map_err(anyhow::Error::msg)?;
                        ComparisonArchive::pane_text(
                            (
                                format!("Reference · {}", reference.label),
                                reference.text.clone(),
                            ),
                            (format!("Current · {}", current.label), current.text),
                        )
                    },
                    ctx,
                );
            }
            Operation::Clear => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Capture {
        Capture {
            label: "Pane 7".into(),
            text: "before".into(),
        }
    }

    #[test]
    fn clearing_a_pending_reference_prevents_a_late_capture_from_restoring_it() {
        let mut state = State::default();
        let revision = state.begin();
        assert!(state.actions(None, false)[2].2);
        state.clear();
        assert!(state.finish(revision, Ok(sample())).is_none());
        assert!(state.reference.is_none());
        assert!(!state.actions(None, false)[2].2);
    }

    #[test]
    fn rejected_replacements_keep_the_last_reference_and_invalidate_old_requests() {
        let mut state = State::default();
        let initial = state.begin();
        state.finish(initial, Ok(sample())).unwrap();
        let previous = state.revision;
        let next = state.begin();
        assert!(
            state
                .finish(next, Err("empty".into()))
                .unwrap()
                .contains("empty")
        );
        assert_ne!(state.revision, previous);
        assert_eq!(state.reference.as_ref().unwrap().text, "before");
        assert!(state.finish(next, Ok(sample())).is_none());
        state.clear();
        assert!(state.reference.is_none());
    }
}
