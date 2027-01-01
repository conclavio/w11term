//! An explicit follow-up destination for a detached conversation. Never
//! infer an SSH account from old evidence, a chat title or a saved profile.
use super::*;
use w11term::diagnostic_text::{approval_multiline_text, ssh_endpoint};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Destination {
    Ssh((u64, u64)),
    Local((u64, u64)),
}

impl Destination {
    fn identity(self) -> (u64, u64) {
        match self {
            Self::Ssh(target) | Self::Local(target) => target,
        }
    }

    fn local(self) -> bool {
        matches!(self, Self::Local(_))
    }

    fn kind(self) -> &'static str {
        if self.local() { "local" } else { "SSH" }
    }
}

#[derive(PartialEq, Eq)]
pub struct Choice {
    tab: TabId,
    destination: Destination,
    profile: String,
    endpoint: String,
    read_only: bool,
}

// Limit the picker to a recognizable name. Arguments and working directories
// may contain sensitive text and should never be used as filter fields.
fn local_endpoint(shell: &LocalOptions) -> String {
    if let Some(distro) = shell.wsl_distribution() {
        return format!("Local · WSL · {distro}");
    }
    let name = shell.executable.file_name().unwrap_or_default();
    format!("Local · {}", name.to_string_lossy())
}

impl Choice {
    fn from_tab(tab: TabId, item: &AppTab) -> Option<Self> {
        let Page::Terminal(live) = &item.page else {
            return None;
        };
        let frame = live.session.frames.load();
        if frame.prompt.is_some()
            || live.session.prompts.current().is_some()
            || live.device_busy
            || live.browsing_sessions()
        {
            return None;
        }
        let identity = (live.session.pane_id, frame.connection_generation);
        let (destination, endpoint) = match &live.source {
            Source::Ssh(ssh)
                if live.session.is_direct_ssh_shell()
                    && live.session.ssh_connection_generation() == Some(identity.1) =>
            {
                (
                    Destination::Ssh(identity),
                    ssh_endpoint(&ssh.user, &ssh.host, ssh.port),
                )
            }
            Source::Local(shell) if live.session.events.shell_generation() == Some(identity.1) => {
                (Destination::Local(identity), local_endpoint(shell))
            }
            _ => return None,
        };
        Some(Self {
            tab,
            destination,
            profile: item.profile_name().unwrap_or(&item.label).to_owned(),
            endpoint,
            read_only: live.read_only.get(),
        })
    }

    fn current(&self, app: &TerminalApp) -> bool {
        app.tabs
            .get(self.tab)
            .and_then(|tab| Self::from_tab(self.tab, tab))
            .as_ref()
            == Some(self)
    }

    fn label(&self) -> String {
        pane_text::pane_label(self.destination.identity().0, &self.profile)
    }

    fn can_insert(&self) -> bool {
        !self.destination.local() && !self.read_only
    }
}

#[derive(Default)]
pub(super) struct Picker {
    ticket: Arc<()>,
    local: bool,
    query: String,
    choice: Option<Arc<Choice>>,
    allow_commands: bool,
}

pub enum Action {
    Open(u64, usize),
    Local(Arc<()>, bool),
    Query(Arc<()>, String),
    Choose(Arc<()>, Arc<Choice>),
    AllowCommands(Arc<()>, bool),
    Back(Arc<()>),
    Cancel(Arc<()>),
    Confirm(Arc<()>),
    Unlink(u64, usize),
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Link(id, action))
}

impl PageState {
    pub(super) fn terminal(&self) -> Option<(u64, u64)> {
        self.pane.or(self.linked.map(Destination::identity))
    }

    pub(super) fn suggestion_pane(&self) -> Option<(u64, u64)> {
        self.pane.or(match self.linked {
            Some(Destination::Ssh(identity)) if self.link_commands => Some(identity),
            _ => None,
        })
    }

    fn linkable(&self) -> bool {
        self.loaded
            && !self.turns.is_empty()
            && self.conversation_visible()
            && self.pane.is_none()
            && self.source_tab.is_none()
            && self.log_source.is_none()
            && self.comparison.is_none()
            // An expired report still owns the source label. Only a detached
            // transcript has an empty Weak with no original allocation.
            && self.report.ptr_eq(&std::sync::Weak::new())
    }

