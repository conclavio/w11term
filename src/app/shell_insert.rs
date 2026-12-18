//! A single reviewed line sent without Enter to the original SSH prompt.
//! Callers bind the displayed text to their review and own the UI response.
use super::*;
use w11term::{
    diagnostic_text::{approval_multiline_text, ssh_endpoint},
    events::{PromptToken, ShellPrompt},
    session::ClipboardPaste,
};

pub(super) type Delivery =
    tokio::sync::oneshot::Receiver<Result<Option<w11term::session::PendingPaste>, String>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub(super) tab: TabId,
    pub(super) group: TabId,
    pub(super) pane: u64,
    pub(super) generation: u64,
    pub(super) prompt: PromptToken,
}

impl Target {
    pub(super) fn check_destination(
        self,
        app: &TerminalApp,
        expected: &str,
    ) -> Result<(), &'static str> {
        let (target, destination) = app.shell_insert_target(self.pane, self.generation)?;
        if target != self || destination != expected {
            return Err(CHANGED);
        }
        Ok(())
    }
}

const CHANGED: &str =
    "The original SSH pane or prompt changed. Cancel and review again at a fresh shell prompt.";
pub(super) const NEEDS_PROMPT: &str =
    "Return to a fresh SSH prompt with shell integration before reviewing a command.";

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

    pub(super) fn shell_insert_target(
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
            return Err(NEEDS_PROMPT);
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

    pub(super) fn insert_shell_line(
        &self,
        target: Target,
        destination: &str,
        text: &str,
    ) -> Result<Delivery, &'static str> {
        target.check_destination(self, destination)?;
        if !ClipboardPaste::reviewable_line(text) {
            return Err(INVALID_LINE);
        }
        if !self.paste_window_is_foreground() {
            return Err(CHANGED);
        }
        let Page::Terminal(live) = &self.tabs.get(target.tab).ok_or(CHANGED)?.page else {
            return Err(CHANGED);
        };
        let (reply, ack) = tokio::sync::oneshot::channel();
        let request = ClipboardPaste::InsertReviewed {
            text: text.to_owned(),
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

pub(super) const INVALID_LINE: &str =
    "Use one line of up to 4096 bytes without hidden formatting or control characters.";

/// Wait off the UI thread for the terminal worker to confirm delivery.
pub(super) fn delivered(ack: Delivery) -> anyhow::Result<()> {
    let delivered = ack
        .blocking_recv()
        .map_err(|_| {
            anyhow::anyhow!(
                "SSH input was not acknowledged. Check the original pane before trying again."
            )
        })?
        .map_err(anyhow::Error::msg)?;
    anyhow::ensure!(delivered.is_none(), "SSH insertion was not confirmed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    #[test]
    fn insertion_requires_an_explicit_success_from_the_pane() {
        let (reply, ack) = oneshot::channel();
        assert!(reply.send(Ok(None)).is_ok());
        delivered(ack).unwrap();

        let (reply, ack) = oneshot::channel();
        assert!(reply.send(Err("Prompt changed".into())).is_ok());
        assert_eq!(delivered(ack).unwrap_err().to_string(), "Prompt changed");

        let (reply, ack) = oneshot::channel();
        drop(reply);
        let error = delivered(ack).unwrap_err().to_string();
        assert!(error.contains("Check the original pane"));
    }
}
