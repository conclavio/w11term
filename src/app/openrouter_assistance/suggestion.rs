//! One reviewed line, one pane and one semantic prompt. No key simulation,
//! clipboard write, group broadcast or automatic Enter.
use super::*;
use command_reference::ManualShell;
use w11term::{
    diagnostic_text::{approval_multiline_text, ssh_endpoint},
    events::{PromptToken, ShellPrompt},
    session::ClipboardPaste,
};

type Delivery =
    tokio::sync::oneshot::Receiver<Result<Option<w11term::session::PendingPaste>, String>>;

pub enum Action {
    Review(Arc<str>),
    Manual {
        code: Arc<str>,
        shell: ManualShell,
        edit: Option<Arc<()>>,
    },
    Edit(Arc<()>, String),
    UndoExample(Arc<()>),
    Prepare(Arc<()>, bool),
    Insert(Arc<()>, Arc<str>, bool),
    Cancel(Arc<()>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    tab: TabId,
    group: TabId,
    pane: u64,
    generation: u64,
    pub(super) prompt: PromptToken,
}

pub(super) struct Draft {
    target: Target,
    destination: String,
    line: Line,
    // No choice is offered while there is already an attachment.
    prepare: Option<bool>,
}

// A queued click must still identify the original review and the precise
// text it showed, even after an example is applied and undone.
#[derive(Clone)]
pub(crate) struct ExampleReview {
    id: TabId,
    ticket: Arc<()>,
    text: Arc<str>,
}

struct Line {
    ticket: Arc<()>,
    text: Arc<str>,
    previous: Option<Arc<str>>,
}

impl Line {
    fn new(text: Arc<str>) -> Self {
        Self {
            ticket: Arc::new(()),
            text,
            previous: None,
        }
    }

    fn matches(&self, ticket: &Arc<()>, text: &Arc<str>) -> bool {
        Arc::ptr_eq(ticket, &self.ticket) && Arc::ptr_eq(text, &self.text)
    }

    fn edit(&mut self, ticket: &Arc<()>, text: String) {
        if Arc::ptr_eq(ticket, &self.ticket) && self.text.as_ref() != text {
            self.text = text.into();
            self.previous = None;
        }
    }

    fn use_example(&mut self, review: &ExampleReview, text: Arc<str>) -> bool {
        if !self.matches(&review.ticket, &review.text) || !ClipboardPaste::reviewable_line(&text) {
            return false;
        }
        if text != self.text {
            self.previous = Some(std::mem::replace(&mut self.text, text));
            self.ticket = Arc::new(());
        }
        true
    }

    fn undo(&mut self, ticket: &Arc<()>) {
        if Arc::ptr_eq(ticket, &self.ticket)
            && let Some(previous) = self.previous.take()
        {
            *self = Self::new(previous);
        }
    }
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Suggestion(id, action))
}

pub(super) fn eligible(language: Option<&str>, code: &str) -> bool {
    language.is_some_and(|lang| {
        ["sh", "bash", "zsh", "shell", "fish"]
            .iter()
            .any(|s| lang.eq_ignore_ascii_case(s))
    }) && ClipboardPaste::reviewable_line(code)
}

fn manual_shell(language: Option<&str>, code: &str) -> Option<ManualShell> {
    if eligible(language, code) {
        return Some(ManualShell::Unix);
    }
    let lang = language?;
    if !ClipboardPaste::reviewable_line(code) {
        return None;
    }
    if ["powershell", "pwsh", "ps1"]
        .iter()
        .any(|s| lang.eq_ignore_ascii_case(s))
    {
        return Some(ManualShell::PowerShell);
    }
    ["cmd", "bat", "batch"]
        .iter()
        .any(|s| lang.eq_ignore_ascii_case(s))
        .then_some(ManualShell::Windows)
}

pub(super) fn manual_button(
    id: TabId,
    ctx: &ViewContext<TerminalApp>,
    language: Option<&str>,
    code: Arc<str>,
    edit: Option<Arc<()>>,
) -> View {
    let Some(shell) = manual_shell(language, &code) else {
        return View::empty();
    };
    let Some(lookup) = command_reference::Lookup::new(&code, shell, shell.platform()) else {
        return View::empty();
    };
    let label = format!("Look up {} manual", lookup.executable());
    title_tools::button(&label)
        .on_click(ctx.callback(move |_| {
            event(
                id,
                Action::Manual {
                    code: code.clone(),
                    shell,
                    edit: edit.clone(),
                },
            )
        }))
        .content(FontIcon::new().glyph("\u{e82d}"))
        .tooltip_with(title_tools::below(label))
}

