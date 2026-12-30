//! Summarize retained login reports alongside live shell evidence.
//! Nothing on this page probes the account until a user chooses an action.
use super::*;
use crate::app::{command_history::SetupAccount, profile_dotfiles::account::Section};
use w11term::{
    diagnostic_text::approval_text,
    events::{DotfileSyncStatus, ShellMarkerStatus},
};

pub(in crate::app) const LABEL: &str = "SSH setup status";

#[derive(Clone)]
pub enum Request {
    Configure(SetupAccount, Section),
    History,
    Installed,
    RepairPath,
}

pub(super) fn path_label(path: ToolPathSyncStatus) -> &'static str {
    match path {
        ToolPathSyncStatus::Updated => "Managed PATH updated",
        ToolPathSyncStatus::Current => "Managed PATH already current",
        ToolPathSyncStatus::Skipped => "Managed PATH skipped",
    }
}

fn markers(status: Option<ShellMarkerStatus>, recorded: bool) -> (&'static str, &'static str) {
    use ShellMarkerStatus::*;
    match status {
        None => (
            "Waiting for shell evidence",
            "This login has no shell marker data yet.",
        ),
        Some(Reset) => (
            "Command history reset",
            "Run echo marker-test at the next prompt.",
        ),
        Some(RegexOnly) => (
            "Prompt matched by pattern",
            "A prompt pattern does not record command output. Enable shell integration to capture commands.",
        ),
        Some(Partial) => (
            "Incomplete command markers",
            "Check that shell integration loads after your prompt theme.",
        ),
        Some(Absent) => (
            "No command markers yet",
            "Run echo marker-test at the prompt. If history stays empty, check your login shell and startup files.",
        ),
        Some(Prompt) => (
            "Prompt markers received",
            "Run echo marker-test to check command recording.",
        ),
        Some(Command) if recorded => (
            "Command history is working",
            "A completed command with readable command text was recorded.",
        ),
        Some(Command) => (
            "Command start received",
            "Waiting for a completed command with readable command text.",
        ),
    }
}

fn paragraph(text: impl AsRef<str>) -> View {
    TextBlock::new()
        .text(text.as_ref())
        .text_wrapping(TextWrapping::Wrap)
        .is_text_selection_enabled(true)
        .into()
}

fn note(detail: Option<&str>) -> View {
    detail.map_or_else(View::empty, |s| paragraph(approval_text(s)))
}

fn card(title: &str, contents: View) -> View {
    Border::new()
        .background(Color::rgb(46, 46, 46))
        .corner_radius(6.0)
        .padding(12.0)
        .content(
            StackPanel::new().spacing(6.0).children((
                TextBlock::new()
                    .font_weight(FontWeight::SEMI_BOLD)
                    .text(title)
                    .text_wrapping(TextWrapping::Wrap),
                contents,
            )),
        )
}

fn account_label(user: &str, host: &str, port: u16) -> String {
    let user = if user.contains(':') { "SSH user" } else { user };
    approval_text(&host_groups::ssh_address(user, host, port))
}

impl TerminalApp {
    pub(in crate::app) fn ssh_setup_target(&self) -> Option<ToolPane> {
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        let frame = live.session.frames.load();
        let generation = frame.connection_generation;
        if frame.prompt.is_some()
            || live.session.prompts.current().is_some()
            || live.prompt_id.is_some()
        {
            return None;
        }
        live.session.ssh_connection_at(generation)?;
        Some(ToolPane {
            pane: live.session.pane_id,
            generation,
        })
    }

