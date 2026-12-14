//! An explicit follow-up destination for a detached conversation. Never
//! infer an SSH account from old evidence, a chat title or a saved profile.
use super::*;
use w11term::diagnostic_text::{approval_multiline_text, ssh_endpoint};

#[derive(PartialEq, Eq)]
pub struct Choice {
    tab: TabId,
    pane: u64,
    generation: u64,
    profile: String,
    endpoint: String,
}

impl Choice {
    fn from_tab(tab: TabId, item: &AppTab) -> Option<Self> {
        let Page::Terminal(live) = &item.page else {
            return None;
        };
        let Source::Ssh(ssh) = &live.source else {
            return None;
        };
        let generation = live.session.ssh_connection_generation()?;
        let frame = live.session.frames.load();
        if !live.session.is_direct_ssh_shell()
            || frame.connection_generation != generation
            || frame.prompt.is_some()
            || live.session.prompts.current().is_some()
            || live.device_busy
            || live.browsing_sessions()
        {
            return None;
        }
        Some(Self {
            tab,
            pane: live.session.pane_id,
            generation,
            profile: item.profile_name().unwrap_or(&item.label).to_owned(),
            endpoint: ssh_endpoint(&ssh.user, &ssh.host, ssh.port),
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
        pane_text::pane_label(self.pane, &self.profile)
    }
}

#[derive(Default)]
pub(super) struct Picker {
    ticket: Arc<()>,
    query: String,
    choice: Option<Arc<Choice>>,
}

pub enum Action {
    Open(u64, usize),
    Query(Arc<()>, String),
    Choose(Arc<()>, Arc<Choice>),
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
        self.pane.or(self.linked)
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

    fn change_link(&mut self, next: Option<(u64, u64)>) {
        self.sequence += 1;
        self.review = None;
        self.link_picker = None;
        self.reviewed_prompt = None;
        self.output_focus = None;
        for turn in &mut self.turns {
            // A command ID is only unique within its original terminal.
            turn.output = None;
            turn.formatted.take();
        }
        self.linked = next;
        self.status = Some(if let Some((pane, _)) = next {
            format!("Linked pane {pane}. Choose output to attach and review before sending.")
        } else {
            "SSH pane unlinked. Earlier messages remain in the conversation.".into()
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
                self.change_link(None);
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
            Action::Query(ticket, query)
                if picker.choice.is_none() && Arc::ptr_eq(ticket, &picker.ticket) =>
            {
                picker.query.clone_from(query);
            }
            Action::Choose(ticket, choice)
                if picker.choice.is_none() && Arc::ptr_eq(ticket, &picker.ticket) =>
            {
                picker.choice = Some(choice.clone());
                picker.ticket = Arc::new(());
            }
            Action::Back(ticket) if Arc::ptr_eq(ticket, &picker.ticket) => {
                picker.choice = None;
                picker.ticket = Arc::new(());
            }
            Action::Confirm(ticket) if valid && Arc::ptr_eq(ticket, &picker.ticket) => {
                if let Some(choice) = &picker.choice {
                    let target = (choice.pane, choice.generation);
                    self.change_link(Some(target));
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
        let Some((pane, generation)) = self.linked else {
            return self.can_attach().then(|| {
                button
                    .automation_name("Link SSH pane")
                    .on_click(ctx.callback(move |_| event(id, Action::Open(sequence, turns))))
                    .content("Link SSH pane…")
            });
        };
        let destination = app
            .analysis_source(pane, generation)
            .and_then(|(origin, _)| self.source_target(id, origin))
            .and_then(|target| {
                let tab = app.tabs.get(app.tab_for_pane(pane)?)?;
                Some((
                    target,
                    pane_text::pane_label(pane, tab.profile_name().unwrap_or(&tab.label)),
                ))
            });
        let label: View = if let Some((target, label)) = destination {
            button
                .grid_column(0)
                .automation_name(format!("Go to linked SSH pane {pane}"))
                .on_click(ctx.callback(move |_| message(super::Action::GoToPane(target))))
                .content(
                    TextBlock::new()
                        .text(format!("Linked · {label}"))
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
        let note = if self.can_attach() {
            "Unlink SSH pane"
        } else {
            "Finish or remove the attachment before unlinking"
        };
        Some(
            Grid::new()
                .grid_column(1)
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    label,
                    title_tools::button("Unlink SSH pane")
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
            TextBlock::new().text("Link SSH pane").font_size(22.0),
        )];
        if let Some(choice) = &self.choice {
            let valid = choice.current(app);
            fields.push(line("pane", choice.label()));
            fields.push(line("endpoint", approval_multiline_text(&choice.endpoint)));
            fields.push(line("note", if valid {
                "Use this connection for follow-ups in this conversation. Choose and review each capture separately. Linking sends nothing to the host or model."
            } else {
                "The SSH connection changed or is unavailable. Choose a connected pane again."
            }));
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
            fields.push(line("note", "Choose a connected SSH shell in this window. The old conversation stays separate from the new pane until you attach output."));
            fields.push(KeyedView::new(
                "filter",
                TextBox::new()
                    .automation_name("Find SSH pane")
                    .placeholder_text("Filter by profile, user@host or pane number")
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
                    let rank = query.rank_text_fields(
                        [
                            (choice.profile.as_str(), true),
                            (choice.endpoint.as_str(), true),
                            (&choice.pane.to_string(), false),
                        ]
                        .into_iter(),
                    )?;
                    Some((rank, choice))
                })
                .collect();
            rows.sort_by_key(|(rank, _)| *rank);
            if rows.is_empty() {
                fields.push(line(
                    "empty",
                    "No matching connected SSH shells in this window.",
                ));
            }
            for (_, choice) in rows {
                let choice = Arc::new(choice);
                let target = choice.clone();
                let ticket = self.ticket.clone();
                fields.push(KeyedView::new(
                    format!("pane-{}", choice.pane),
                    Button::new()
                        .style(ButtonStyle::Subtle)
                        .automation_name(format!("Choose SSH pane {}", choice.pane))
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
            pane: 5,
            generation: 27,
            profile: "Test profile".into(),
            endpoint: "me@server:22".into(),
        });
        page.link_edit(&Action::Choose(first.clone(), choice), false);
        (first, page.link_picker.as_ref().unwrap().ticket.clone())
    }

    #[test]
    fn linking_requires_the_reviewed_connection_and_never_replaces_a_source_or_attachment() {
        let mut page = saved();
        page.pane = Some((1, 2));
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
        assert!(page.attachment.is_none() && page.review.is_none());
        assert_eq!(page.question, "Is this the same failure?");
        assert_eq!(page.next_result(), Some(3));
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
        page.turns[0].output = Some(output::Source::new(33, Default::default()));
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