    fn change_link(&mut self, next: Option<Destination>, allow_commands: bool) {
        self.sequence += 1;
        self.review = None;
        self.link_picker = None;
        self.tracked = None;
        self.reviewed_prompt = None;
        self.prepare_result = false;
        self.output_focus = None;
        for turn in &mut self.turns {
            // A command ID is only unique within its original terminal.
            if matches!(turn.output, Some(CapturedOutput::Command(_))) {
                turn.output = None;
            }
            turn.formatted.take();
        }
        self.linked = next;
        self.link_commands = matches!(next, Some(Destination::Ssh(_))) && allow_commands;
        self.status = Some(if let Some((pane, _)) = next.map(Destination::identity) {
            format!("Linked pane {pane}. Choose output to attach and review before sending.")
        } else {
            "Pane unlinked. Earlier messages remain in the conversation.".into()
        });
    }

    fn link_edit(&mut self, change: &Action, valid: bool) {
        let current = |sequence: u64, turns: usize| {
            self.sequence == sequence
                && self.turns.len() == turns
                && self.linkable()
                && self.attachment.is_none()
        };
        match change {
            Action::Open(sequence, turns)
                if self.linked.is_none() && current(*sequence, *turns) =>
            {
                self.review = None;
                self.status = None;
                self.link_picker = Some(Picker::default());
                return;
            }
            Action::Unlink(sequence, turns)
                if self.linked.is_some() && current(*sequence, *turns) =>
            {
                self.change_link(None, false);
                return;
            }
            _ => (),
        }
        let Some(picker) = &mut self.link_picker else {
            return;
        };
        match change {
            Action::Cancel(ticket) if Arc::ptr_eq(ticket, &picker.ticket) => {
                self.link_picker = None
            }
            Action::Local(ticket, local)
                if picker.choice.is_none()
                    && Arc::ptr_eq(ticket, &picker.ticket)
                    && picker.local != *local =>
            {
                picker.local = *local;
                picker.query.clear();
                picker.allow_commands = false;
                picker.ticket = Arc::new(());
            }
            Action::Query(ticket, query)
                if picker.choice.is_none() && Arc::ptr_eq(ticket, &picker.ticket) =>
            {
                picker.query.clone_from(query);
            }
            Action::Choose(ticket, choice)
                if picker.choice.is_none()
                    && Arc::ptr_eq(ticket, &picker.ticket)
                    && choice.destination.local() == picker.local =>
            {
                picker.choice = Some(choice.clone());
                picker.ticket = Arc::new(());
            }
            Action::AllowCommands(ticket, enabled)
                if Arc::ptr_eq(ticket, &picker.ticket)
                    && picker
                        .choice
                        .as_ref()
                        .is_some_and(|choice| choice.can_insert())
                    && picker.allow_commands != *enabled =>
            {
                picker.allow_commands = *enabled;
                // Confirmation must come from the view showing this permission.
                picker.ticket = Arc::new(());
            }
            Action::Back(ticket) if Arc::ptr_eq(ticket, &picker.ticket) => {
                picker.choice = None;
                picker.allow_commands = false;
                picker.ticket = Arc::new(());
            }
            Action::Confirm(ticket) if valid && Arc::ptr_eq(ticket, &picker.ticket) => {
                if let Some(choice) = &picker.choice {
                    let destination = choice.destination;
                    let commands = picker.allow_commands && choice.can_insert();
                    self.change_link(Some(destination), commands);
                }
            }
            _ => (),
        }
    }

