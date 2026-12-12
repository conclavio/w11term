use super::*;
use w11term::{
    diagnostic_text::{approval_text, safe_text, ssh_endpoint},
    profiles::SavedVaultPassword,
};

const LABEL: &str = "Forget saved password…";

#[derive(Clone)]
enum Phase {
    Idle,
    Choosing,
    Confirm(SavedVaultPassword),
    Pending,
}

#[derive(Clone)]
pub(super) struct Editor {
    ticket: Arc<()>,
    phase: Phase,
    feedback: String,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            ticket: Arc::new(()),
            phase: Phase::Idle,
            feedback: String::new(),
        }
    }
}

impl Editor {
    pub(super) fn cancel_confirmation(&mut self) {
        if matches!(self.phase, Phase::Choosing | Phase::Confirm(_)) {
            *self = Self::default();
        }
    }
}

fn label(password: &SavedVaultPassword) -> String {
    let (host, user, port) = password.endpoint();
    let endpoint = approval_text(&ssh_endpoint(user, host, port));
    match password.jump_number() {
        Some(number) => format!("Jump host {number} · {endpoint}"),
        None => format!("SSH destination · {endpoint}"),
    }
}

pub enum Action {
    Choose(bool),
    Ask(SavedVaultPassword),
    Cancel,
    Forget,
    Done(Result<usize, String>),
}

pub(super) fn view(
    id: TabId,
    base: &ProfileSnapshot,
    editor: &Editor,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let ticket = editor.ticket.clone();
    if let Phase::Confirm(target) = &editor.phase {
        let question = format!(
            "Forget the saved Windows password for {}? Profiles and jump hosts that share this saved password may prompt again. A successful sign-in can save it again.",
            label(target)
        );
        let confirm_ticket = ticket.clone();
        let cancel = Button::new()
            .on_click(ctx.callback(move |_| {
                Message::ForgetVaultPassword(id, ticket.clone(), Action::Cancel)
            }))
            .content("Keep saved password");
        let confirm = Button::new()
            .automation_name("Confirm forget saved password")
            .on_click(ctx.callback(move |_| {
                Message::ForgetVaultPassword(id, confirm_ticket.clone(), Action::Forget)
            }))
            .content("Forget password");
        return StackPanel::new().spacing(6.0).children((
            TextBlock::new()
                .text(question)
                .text_wrapping(TextWrapping::Wrap),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((cancel, confirm)),
        ));
    }
    if matches!(editor.phase, Phase::Pending) {
        return TextBlock::new()
            .text("Forgetting the saved Windows password…")
            .into();
    }
    let targets = base.saved_vault_passwords();
    let review = |target: SavedVaultPassword, name: &str| {
        let ticket = ticket.clone();
        Button::new()
            .automation_name(name)
            .horizontal_alignment(HorizontalAlignment::Left)
            .on_click(ctx.callback(move |_| {
                Message::ForgetVaultPassword(id, ticket.clone(), Action::Ask(target.clone()))
            }))
            .content(
                TextBlock::new()
                    .text(name)
                    .text_wrapping(TextWrapping::Wrap),
            )
    };
    let button = match targets.as_slice() {
        [] => return View::empty(),
        [only] => review(only.clone(), LABEL),
        _ => {
            // Keep the endpoint bound to the action. Display labels are for review only.
            let choices = targets
                .into_iter()
                .enumerate()
                .map(|(index, target)| {
                    let name = label(&target);
                    KeyedView::new(index, review(target, &name))
                })
                .collect::<Vec<_>>();
            Expander::new()
                .automation_name(LABEL)
                .is_expanded(matches!(editor.phase, Phase::Choosing))
                .on_is_expanded_changed(ctx.callback(move |open| {
                    Message::ForgetVaultPassword(id, ticket.clone(), Action::Choose(open))
                }))
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(LABEL)),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.0).keyed_children(choices),
                    ),
                ])
        }
    };
    let text = &editor.feedback;
    if text.is_empty() {
        button
    } else {
        StackPanel::new().spacing(6.0).children((
            button,
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap),
        ))
    }
}

impl TerminalApp {
    pub(super) fn forget_vault_password(
        &mut self,
        id: TabId,
        ticket: Arc<()>,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if !matches!(action, Action::Done(_)) && self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(AppTab {
            page: Page::NewProfile(draft),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        let Some(base) = draft.origin.editing() else {
            return;
        };
        let editor = draft.vault_forget.as_mut();
        if !Arc::ptr_eq(&editor.ticket, &ticket) {
            return;
        }
        match action {
            Action::Choose(true) if matches!(editor.phase, Phase::Idle) => {
                editor.phase = Phase::Choosing;
            }
            Action::Choose(false) if matches!(editor.phase, Phase::Choosing) => {
                editor.cancel_confirmation();
            }
            Action::Ask(target)
                if matches!(editor.phase, Phase::Idle | Phase::Choosing)
                    && base.saved_vault_passwords().contains(&target) =>
            {
                editor.phase = Phase::Confirm(target);
                editor.feedback.clear();
            }
            Action::Cancel => editor.cancel_confirmation(),
            Action::Forget => {
                let Phase::Confirm(target) = &editor.phase else {
                    return;
                };
                let target = target.clone();
                let catalog_path = self.store.path().to_owned();
                let base = base.clone();
                editor.phase = Phase::Pending;
                let rejected_ticket = ticket.clone();
                ctx.spawn_background_with_rejection(
                    move |_| {
                        let result = ProfileStore::new(catalog_path)
                            .and_then(|store| store.forget_saved_vault_password(&base, &target));
                        Message::ForgetVaultPassword(
                            id,
                            ticket,
                            Action::Done(result.map_err(|error| format!("{error:#}"))),
                        )
                    },
                    Message::ForgetVaultPassword(
                        id,
                        rejected_ticket,
                        Action::Done(Err("The password worker is busy. Try again.".into())),
                    ),
                );
            }
            Action::Done(result) if matches!(editor.phase, Phase::Pending) => {
                *editor = Editor::default();
                editor.feedback = match result {
                    Ok(0) => "No Windows password was saved for this credential.".into(),
                    Ok(_) => "Forgot the saved Windows password.".into(),
                    Err(error) => safe_text(&error),
                };
            }
            _ => {}
        }
    }
}