pub(super) fn button(id: TabId, ctx: &ViewContext<TerminalApp>, code: Arc<str>) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .on_click(ctx.callback(move |_| event(id, Action::Review(code.clone()))))
        .content("Review command")
}

const CHANGED: &str =
    "The original SSH pane or prompt changed. Cancel and review again at a fresh shell prompt.";

impl TerminalApp {
    pub(super) fn suggestion_source(&self, pane: Option<(u64, u64)>) -> Option<(TabId, &LiveTab)> {
        let (pane, generation) = pane?;
        let tab = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(tab)?.page else {
            return None;
        };
        (live.session.is_direct_ssh_shell()
            && live.session.ssh_connection_generation() == Some(generation))
        .then_some((tab, live))
    }

    fn suggestion_target(
        &self,
        pane: u64,
        generation: u64,
    ) -> Result<(Target, String), &'static str> {
        let (tab, live) = self
            .suggestion_source(Some((pane, generation)))
            .ok_or(CHANGED)?;
        let Source::Ssh(options) = &live.source else {
            return Err(CHANGED);
        };
        let group = self.tabs.group_id(tab).ok_or(CHANGED)?;
        let frame = live.session.frames.load();
        if frame.connection_generation != generation
            || frame.prompt.is_some()
            || live.session.prompts.current().is_some()
            || live.device_busy
            || live.browsing_sessions()
            || self
                .outgoing
                .as_ref()
                .is_some_and(|t| t.includes_group(group))
        {
            return Err(CHANGED);
        }
        if self.broadcast_typing.is_some() {
            return Err("Turn off broadcast typing before inserting a suggested command.");
        }
        if live.read_only.get() {
            return Err("The original SSH pane is read-only.");
        }
        if frame.alternate {
            return Err("The original SSH pane is on the alternate screen.");
        }
        let Some(ShellPrompt::Ready(prompt)) = live.session.events.shell_prompt() else {
            return Err(
                "Return to a fresh SSH prompt with shell integration before reviewing a command.",
            );
        };
        let endpoint = ssh_endpoint(&options.user, &options.host, options.port);
        Ok((
            Target {
                tab,
                group,
                pane,
                generation,
                prompt,
            },
            format!("Pane {pane} · {}", approval_multiline_text(&endpoint)),
        ))
    }

    fn current_manual_review(&self, id: TabId) -> Option<&Draft> {
        if self.tabs.active_id() != Some(id) {
            return None;
        }
        let Page::OpenRouter(page) = &self.tabs.get(id)?.page else {
            return None;
        };
        let draft = page.suggestion.as_ref()?;
        if page.pending.is_some()
            || page.find.is_some()
            || page.link_picker.is_some()
            || page.recent_panel.is_some()
            || page.picker.is_some()
            || page.suggestion_pane()? != (draft.target.pane, draft.target.generation)
        {
            return None;
        }
        draft.check_destination(self).ok()?;
        Some(draft)
    }

    pub(in crate::app) fn manual_review_target(&self) -> Option<ExampleReview> {
        let id = self.tabs.active_id()?;
        let draft = self.current_manual_review(id)?;
        Some(ExampleReview {
            id,
            ticket: draft.line.ticket.clone(),
            text: draft.line.text.clone(),
        })
    }

    pub(in crate::app) fn use_example_in_review(
        &mut self,
        review: ExampleReview,
        text: Arc<str>,
    ) -> bool {
        if !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.current_manual_review(review.id).is_none()
        {
            return false;
        }
        self.openrouter_page(review.id)
            .and_then(|page| page.suggestion.as_mut())
            .is_some_and(|draft| draft.line.use_example(&review, text))
    }

    pub(super) fn suggestion_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(id)
            || !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
        {
            return;
        }
        let Some(page) = self.openrouter_page(id).filter(|p| {
            p.pending.is_none()
                && p.picker.is_none()
                && p.recent_panel.is_none()
                && p.opinion.is_none()
                && p.web.is_none()
                && matches!(p.library, library::Panel::Closed)
        }) else {
            return;
        };
        match action {
            Action::Manual { code, shell, edit } => {
                // Revalidate the exact revision shown when the user clicked.
                // A manual has no dependency on an SSH connection or prompt.
                let current = match edit {
                    Some(ticket) => page
                        .suggestion
                        .as_ref()
                        .is_some_and(|draft| draft.line.matches(&ticket, &code)),
                    None => page.conversation_visible() && page.has_snippet(&code),
                };
                if current
                    && let Some(lookup) =
                        command_reference::Lookup::new(&code, shell, shell.platform())
                {
                    self.open_recorded_reference(lookup, ctx);
                }
            }
            Action::Review(code) if page.suggestion.is_none() => {
                let Some((pane, generation)) = page.suggestion_pane() else {
                    return;
                };
                if !page
                    .turns
                    .iter()
                    .filter_map(|turn| turn.formatted.get())
                    .any(|f| f.commands.iter().any(|s| Arc::ptr_eq(s, &code)))
                {
                    return;
                }
                page.review = None;
                let target = self.suggestion_target(pane, generation);
                let Some(page) = self.openrouter_page(id) else {
                    return;
                };
                match target {
                    Ok((target, destination)) => {
                        page.prepare_result = false;
                        page.suggestion = Some(Draft {
                            target,
                            destination,
                            line: Line::new(code),
                            prepare: page.can_attach().then_some(false),
                        });
                        page.status = None;
                    }
                    Err(reason) => page.status = Some(reason.into()),
                }
            }
            Action::Edit(ticket, text) => {
                if let Some(draft) = &mut page.suggestion {
                    draft.line.edit(&ticket, text);
                }
            }
            Action::UndoExample(ticket) => {
                if let Some(draft) = &mut page.suggestion {
                    draft.line.undo(&ticket);
                }
            }
            Action::Prepare(ticket, enabled) => {
                if let Some(draft) = &mut page.suggestion
                    && Arc::ptr_eq(&ticket, &draft.line.ticket)
                    && draft.prepare.is_some()
                {
                    draft.prepare = Some(enabled);
                }
            }
            Action::Cancel(ticket) => {
                page.suggestion
                    .take_if(|draft| Arc::ptr_eq(&ticket, &draft.line.ticket));
            }
            Action::Insert(ticket, text, prepare) => {
                let pane = page.suggestion_pane();
                let Some(draft) = page.suggestion.take_if(|draft| {
                    pane == Some((draft.target.pane, draft.target.generation))
                        && draft.line.matches(&ticket, &text)
                        && draft.prepare.unwrap_or(false) == prepare
                        && ClipboardPaste::reviewable_line(&text)
                }) else {
                    return;
                };
                let target = draft.target;
                let result = self.insert_suggestion(draft);
                let Some(page) = self.openrouter_page(id) else {
                    return;
                };
                match result {
                    Err(reason) => page.status = Some(reason.into()),
                    Ok(ack) => {
                        let (ticket, _) = page.begin("Waiting for the SSH pane…", false);
                        run(ctx, id, ticket, move |_| {
                            let delivered = ack.blocking_recv().map_err(|_| anyhow::anyhow!("SSH input was not acknowledged. Check the original pane before trying again."))?
                                .map_err(anyhow::Error::msg)?;
                            anyhow::ensure!(delivered.is_none(), "SSH insertion was not confirmed");
                            Ok(Outcome::Inserted(target, prepare))
                        });
                    }
                }
            }
            _ => (),
        }
    }

    fn insert_suggestion(&self, draft: Draft) -> Result<Delivery, &'static str> {
        let target = draft.target;
        draft.check_destination(self)?;
        if !self.paste_window_is_foreground() {
            return Err(CHANGED);
        }
        let Page::Terminal(live) = &self.tabs.get(target.tab).ok_or(CHANGED)?.page else {
            return Err(CHANGED);
        };
        let (reply, ack) = tokio::sync::oneshot::channel();
        let request = ClipboardPaste::InsertReviewed {
            text: draft.line.text.to_string(),
            prompt: target.prompt,
        };
        live.session
            .input
            .send(Command::ClipboardPaste(request, reply))
            .map_err(|_| CHANGED)?;
        Ok(ack)
    }

    /// The user opted in for this insertion only. Never switch tabs from a
    /// background notification, read another command or approve a request.
    pub(in crate::app) fn prepare_reviewed_result(&mut self) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        if !page.awaiting_result_draft() {
            return;
        }
        let Ok((_, entry)) = self.reviewed_for_analysis(id, page) else {
            return;
        };
        if let Some(page) = self.openrouter_page(id)
            && page.attach_output(
                &entry,
                command_history::analysis_excerpt_with_budget(
                    &entry,
                    None,
                    page.input_limit.bytes(),
                ),
            )
        {
            page.staged_review = true;
            page.status = Some(
                "Reviewed result added to your draft. Check the output before sending.".into(),
            );
        }
    }

    pub(super) fn show_inserted_command(
        &mut self,
        id: TabId,
        target: Target,
        ctx: &ComponentContext<Self>,
    ) {
        // Do not switch the user back after they have navigated away.
        if self.tabs.active_id() == Some(id)
            && self.can_open_window_dialog()
            && self.picker.is_none()
            && self.switcher.is_none()
            && self.paste_window_is_foreground()
            && self.tabs.group_id(target.tab) == Some(target.group)
            && self
                .suggestion_source(Some((target.pane, target.generation)))
                .is_some_and(|(tab, _)| tab == target.tab)
        {
            self.tabs.select(target.tab);
            self.sync_selection(ctx);
            self.activate(ctx);
        }
    }
}

