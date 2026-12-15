//! Import a snapshot of an existing Open Terminal run. No model or SSH key
//! reaches this client, and the connection is dropped on close or attachment.
use super::*;
use openrouter::webui::terminal::{Connection, Output, Process};

mod view;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    address: String,
    session: String,
    key: Zeroizing<String>,
    key_ticket: Arc<()>,
    connection: Option<Arc<Connection>>,
    rows: Vec<Process>,
    preview: Option<Preview>,
}

struct Preview {
    index: usize,
    status: String,
    truncated: bool,
    text: String,
    include_command: bool,
}

pub enum Edit {
    Close,
    Back,
    Address(String),
    Session(String),
    Key(Arc<()>, Zeroizing<String>),
    List,
    Read(usize),
    Text(String),
    Include(bool),
    Use,
}

pub enum Change {
    Listed(Arc<Connection>, Vec<Process>),
    Loaded(usize, Output),
}

fn event(id: TabId, ticket: Arc<()>, edit: Edit) -> Message {
    message(Action::TerminalOutput(id, ticket, edit))
}

impl Preview {
    fn new(index: usize, output: Output) -> Self {
        let mut status = output.status;
        if let Some(code) = output.exit_code {
            status.push_str(&format!(" · exit {code}"));
        }
        let text = display_safe(&output.text)
            .replace("\r\n", "\r")
            .replace('\n', "\r");
        // Retain the tail, including the last error and exit diagnostics.
        // Leave room for the evidence header, even on truncated responses.
        let start = text.ceil_char_boundary(text.len().saturating_sub(openrouter::MAX_INPUT - 256));
        Self {
            index,
            status,
            truncated: output.truncated || start != 0,
            text: text[start..].into(),
            include_command: false,
        }
    }

    fn as_evidence(&self, command: &str) -> Result<String, String> {
        let mut result = format!("Open Terminal · {} · untrusted output", self.status);
        if self.truncated {
            result.push_str(" · earlier output omitted");
        }
        if self.include_command {
            result.push_str("\nCommand\n");
            result.push_str(&display_safe(command));
        }
        result.push_str("\nOutput\n");
        result.push_str(&self.text);
        let result = result.replace("\r\n", "\n").replace('\r', "\n");
        if result.len() > openrouter::MAX_INPUT {
            return Err(
                "Shorten the preview or omit the command to fit the 16 KiB evidence limit.".into(),
            );
        }
        Ok(result)
    }
}

impl Panel {
    fn change_destination(&mut self) {
        self.key_ticket = Arc::new(());
        self.key = Zeroizing::default();
    }
}

impl PageState {
    pub(super) fn open_terminal_output(&mut self) {
        if !self.loaded
            || !self.show_settings
            || self.direct.editing()
            || !self.conversation_visible()
            || self.redaction_pending()
        {
            return;
        }
        self.key = Zeroizing::default();
        self.review = None;
        self.status = None;
        self.terminal_output = Some(Box::default());
    }

    pub(super) fn finish_terminal_output(&mut self, change: Change) {
        let Some(panel) = self.terminal_output.as_mut() else {
            return;
        };
        panel.ticket = Arc::new(());
        match change {
            Change::Listed(connection, rows) => {
                panel.connection = Some(connection);
                panel.rows = rows;
                panel.preview = None;
                panel.change_destination();
            }
            Change::Loaded(index, output) if index < panel.rows.len() => {
                panel.preview = Some(Preview::new(index, output));
            }
            _ => {}
        }
    }