    pub(super) fn link_heading(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if !self.linkable() {
            return None;
        }
        let sequence = self.sequence;
        let turns = self.turns.len();
        let button = Button::new()
            .grid_column(1)
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Right);
        let Some(link) = self.linked else {
            return self.can_attach().then(|| {
                button
                    .automation_name("Link terminal pane")
                    .on_click(ctx.callback(move |_| event(id, Action::Open(sequence, turns))))
                    .content("Link terminal pane…")
            });
        };
        let (pane, generation) = link.identity();
        let kind = link.kind();
        let destination = app
            .analysis_source(pane, generation)
            .and_then(|(origin, _)| self.source_target(id, origin))
            .and_then(|target| {
                let tab = app.tabs.get(app.tab_for_pane(pane)?)?;
                let Page::Terminal(live) = &tab.page else {
                    return None;
                };
                // A stopped local shell retains its final screen and history.
                let ended =
                    link.local() && live.session.events.shell_generation() != Some(generation);
                Some((
                    target,
                    pane_text::pane_label(pane, tab.profile_name().unwrap_or(&tab.label)),
                    ended,
                ))
            });
        let label: View = if let Some((target, label, ended)) = destination {
            let mode = if ended {
                "Shell ended · Final output"
            } else if self.link_commands {
                "Command review"
            } else {
                "Output only"
            };
            button
                .grid_column(0)
                .automation_name(format!("Go to linked {kind} pane {pane}"))
                .on_click(ctx.callback(move |_| message(super::Action::GoToPane(target))))
                .content(
                    TextBlock::new()
                        .text(format!("{mode} · {label}"))
                        .text_trimming(TextTrimming::CharacterEllipsis)
                        .tooltip_with(title_tools::below(format!("Go to {label}"))),
                )
        } else {
            TextBlock::new()
                .text(format!("Pane {pane} · Link unavailable"))
                .vertical_alignment(VerticalAlignment::Center)
                .text_trimming(TextTrimming::CharacterEllipsis)
                .into()
        };
        let unlink = if link.local() {
            "Unlink local pane"
        } else {
            "Unlink SSH pane"
        };
        let note = if self.can_attach() {
            unlink
        } else {
            "Finish or remove the attachment before unlinking"
        };
        Some(
            Grid::new()
                .grid_column(1)
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    label,
                    title_tools::button(unlink)
                        .grid_column(1)
                        .is_enabled(self.can_attach())
                        .on_click(ctx.callback(move |_| event(id, Action::Unlink(sequence, turns))))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e8bb}")
                                .tooltip_with(title_tools::below(note)),
                        ),
                )),
        )
    }
}

impl TerminalApp {
    pub(super) fn link_action(&mut self, id: TabId, change: &Action) {
        if self.tabs.active_id() != Some(id)
            || !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
        {
            return;
        }
        let valid = matches!(change, Action::Confirm(_))
            && self.tabs.get(id).is_some_and(|tab| {
                let Page::OpenRouter(page) = &tab.page else {
                    return false;
                };
                page.link_picker
                    .as_ref()
                    .and_then(|p| p.choice.as_ref())
                    .is_some_and(|c| c.current(self))
            });
        if let Some(page) = self.openrouter_page(id) {
            page.link_edit(change, valid);
        }
    }
}

