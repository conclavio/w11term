//! Import a snapshot of an existing Open Terminal run. No model or SSH key
//! reaches this client, and the connection is dropped on close or attachment.
use super::*;
use openrouter::webui::terminal::{Connection, Output, Process};

mod browser;
mod refresh;
mod view;

#[derive(Default)]
pub(super) struct Panel {
    ticket: Arc<()>,
    address: String,
    session: String,
    key: Zeroizing<String>,
    destination: Arc<()>,
    connection: Option<Arc<Connection>>,
    rows: Vec<Process>,
    browser: browser::Browser,
    preview: Option<Preview>,
    latest: Option<Preview>,
    editor_revision: u64,
}

struct Preview {
    index: usize,
    status: String,
    truncated: bool,
    text: String,
    original: [u8; 32],
    earlier: bool,
    include_command: bool,
}

pub enum Edit {
    Close,
    Back,
    Address(String),
    Session(Arc<()>, String),
    Key(Arc<()>, Zeroizing<String>),
    List(Arc<()>),
    Filter(String),
    Page(u64, usize),
    Read(u64, usize),
    Refresh,
    Keep,
    Replace,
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
            original: refresh::fingerprint(&text[start..]),
            earlier: false,
            text: text[start..].into(),
            include_command: false,
        }
    }

    fn as_evidence(&self, command: &str) -> Result<String, String> {
        const TOO_LONG: &str =
            "Shorten the preview or omit the command to fit the 256 KiB evidence limit.";
        // Only CRLF normalization can shrink a pasted edit. Bound the work
        // before revealing invisible characters as the analysis editor does.
        if self.text.len() > 2 * openrouter::MAX_INPUT {
            return Err(TOO_LONG.into());
        }
        let mut result = format!("Open Terminal · {} · untrusted output", self.status);
        if self.earlier {
            result.push_str(" · earlier snapshot");
        }
        if self.truncated {
            result.push_str(" · earlier output omitted");
        }
        if self.include_command {
            result.push_str("\nCommand\n");
            result.push_str(&display_safe(command));
        }
        result.push_str("\nOutput\n");
        result.push_str(&display_safe(&self.text));
        let result = result.replace("\r\n", "\n").replace('\r', "\n");
        if result.len() > openrouter::MAX_INPUT {
            return Err(TOO_LONG.into());
        }
        Ok(result)
    }
}

impl Panel {
    fn refresh_matches(&mut self) {
        self.browser.refresh(
            self.rows
                .iter()
                .map(|row| (row.command.as_str(), row.status.as_str(), row.exit_code)),
        );
    }

    fn clear_key(&mut self) {
        self.destination = Arc::new(());
        self.key = Zeroizing::default();
    }

    fn update_setup(&mut self, edit: Edit) {
        match edit {
            Edit::Address(address) if address != self.address => {
                // Keep the URL input alive while retiring all controls that
                // could send credentials or a session ID to the old URL.
                self.clear_key();
                self.session.clear();
                self.address = address;
            }
            Edit::Session(owner, session) if Arc::ptr_eq(&owner, &self.destination) => {
                self.session = session;
            }
            Edit::Key(owner, key) if Arc::ptr_eq(&owner, &self.destination) => self.key = key,
            _ => {}
        }
    }