    pub(super) fn ssh_setup_view(&self, ctx: &ViewContext<Self>) -> View {
        let header = diagnostics::header_with_action(
            LABEL,
            "Close SSH setup status",
            ctx.callback(|_| Message::CommandReference(Action::Close)),
            None,
            Some((
                "Back to command reference",
                ctx.callback(|_| Message::CommandReference(Action::Open)),
            )),
            ctx,
        );
        let body = self
            .ssh_setup_body(ctx)
            .unwrap_or_else(|| paragraph("Select a connected SSH pane to see its setup status."));
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new().grid_row(0).padding(12.0).content(header),
                ScrollViewer::new().grid_row(1).content(
                    Border::new()
                        .padding(Thickness::new(12.0, 0.0, 12.0, 12.0))
                        .content(body),
                ),
            ))
    }

    fn ssh_setup_body(&self, ctx: &ViewContext<Self>) -> Option<View> {
        let target = self.ssh_setup_target()?;
        let Page::Terminal(live) = &self.tabs.active()?.page else {
            return None;
        };
        let frame = live.session.frames.load();
        if frame.connection_generation != target.generation {
            return None;
        }
        let login = live.session.ssh_connection_at(target.generation)?;
        let route = login.forwarding_identity().0;
        let peer = &route.destination;
        let label = account_label(&peer.user, &peer.host, peer.port);
        let account = self.setup_account(target);
        let link = |name: &'static str, request: Request| -> View {
            HyperlinkButton::new()
                .on_click(ctx.callback(move |_| {
                    Message::CommandReference(Action::SetupRequest(target, request.clone()))
                }))
                .content(name)
        };
        let configure = |name, section| {
            account.as_ref().map_or_else(View::empty, |a| {
                link(name, Request::Configure(a.clone(), section))
            })
        };
        let events = &live.session.events;
        let dots = events.dotfile_sync(target.generation);
        let tools = events.tool_bundle_sync(target.generation);
        let marker = events.shell_marker_status(target.generation);
        let (progress, hint) = markers(
            marker,
            frame
                .command_history
                .iter()
                .rev()
                .any(|command| shell_check::recorded(command)),
        );
        let path = tools.as_ref().and_then(|r| r.path);
        let dot_status = dots
            .as_deref()
            .map(dotfiles::login_summary)
            .unwrap_or_else(|| "No dotfile sync recorded for this login".into());
        let tool_status = tools
            .as_deref()
            .map(tool_sync_summary)
            .unwrap_or_else(|| "No tool sync recorded for this login".into());
        let paused_dotfiles = dots
            .as_ref()
            .is_some_and(|r| r.status == DotfileSyncStatus::Held);
        let paused_tools = tools
            .as_ref()
            .is_some_and(|r| r.status == ToolBundleSyncStatus::Held);
        let can_repair = path == Some(ToolPathSyncStatus::Skipped) && account.is_some();

        let history = StackPanel::new().spacing(4.0).children((
            paragraph(progress),
            paragraph(hint),
            link("View command history", Request::History),
        ));
        let shell = StackPanel::new().spacing(4.0).children((
            paragraph(dot_status),
            note(dots.as_ref().and_then(|r| r.detail.as_deref())),
            if paused_dotfiles {
                paragraph(
                    "A manual selection is active. Review the bundle before resuming login sync.",
                )
            } else {
                View::empty()
            },
            configure("Set up SSH dotfiles…", Section::Dotfiles),
        ));
        let utilities = StackPanel::new().spacing(4.0).children((
            paragraph(approval_text(&tool_status)),
            paragraph(
                path.map(path_label)
                    .unwrap_or("No managed PATH result for this login"),
            ),
            note(tools.as_ref().and_then(|r| r.detail.as_deref())),
            if paused_tools {
                paragraph(
                    "A manual release is active. Review the bundle before resuming login sync.",
                )
            } else {
                View::empty()
            },
            if can_repair {
                link("Review PATH repair", Request::RepairPath)
            } else {
                View::empty()
            },
            link("Check installed SSH tools", Request::Installed),
            configure("Set up SSH tools…", Section::Tools),
        ));
        Some(StackPanel::new().spacing(10.0).children((
            paragraph(label),
            paragraph(format!(
                "Pane {} · Login {}",
                target.pane, target.generation
            )),
            card("Command history", history),
            paragraph("Sync results describe this login. Later changes on the server may differ."),
            card("Shell startup", shell),
            card("Tools and PATH", utilities),
        )))
    }

    pub(super) fn ssh_setup_request(
        &mut self,
        target: ToolPane,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.command_reference.open
            || !self.command_reference.setup_status
            || self.ssh_setup_target() != Some(target)
        {
            return;
        }
        match request {
            Request::Configure(account, section) => {
                if self.setup_account(target).as_ref() != Some(&account) {
                    return;
                }
                self.command_reference.close();
                if let Err(reason) = self.open_live_profile_setup(&account, target, section, ctx) {
                    self.window_error = Some(reason.into());
                }
            }
            Request::History => {
                self.command_reference.close();
                self.choose_history_output(target.pane, ctx);
            }
            Request::Installed => {
                self.command_reference_action(Action::Open, ctx);
                self.start_tool_lookup(target, ctx);
            }
            Request::RepairPath => {
                if self.setup_account(target).is_none()
                    || !self
                        .reference_tool_target()
                        .is_some_and(|(current, session)| {
                            current == target
                                && session
                                    .events
                                    .tool_bundle_sync(target.generation)
                                    .is_some_and(|r| r.path == Some(ToolPathSyncStatus::Skipped))
                        })
                {
                    return;
                }
                self.command_reference_action(Action::Open, ctx);
                self.tool_install_action(tool_install::Action::Open(target, None), ctx);
                self.tool_install_action(
                    tool_install::Action::Path(tool_install::path_repair::Action::Preview),
                    ctx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_or_prompt_evidence_alone_never_confirms_command_history() {
        use ShellMarkerStatus::*;
        for state in [
            None,
            Some(Absent),
            Some(RegexOnly),
            Some(Reset),
            Some(Prompt),
            Some(Partial),
        ] {
            assert_ne!(markers(state, true).0, "Command history is working");
        }
        assert_eq!(markers(Some(Command), false).0, "Command start received");
        assert_eq!(markers(Some(Command), true).0, "Command history is working");
    }

    #[test]
    fn setup_names_hide_legacy_passwords_and_escape_display_controls() {
        assert_eq!(account_label("name:secret", "::1", 22), "SSH user@[::1]:22");
        assert!(!account_label("ops", "example\u{202e}.com", 2222).contains('\u{202e}'));
    }
}