impl Picker {
    pub(super) fn view(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let action = |label: &'static str, enabled, edit: fn(Arc<()>) -> Action| {
            let ticket = self.ticket.clone();
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| event(id, edit(ticket.clone()))))
                .content(label)
        };
        let mut fields = vec![KeyedView::new(
            "title",
            TextBlock::new().text("Link terminal pane").font_size(22.0),
        )];
        if let Some(choice) = &self.choice {
            let valid = choice.current(app);
            fields.push(line("pane", choice.label()));
            fields.push(line("endpoint", approval_multiline_text(&choice.endpoint)));
            fields.push(line("note", if !valid {
                "The shell changed or is unavailable. Choose a live pane again."
            } else if choice.destination.local() {
                "Output only. Choose what to attach and review it before sending. Linking runs no commands and sends nothing to the model."
            } else {
                "Use this connection for follow-ups in this conversation. Choose and review each capture separately. Linking sends nothing to the host or model."
            }));
            if valid && choice.can_insert() {
                let ticket = self.ticket.clone();
                fields.push(KeyedView::new(
                    "commands",
                    CheckBox::new()
                        .is_checked(self.allow_commands)
                        .on_is_checked_changed(ctx.callback(move |enabled| {
                            event(id, Action::AllowCommands(ticket.clone(), enabled))
                        }))
                        .content("Allow reviewed command insertion"),
                ));
                if self.allow_commands {
                    fields.push(line("commands-note", "Review a shell line from an earlier or new reply, then insert it at a fresh prompt. You press Enter to run it. Switching analyses turns this permission off."));
                }
            }
            fields.push(KeyedView::new(
                "confirm",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        action("Link for follow-ups", valid, Action::Confirm),
                        action("Choose another pane", true, Action::Back),
                        action("Cancel", true, Action::Cancel),
                    )),
            ));
        } else {
            let ticket = self.ticket.clone();
            fields.push(line("note", "Choose a live terminal in this window. You decide which output to attach and review before sending."));
            let toggle = ticket.clone();
            fields.push(KeyedView::new(
                "local",
                CheckBox::new()
                    .automation_name("Local shells")
                    .is_checked(self.local)
                    .on_is_checked_changed(
                        ctx.callback(move |enabled| {
                            event(id, Action::Local(toggle.clone(), enabled))
                        }),
                    )
                    .content("Local shells"),
            ));
            let (filter, placeholder, empty) = if self.local {
                (
                    "Find local pane",
                    "Filter by profile, shell, WSL distribution or pane number",
                    "No matching local shells in this window.",
                )
            } else {
                (
                    "Find SSH pane",
                    "Filter by profile, user@host or pane number",
                    "No matching connected SSH shells in this window.",
                )
            };
            fields.push(KeyedView::new(
                filter,
                TextBox::new()
                    .automation_name(filter)
                    .placeholder_text(placeholder)
                    .text(&self.query)
                    .on_text_changed(
                        ctx.callback(move |text| event(id, Action::Query(ticket.clone(), text))),
                    ),
            ));
            fields.push(KeyedView::new(
                "cancel",
                action("Back to analysis", true, Action::Cancel),
            ));
            let query = Query::names_and_details(&self.query);
            let mut rows: Vec<_> = app
                .tabs
                .entries()
                .iter()
                .filter_map(|tab| {
                    let choice = Choice::from_tab(tab.id, &tab.value)?;
                    if choice.destination.local() != self.local {
                        return None;
                    }
                    let rank = query.rank_text_fields(
                        [
                            (choice.profile.as_str(), true),
                            (choice.endpoint.as_str(), true),
                            (&choice.destination.identity().0.to_string(), false),
                        ]
                        .into_iter(),
                    )?;
                    Some((rank, choice))
                })
                .collect();
            rows.sort_by_key(|(rank, _)| *rank);
            if rows.is_empty() {
                fields.push(line("empty", empty));
            }
            for (_, choice) in rows {
                let choice = Arc::new(choice);
                let target = choice.clone();
                let pane = choice.destination.identity().0;
                let kind = choice.destination.kind();
                let ticket = self.ticket.clone();
                fields.push(KeyedView::new(
                    format!("pane-{pane}"),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("Choose {kind} pane {pane}"))
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .horizontal_content_alignment(HorizontalAlignment::Left)
                        .on_click(ctx.callback(move |_| {
                            event(id, Action::Choose(ticket.clone(), target.clone()))
                        }))
                        .content(
                            StackPanel::new().spacing(2.0).children((
                                TextBlock::new()
                                    .text(choice.label())
                                    .font_weight(FontWeight::SEMI_BOLD)
                                    .text_wrapping(TextWrapping::Wrap),
                                TextBlock::new()
                                    .text(approval_multiline_text(&choice.endpoint))
                                    .text_wrapping(TextWrapping::Wrap),
                            )),
                        ),
                ));
            }
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(16.0)
                .max_width(840.0)
                .spacing(12.0)
                .keyed_children(fields),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> PageState {
        let mut page = PageState::default();
        page.loaded = true;
        page.task = Some(Task::CommandOutput);
        page.evidence = "original output".into();
        page.question = "Is this the same failure?".into();
        page.turns.push(Turn {
            output: None, attachment: Some(Attachment::Command(
                "Command line (quoted)\ncheck\nResult 1 · exit 1\nCaptured output\n1: original output".into())),
            question: "prior".into(),
            reply: Reply {
                text: "earlier [result:2:1] [result:4294967295:1]".into(),
                model: None, usage: None, truncated: false,
            },
            formatted: Default::default(),
        });
        page
    }

    #[test]
    fn an_expired_report_does_not_become_a_detached_transcript() {
        let mut page = saved();
        page.task = Some(Task::Triage);
        assert!(page.linkable());
        let original = performance::tests::report();
        page.report = Arc::downgrade(&original);
        assert!(!page.linkable());
        drop(original);
        assert!(!page.linkable());
        page.link_edit(&Action::Open(0, 1), false);
        assert!(page.link_picker.is_none());
    }

    fn choose(page: &mut PageState) -> (Arc<()>, Arc<()>) {
        page.link_edit(&Action::Open(page.sequence, page.turns.len()), false);
        let first = page.link_picker.as_ref().unwrap().ticket.clone();
        let choice = Arc::new(Choice {
            tab: 37,
            destination: Destination::Ssh((5, 27)),
            profile: "Test profile".into(),
            endpoint: "me@server:22".into(),
            read_only: false,
        });
        page.link_edit(&Action::Choose(first.clone(), choice), false);
        (first, page.link_picker.as_ref().unwrap().ticket.clone())
    }

    #[test]
    fn local_picker_names_omit_directories_and_private_arguments() {
        let mut shell: LocalOptions = serde_json::from_value(serde_json::json!({
            "executable": r"C:\private\pwsh.exe",
            "cwd": r"C:\work\project",
            "args": ["-Command", "sensitive"]
        }))
        .unwrap();
        assert_eq!(local_endpoint(&shell), "Local · pwsh.exe");
        shell.executable = r"C:\Windows\System32\wsl.exe".into();
        shell.args = ["-d", "Ubuntu", "--cd", "/work", "-u", "private"]
            .map(String::from)
            .into();
        assert_eq!(local_endpoint(&shell), "Local · WSL · Ubuntu");
    }

    #[test]
    fn local_switch_retires_ssh_controls_and_local_links_are_always_output_only() {
        let mut page = saved();
        let (_, review) = choose(&mut page);
        let ssh = page.link_picker.as_ref().unwrap().choice.clone().unwrap();
        page.link_edit(&Action::Back(review), false);
        let old = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::Query(old.clone(), "host".into()), false);
        page.link_edit(&Action::Local(old.clone(), true), false);
        page.link_edit(&Action::Query(old.clone(), "stale".into()), false);
        page.link_edit(&Action::Choose(old, ssh.clone()), false);
        let list = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::Choose(list.clone(), ssh), false);
        let picker = page.link_picker.as_ref().unwrap();
        assert!(picker.local && picker.query.is_empty() && picker.choice.is_none());
        let local = Arc::new(Choice {
            tab: 14,
            destination: Destination::Local((7, 11)),
            profile: "Ubuntu".into(),
            endpoint: "Local · WSL · Ubuntu".into(),
            read_only: false,
        });
        page.link_edit(&Action::Choose(list, local), false);
        let ticket = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::AllowCommands(ticket.clone(), true), false);
        assert!(!page.link_picker.as_ref().unwrap().allow_commands);
        page.link_edit(&Action::Confirm(ticket.clone()), false);
        assert!(page.terminal().is_none());
        // Even a stale permission cannot authorize a local suggestion.
        page.link_picker.as_mut().unwrap().allow_commands = true;
        page.link_edit(&Action::Confirm(ticket), true);
        assert!(page.bound_to(7, 11) && !page.bound_to(7, 12));
        assert!(!page.link_commands && page.suggestion_pane().is_none());
        page.switch_away();
        page.resume(page.sequence);
        assert!(page.bound_to(7, 11) && page.suggestion_pane().is_none());
        assert!(page.linked.unwrap().local());
    }

    #[test]
    fn linking_requires_the_reviewed_connection_and_never_replaces_a_source_or_attachment() {
        let mut page = saved();
        page.pane = Some((1, 2));
        assert_eq!(page.suggestion_pane(), page.pane);
        page.link_edit(&Action::Open(0, 1), false);
        assert!(page.link_picker.is_none());
        page.pane = None;
        page.attachment = Some(Attachment::Command("other".into()));
        page.link_edit(&Action::Open(0, 1), false);
        assert!(page.link_picker.is_none());
        page.detach();
        let (list, review) = choose(&mut page);
        page.link_edit(&Action::Confirm(list), true);
        page.link_edit(&Action::Confirm(review.clone()), false);
        assert!(page.terminal().is_none());
        page.link_edit(&Action::Cancel(review.clone()), false);
        let (_, next) = choose(&mut page);
        page.link_edit(&Action::Confirm(review), true);
        assert!(page.terminal().is_none());
        page.link_edit(&Action::Confirm(next), true);
        assert!(page.bound_to(5, 27) && !page.bound_to(5, 28) && page.pane.is_none());
        assert!(page.suggestion_pane().is_none());
        assert!(page.attachment.is_none() && page.review.is_none());
        assert_eq!(page.question, "Is this the same failure?");
        assert_eq!(page.next_result(), Some(3));
    }

    #[test]
    fn command_permission_requires_a_fresh_confirmation_and_expires_with_the_conversation() {
        let mut page = saved();
        let (list, review) = choose(&mut page);
        page.link_edit(&Action::AllowCommands(list, true), false);
        assert!(!page.link_picker.as_ref().unwrap().allow_commands);
        page.link_edit(&Action::AllowCommands(review.clone(), true), false);
        let allowed = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::Confirm(review), true);
        page.link_edit(&Action::Confirm(allowed.clone()), false);
        assert!(page.terminal().is_none());
        page.link_edit(&Action::Confirm(allowed), true);
        assert_eq!(page.suggestion_pane(), Some((5, 27)));
        page.keep_turns(|_| true);
        assert!(page.bound_to(5, 27) && page.suggestion_pane().is_none());
        page.resume(page.sequence);
        assert!(page.bound_to(5, 27) && page.suggestion_pane().is_none());
        page.link_edit(&Action::Unlink(page.sequence, 1), false);
        let (_, review) = choose(&mut page);
        page.link_edit(&Action::AllowCommands(review, true), false);
        let allowed = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::Confirm(allowed), true);
        assert!(page.link_commands);
        page.link_edit(&Action::Unlink(page.sequence, 1), false);
        assert!(!page.link_commands && page.suggestion_pane().is_none());
    }

    #[test]
    fn read_only_link_ignores_command_requests_and_back_discards_permission() {
        let mut page = saved();
        let (_, ticket) = choose(&mut page);
        let picker = page.link_picker.as_mut().unwrap();
        Arc::get_mut(picker.choice.as_mut().unwrap())
            .unwrap()
            .read_only = true;
        page.link_edit(&Action::AllowCommands(ticket.clone(), true), false);
        page.link_edit(&Action::Confirm(ticket), true);
        assert!(page.bound_to(5, 27) && page.suggestion_pane().is_none());
        page.link_edit(&Action::Unlink(page.sequence, 1), false);
        let (_, ticket) = choose(&mut page);
        page.link_edit(&Action::AllowCommands(ticket, true), false);
        let ticket = page.link_picker.as_ref().unwrap().ticket.clone();
        page.link_edit(&Action::Back(ticket.clone()), false);
        page.link_edit(&Action::Confirm(ticket), true);
        assert!(page.terminal().is_none());
        assert!(!page.link_picker.as_ref().unwrap().allow_commands);
    }

    #[test]
    fn explicit_link_survives_recent_but_unlink_and_restart_release_the_destination() {
        let mut page = saved();
        let (_, review) = choose(&mut page);
        page.link_edit(&Action::Confirm(review), true);
        page.switch_away();
        assert!(page.terminal().is_none());
        page.resume(page.sequence);
        assert!(page.bound_to(5, 27));
        let unlink = Action::Unlink(page.sequence, 1);
        page.attachment = Some(Attachment::Command("staged".into()));
        page.link_edit(&unlink, false);
        assert!(page.bound_to(5, 27));
        page.detach();
        page.turns[0].output = Some(CapturedOutput::Command(output::Source::new(
            33,
            Default::default(),
            None,
        )));
        page.link_edit(&unlink, false);
        assert!(page.terminal().is_none() && page.turns[0].output.is_none());
        assert_eq!(page.evidence, "original output");
        let (_, review) = choose(&mut page);
        page.link_edit(&Action::Confirm(review), true);
        page.link_edit(&unlink, false);
        assert!(page.bound_to(5, 27));
        page.restart_evidence();
        assert!(page.terminal().is_none());
    }
}