    fn can_list(&self, owner: &Arc<()>) -> bool {
        self.preview.is_none() && Arc::ptr_eq(owner, &self.destination)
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
                panel.refresh_matches();
                panel.preview = None;
                panel.clear_key();
            }
            Change::Loaded(index, output)
                if index < panel.rows.len()
                    && panel.preview.as_ref().is_none_or(|p| p.index == index)
                    && panel.latest.is_none() =>
            {
                // The list may still say running when the selected job exited.
                let row = &mut panel.rows[index];
                if row.status != output.status || row.exit_code != output.exit_code {
                    row.status.clone_from(&output.status);
                    row.exit_code = output.exit_code;
                    panel.refresh_matches();
                }
                self.status = panel
                    .received(Preview::new(index, output))
                    .map(str::to_owned);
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
        if panel.latest.is_some() {
            if let Some(status) = panel.resolve_refresh(edit) {
                self.status = Some(status.into());
            }
            return;
        }
        let setup = panel.connection.is_none();
        match edit {
            Edit::Back if !setup => {
                if panel.preview.take().is_none() {
                    panel.connection = None;
                    panel.rows.clear();
                    panel.browser = browser::Browser::default();
                    panel.clear_key();
                }
                panel.ticket = Arc::new(());
                self.status = None;
            }
            Edit::List(destination) if panel.can_list(&destination) => {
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
            other if setup => panel.update_setup(other),
            Edit::Filter(text) if panel.preview.is_none() && panel.browser.filter != text => {
                panel.browser.filter = text;
                panel.browser.page = 0;
                panel.refresh_matches();
            }
            Edit::Page(revision, page) if panel.preview.is_none() => {
                panel.browser.go_to(revision, page);
            }
            Edit::Read(..) | Edit::Refresh => {
                let Some(index) = panel.requested_index(edit) else {
                    return;
                };
                let Some(connection) = panel.connection.clone() else {
                    return;
                };
                let Some(row) = panel.rows.get(index).cloned() else {
                    return;
                };
                let refreshing = panel.preview.is_some();
                let (ticket, cancel) = self.begin(
                    if refreshing {
                        "Checking for new output…"
                    } else {
                        "Reading command output…"
                    },
                    true,
                );
                run(ctx, id, ticket, move |stopped| {
                    let cancel = cancel.unwrap();
                    let output = connection
                        .output(&row, || stopped() || cancel.load(Ordering::Acquire))
                        .map_err(|error| {
                            if refreshing {
                                error
                                    .context("Refresh failed. The previous snapshot is still open.")
                            } else {
                                error
                            }
                        })?;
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
    fn changing_the_url_retires_the_session_key_and_queued_list_request() {
        let mut panel = Panel::default();
        let first = "https://example.org/first";
        panel.update_setup(Edit::Address(first.into()));
        let old = panel.destination.clone();
        panel.update_setup(Edit::Session(old.clone(), "session-one".into()));
        panel.update_setup(Edit::Key(old.clone(), Zeroizing::new("key-one".into())));
        // A redundant change notification must not erase valid edits.
        panel.update_setup(Edit::Address(first.into()));
        assert!(panel.can_list(&old));
        assert_eq!(panel.session, "session-one");
        assert_eq!(panel.key.as_str(), "key-one");

        panel.update_setup(Edit::Address("https://example.org/second".into()));
        assert!(!panel.can_list(&old));
        assert!(panel.session.is_empty() && panel.key.is_empty());
        let current = panel.destination.clone();
        panel.update_setup(Edit::Session(current.clone(), "session-two".into()));
        panel.update_setup(Edit::Key(current.clone(), Zeroizing::new("key-two".into())));
        panel.update_setup(Edit::Session(old.clone(), "late-session".into()));
        panel.update_setup(Edit::Key(old.clone(), Zeroizing::new("late-key".into())));
        assert_eq!(panel.session, "session-two");
        assert_eq!(panel.key.as_str(), "key-two");
        assert!(panel.can_list(&current));

        panel.update_setup(Edit::Address(first.into()));
        assert!(!panel.can_list(&old));
        assert!(panel.session.is_empty() && panel.key.is_empty());
    }

    #[test]
    fn pasted_edits_fit_only_if_the_full_visible_text_fits_the_analysis_editor() {
        let mut preview = Preview {
            index: 0,
            status: "done".into(),
            truncated: false,
            original: [0; 32],
            earlier: false,
            text: format!(
                "{}final error",
                "\u{200b}".repeat(openrouter::MAX_INPUT / 4)
            ),
            include_command: false,
        };
        assert!(preview.text.len() < openrouter::MAX_INPUT);
        assert!(preview.as_evidence("").is_err());
        preview.text = "\u{200b}\r\nfinal error".into();
        let visible = preview.as_evidence("").unwrap();
        assert!(visible.ends_with("\\u{200b}\nfinal error"));
        preview
            .text
            .push_str(&"x".repeat(openrouter::MAX_INPUT - visible.len()));
        let full = preview.as_evidence("").unwrap();
        assert_eq!(full.len(), openrouter::MAX_INPUT);
        let mut page = PageState::default();
        assert_eq!(page.prepare_text(&full), full.replace('\n', "\r"));
        assert!(page.status.is_none());
        preview.text.push('x');
        assert!(preview.as_evidence("").is_err());
    }

    #[test]
    fn late_output_keeps_the_tail_on_a_character_boundary_and_excludes_the_command() {
        let mut preview = Preview::new(
            0,
            Output {
                text: format!(
                    "{}\nfinal error",
                    "界".repeat((openrouter::MAX_INPUT - 16) / 3)
                ),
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