    pub(super) fn terminal_output_action(
        &mut self,
        id: TabId,
        owner: Arc<()>,
        edit: Edit,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        let Some(panel) = self
            .terminal_output
            .as_mut()
            .filter(|p| Arc::ptr_eq(&p.ticket, &owner))
        else {
            return;
        };
        if matches!(edit, Edit::Close) {
            if let Some(cancel) = self.pending.take().and_then(|p| p.cancel) {
                cancel.store(true, Ordering::Release);
            }
            self.terminal_output = None;
            self.status = None;
            return;
        }
        if self.pending.is_some() {
            return;
        }
        let setup = panel.connection.is_none();
        match edit {
            Edit::Back => {
                if panel.preview.take().is_none() {
                    panel.connection = None;
                    panel.rows.clear();
                    panel.change_destination();
                }
                panel.ticket = Arc::new(());
                self.status = None;
            }
            Edit::Address(address) if setup && address != panel.address => {
                panel.change_destination();
                panel.address = address;
            }
            Edit::Session(session) if setup => panel.session = session,
            Edit::Key(ticket, value) if setup && Arc::ptr_eq(&ticket, &panel.key_ticket) => {
                panel.key = value
            }
            Edit::List if panel.preview.is_none() => {
                let connection = match &panel.connection {
                    Some(connection) => connection.clone(),
                    None => match Connection::new(&panel.address, &panel.key, panel.session.trim())
                    {
                        Ok(connection) => Arc::new(connection),
                        Err(error) => {
                            self.status = Some(format!("{error:#}"));
                            return;
                        }
                    },
                };
                let (ticket, cancel) = self.begin("Reading Open Terminal commands…", true);
                run(ctx, id, ticket, move |stopped| {
                    let cancel = cancel.unwrap();
                    let rows = connection.list(|| stopped() || cancel.load(Ordering::Acquire))?;
                    Ok(Outcome::TerminalOutput(Change::Listed(connection, rows)))
                });
            }
            Edit::Read(index) if panel.preview.is_none() => {
                let Some(connection) = panel.connection.clone() else {
                    return;
                };
                let Some(row) = panel.rows.get(index).cloned() else {
                    return;
                };
                let (ticket, cancel) = self.begin("Reading command output…", true);
                run(ctx, id, ticket, move |stopped| {
                    let cancel = cancel.unwrap();
                    let output =
                        connection.output(&row, || stopped() || cancel.load(Ordering::Acquire))?;
                    Ok(Outcome::TerminalOutput(Change::Loaded(index, output)))
                });
            }
            Edit::Text(text) => {
                if let Some(preview) = &mut panel.preview {
                    preview.text = text;
                }
            }
            Edit::Include(include) => {
                if let Some(preview) = &mut panel.preview {
                    preview.include_command = include;
                }
            }
            Edit::Use => {
                let Some(preview) = &panel.preview else {
                    return;
                };
                let Some(row) = panel.rows.get(preview.index) else {
                    return;
                };
                let Ok(text) = preview.as_evidence(&row.command) else {
                    return;
                };
                self.terminal_output = None;
                if self.quote_target().is_some() {
                    self.stage_excerpt(Attachment::TerminalOutput {
                        terminal_output: text,
                    });
                } else {
                    self.switch_away();
                    self.set_settings_visible(
                        !self.can_submit() || self.selected_model().is_empty(),
                    );
                    self.pane = None;
                    self.source_tab = None;
                    self.task = Some(Task::Explain);
                    self.set_evidence(Ok(text));
                    self.input_edited = true;
                }
                self.status = Some(
                    "Open Terminal output staged. Review the text and destination before sending."
                        .into(),
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_output_keeps_the_tail_on_a_character_boundary_and_excludes_the_command() {
        let mut preview = Preview::new(
            0,
            Output {
                text: format!("{}\nfinal error", "界".repeat(10000)),
                status: "done".into(),
                exit_code: Some(2),
                truncated: false,
            },
        );
        let text = preview.as_evidence("private").unwrap();
        assert!(text.contains("exit 2") && text.contains("earlier output omitted"));
        assert!(text.ends_with("\nfinal error") && !text.contains("private"));
        preview.include_command = true;
        assert!(
            preview
                .as_evidence("private")
                .unwrap()
                .contains("\nCommand\nprivate\n")
        );
        assert!(preview.as_evidence(&"x".repeat(400)).is_err());
    }
}