impl PageState {
    fn awaiting_result_draft(&self) -> bool {
        self.prepare_result
            && self.review.is_none()
            && self.redaction.is_none()
            && self.conversation_visible()
            && self.can_attach()
    }
}

impl Draft {
    fn check_destination(&self, app: &TerminalApp) -> Result<(), &'static str> {
        let (target, destination) =
            app.suggestion_target(self.target.pane, self.target.generation)?;
        if target != self.target || destination != self.destination {
            return Err(CHANGED);
        }
        Ok(())
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
    ) -> View {
        let mut issue = self.check_destination(app).err();
        if !ClipboardPaste::reviewable_line(&self.line.text) {
            issue = Some(
                "Use one line of up to 4096 bytes without hidden formatting or control characters.",
            );
        }
        let undo = if self.line.previous.is_some() {
            let ticket = self.line.ticket.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .on_click(ctx.callback(move |_| event(id, Action::UndoExample(ticket.clone()))))
                .content("Undo example")
        } else {
            View::empty()
        };
        let edit = self.line.ticket.clone();
        let cancel = self.line.ticket.clone();
        let insert = self.line.ticket.clone();
        let ticket = self.line.ticket.clone();
        let prepare = self.prepare.unwrap_or(false);
        let option =
            if self.prepare.is_some() {
                CheckBox::new()
                    .is_checked(prepare)
                    .on_is_checked_changed(ctx.callback(move |enabled| {
                        event(id, Action::Prepare(ticket.clone(), enabled))
                    }))
                    .content("Prepare a follow-up with this result")
            } else {
                View::empty()
            };
        let text = self.line.text.clone();
        ScrollViewer::new().content(StackPanel::new().max_width(760.0).margin(16.0).spacing(12.0).children((
            TextBlock::new().text("Review suggested command").font_size(22.0),
            TextBlock::new().text(&self.destination).font_weight(FontWeight::SEMI_BOLD).text_wrapping(TextWrapping::Wrap),
            TextBlock::new().text("Check the entire line, including pipes and chained commands. Insert sends it to this SSH prompt without Enter. You decide whether to run it there.").text_wrapping(TextWrapping::Wrap),
            TextBox::new().automation_name("Suggested SSH command").text(self.line.text.as_ref())
                .text_wrapping(TextWrapping::Wrap)
                .on_text_changed(ctx.callback(move |s|event(id,Action::Edit(edit.clone(),s)))),
            undo,
            option,
            TextBlock::new().text(issue.unwrap_or(if prepare {
                "When you return, the matched result goes into an editable draft without the command line. You review and send it separately."
            } else {
                "No output will be shared unless you attach it and review a follow-up."
            })).text_wrapping(TextWrapping::Wrap),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                manual_button(id, ctx, Some("sh"), text.clone(), Some(self.line.ticket.clone())),
                Button::new().is_enabled(issue.is_none())
                    .on_click(ctx.callback(move |_|event(id,Action::Insert(insert.clone(),text.clone(),prepare))))
                    .content("Insert without Enter"),
                Button::new().on_click(ctx.callback(move |_|event(id,Action::Cancel(cancel.clone())))).content("Cancel"),
            )),
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_or_undoing_an_example_rejects_queued_actions_for_the_previous_line() {
        let mut line = Line::new("git log".into());
        let review = |line: &Line| ExampleReview {
            id: 7,
            ticket: line.ticket.clone(),
            text: line.text.clone(),
        };
        let original = review(&line);
        for invalid in ["one\ntwo", "ls\u{200e} -l", ""] {
            assert!(!line.use_example(&original, invalid.into()));
        }
        assert!(line.use_example(&original, "git log --oneline".into()));
        let replacement = review(&line);
        line.edit(&original.ticket, "stale".into());
        line.undo(&original.ticket);
        assert!(line.matches(&replacement.ticket, &replacement.text));
        line.undo(&replacement.ticket);
        assert_eq!(&*line.text, "git log");
        assert!(!line.matches(&original.ticket, &original.text));
        assert!(!line.use_example(&original, "stale".into()));
        let restored = review(&line);
        assert!(line.use_example(&restored, "git log --stat".into()));
        let current = review(&line);
        line.edit(&current.ticket, "git log -1".into());
        line.undo(&current.ticket);
        assert_eq!(&*line.text, "git log -1");
        assert!(!line.use_example(&current, "stale".into()));
    }

    #[test]
    fn result_preparation_is_one_shot_and_never_replaces_a_draft() {
        let mut page = PageState::default();
        page.turns.push(Turn {
            attachment: None,
            question: String::new(),
            output: None,
            reply: Reply {
                text: "answer".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        page.question = "existing question".into();
        assert!(!page.awaiting_result_draft());
        page.prepare_result = true;
        page.attachment = Some(Attachment::Command("manual".into()));
        assert!(!page.awaiting_result_draft());
        page.detach();
        assert!(!page.awaiting_result_draft());
        page.prepare_result = true;
        page.recent_panel = Some(Box::default());
        assert!(!page.awaiting_result_draft());
        page.recent_panel = None;
        assert!(page.awaiting_result_draft());
        let mut entry = wezterm_term::CompletedCommand {
            id: 37,
            start_token: Some(4),
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: Some("check private-argument".into()),
            reported_directory: None,
            output: Err("Command output left scrollback"),
            exit_code: Some(1),
        };
        assert!(!page.attach_output(&entry, command_history::analysis_excerpt(&entry, None)));
        assert!(page.attachment.is_none());
        entry.output = Ok(String::new());
        assert!(page.attach_output(&entry, command_history::analysis_excerpt(&entry, None)));
        assert!(page.draft_text().contains("exit 1"));
        assert!(!page.draft_text().contains("private-argument"));
        assert_eq!(page.question, "existing question");
        assert!(page.review.is_none() && !page.prepare_result);
        page.detach();
        page.prepare_result = true;
        page.switch_away();
        page.resume(page.sequence);
        assert!(!page.awaiting_result_draft());
        assert_eq!(page.question, "existing question");
    }

    #[test]
    fn manual_lookup_supports_windows_without_enabling_shell_insertion() {
        for name in ["PowerShell", "pwsh", "CMD", "ps1", "bat", "batch"] {
            assert_eq!(
                manual_shell(Some(name), "git.exe log"),
                Some(if ["CMD", "bat", "batch"].contains(&name) {
                    ManualShell::Windows
                } else {
                    ManualShell::PowerShell
                })
            );
            assert!(!eligible(Some(name), "git.exe log"));
        }
        assert_eq!(
            manual_shell(Some("bash"), "sudo uptime"),
            Some(ManualShell::Unix)
        );
        assert_eq!(manual_shell(Some("text"), "uptime"), None);
        assert_eq!(manual_shell(Some("sh"), "uptime\nwhoami"), None);
        assert_eq!(manual_shell(Some("pwsh"), "a\u{200e}b"), None);
    }

    #[test]
    fn review_is_limited_to_single_line_shell_fences() {
        for language in [None, Some("text"), Some("console"), Some("json")] {
            assert!(!eligible(language, "uptime"));
        }
        assert!(eligible(Some("Bash"), "uptime"));
        assert!(!eligible(Some("sh"), "one\ntwo"));
        assert!(!eligible(Some("sh"), "a\u{200e}b"));
    }
}
