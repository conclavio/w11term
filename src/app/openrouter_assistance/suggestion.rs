//! One reviewed line, one pane and one semantic prompt. No key simulation,
//! clipboard write, group broadcast or automatic Enter.
use super::*;
use w11term::{
    diagnostic_text::{approval_multiline_text, ssh_endpoint},
    events::{PromptToken, ShellPrompt},
    session::ClipboardPaste,
};

type Delivery =
    tokio::sync::oneshot::Receiver<Result<Option<w11term::session::PendingPaste>, String>>;

pub enum Action {
    Review(Arc<str>),
    Edit(Arc<()>, String),
    Insert(Arc<()>, Arc<str>),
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
    ticket: Arc<()>,
    text: Arc<str>,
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
                        page.suggestion = Some(Draft {
                            target,
                            destination,
                            ticket: Arc::new(()),
                            text: code,
                        });
                        page.status = None;
                    }
                    Err(reason) => page.status = Some(reason.into()),
                }
            }
            Action::Edit(ticket, text) => {
                if let Some(draft) = &mut page.suggestion
                    && Arc::ptr_eq(&ticket, &draft.ticket)
                    && draft.text.as_ref() != text
                {
                    draft.text = text.into();
                }
            }
            Action::Cancel(ticket) => {
                page.suggestion
                    .take_if(|draft| Arc::ptr_eq(&ticket, &draft.ticket));
            }
            Action::Insert(ticket, text) => {
                let pane = page.suggestion_pane();
                let Some(draft) = page.suggestion.take_if(|draft| {
                    pane == Some((draft.target.pane, draft.target.generation))
                        && Arc::ptr_eq(&ticket, &draft.ticket)
                        && Arc::ptr_eq(&text, &draft.text)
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
                            Ok(Outcome::Inserted(target))
                        });
                    }
                }
            }
            _ => (),
        }
    }

    fn insert_suggestion(&self, draft: Draft) -> Result<Delivery, &'static str> {
        let target = draft.target;
        let (current, destination) = self.suggestion_target(target.pane, target.generation)?;
        if current != target
            || destination != draft.destination
            || !self.paste_window_is_foreground()
        {
            return Err(CHANGED);
        }
        let Page::Terminal(live) = &self.tabs.get(target.tab).ok_or(CHANGED)?.page else {
            return Err(CHANGED);
        };
        let (reply, ack) = tokio::sync::oneshot::channel();
        let request = ClipboardPaste::InsertReviewed {
            text: draft.text.to_string(),
            prompt: target.prompt,
        };
        live.session
            .input
            .send(Command::ClipboardPaste(request, reply))
            .map_err(|_| CHANGED)?;
        Ok(ack)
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

impl Draft {
    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
    ) -> View {
        let mut issue = app
            .suggestion_target(self.target.pane, self.target.generation)
            .and_then(|(current, destination)| {
                if current == self.target && destination == self.destination {
                    Ok(())
                } else {
                    Err(CHANGED)
                }
            })
            .err();
        if !ClipboardPaste::reviewable_line(&self.text) {
            issue = Some(
                "Use one line of up to 4096 bytes without hidden formatting or control characters.",
            );
        }
        let edit = self.ticket.clone();
        let cancel = self.ticket.clone();
        let insert = self.ticket.clone();
        let text = self.text.clone();
        ScrollViewer::new().content(StackPanel::new().max_width(760.0).margin(16.0).spacing(12.0).children((
            TextBlock::new().text("Review suggested command").font_size(22.0),
            TextBlock::new().text(&self.destination).font_weight(FontWeight::SEMI_BOLD).text_wrapping(TextWrapping::Wrap),
            TextBlock::new().text("Check the entire line, including pipes and chained commands. Insert sends it to this SSH prompt without Enter. You decide whether to run it there.").text_wrapping(TextWrapping::Wrap),
            TextBox::new().automation_name("Suggested SSH command").text(self.text.as_ref())
                .text_wrapping(TextWrapping::Wrap)
                .on_text_changed(ctx.callback(move |s|event(id,Action::Edit(edit.clone(),s)))),
            TextBlock::new().text(issue.unwrap_or("No output will be shared unless you attach it and review a follow-up.")).text_wrapping(TextWrapping::Wrap),
            StackPanel::new().orientation(Orientation::Horizontal).spacing(8.0).children((
                Button::new().is_enabled(issue.is_none())
                    .on_click(ctx.callback(move |_|event(id,Action::Insert(insert.clone(),text.clone()))))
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
    fn review_is_limited_to_single_line_shell_fences() {
        for language in [None, Some("text"), Some("console"), Some("json")] {
            assert!(!eligible(language, "uptime"));
        }
        assert!(eligible(Some("Bash"), "uptime"));
        assert!(!eligible(Some("sh"), "one\ntwo"));
        assert!(!eligible(Some("sh"), "a\u{200e}b"));
    }
}
