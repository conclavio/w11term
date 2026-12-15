//! One endpoint and its own protected API key, separate from OpenRouter and
//! Open WebUI. Only the setup editor ever holds a user-entered key.
use super::*;
use openrouter::webui::{self as api, Profile, Server};

const DEFAULT_URL: &str = "https://api.openai.com/v1";

#[derive(Default)]
pub(super) struct State(Option<Box<Editor>>);

impl State {
    pub(super) fn editing(&self) -> bool {
        self.0.is_some()
    }
}

struct Editor {
    ticket: Arc<()>,
    expected: Option<Server>,
    forget: bool,
    address: String,
    model: String,
    key: Zeroizing<String>,
    key_owner: Arc<()>,
}

impl Editor {
    fn new(expected: Option<Server>, model: String, forget: bool) -> Self {
        Self {
            ticket: Arc::new(()),
            address: expected
                .as_ref()
                .map_or_else(|| DEFAULT_URL.into(), |s| s.address.clone()),
            expected,
            forget,
            model,
            key: Default::default(),
            key_owner: Arc::new(()),
        }
    }

    fn keep_key(&self) -> bool {
        self.expected
            .as_ref()
            .is_some_and(|server| server.address == self.address)
    }

    fn missing(&self) -> Option<&'static str> {
        if self.address.trim().is_empty() {
            Some("Enter the API base URL including its version path.")
        } else if !self.model.trim().is_empty() && !api::valid_model(self.model.trim()) {
            Some("Enter a valid model ID or leave it blank to browse models after saving.")
        } else if self.key.is_empty() && !self.keep_key() {
            Some("Enter the API key for this URL.")
        } else {
            None
        }
    }

    fn update(&mut self, action: Action) {
        match action {
            Action::Address(ticket, address)
                if Arc::ptr_eq(&self.ticket, &ticket) && self.address != address =>
            {
                // A queued change from the old password box must not associate
                // a previous endpoint's credential with the new destination.
                self.key_owner = Arc::new(());
                self.key = Zeroizing::default();
                self.address = address;
            }
            Action::Model(ticket, model) if Arc::ptr_eq(&self.ticket, &ticket) => {
                self.model = model
            }
            Action::Key(owner, key) if Arc::ptr_eq(&self.key_owner, &owner) => self.key = key,
            _ => {}
        }
    }
}

pub enum Action {
    Choose(Option<Server>),
    Open(Server, bool),
    Address(Arc<()>, String),
    Model(Arc<()>, String),
    Key(Arc<()>, Zeroizing<String>),
    Commit(Arc<()>),
    Cancel(Arc<()>),
}

pub enum Outcome {
    Connection(Option<Profile>),
    Forgotten,
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::Direct(id, action))
}

impl PageState {
    pub(super) fn direct_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !self.loaded || !self.show_settings || self.pending.is_some() {
            return;
        }
        if let Some(editor) = self.direct.0.as_mut() {
            match action {
                Action::Cancel(ticket) if Arc::ptr_eq(&ticket, &editor.ticket) => {
                    self.direct = State::default();
                    self.status = None;
                }
                Action::Commit(ticket) if Arc::ptr_eq(&ticket, &editor.ticket) => {
                    let expected = editor.expected.clone();
                    if editor.forget {
                        let Some(server) = expected.filter(|s| self.server() == Some(s)) else {
                            return;
                        };
                        let (ticket, _) = self.begin("Removing the OpenAI connection…", false);
                        run(ctx, id, ticket, move |_| {
                            api::forget_openai(&server)?;
                            Ok(super::Outcome::Direct(Outcome::Forgotten))
                        });
                    } else if editor.missing().is_none() {
                        let address = editor.address.trim().to_owned();
                        let model = editor.model.trim().to_owned();
                        editor.key_owner = Arc::new(());
                        let key = std::mem::take(&mut editor.key);
                        let (ticket, _) = self.begin("Protecting the OpenAI connection…", false);
                        run(ctx, id, ticket, move |_| {
                            let profile =
                                api::save_openai(expected.as_ref(), &address, &key, &model)?;
                            Ok(super::Outcome::Direct(Outcome::Connection(Some(profile))))
                        });
                    }
                }
                other if !editor.forget => editor.update(other),
                _ => {}
            }
            return;
        }
        match action {
            Action::Choose(previous) if self.server() == previous.as_ref() => {
                self.review = None;
                self.key = Zeroizing::default();
                let (ticket, _) = self.begin("Reading OpenAI settings…", false);
                run(ctx, id, ticket, |_| {
                    Ok(super::Outcome::Direct(Outcome::Connection(
                        api::openai_profile()?,
                    )))
                });
            }
            Action::Open(server, forget)
                if server.is_openai() && self.server() == Some(&server) && self.can_submit() =>
            {
                self.review = None;
                self.status = None;
                self.direct.0 = Some(Box::new(Editor::new(
                    Some(server),
                    self.selected_model().to_owned(),
                    forget,
                )));
            }
            _ => {}
        }
    }

    pub(super) fn direct_outcome(&mut self, outcome: Outcome) {
        self.review = None;
        self.direct = State::default();
        self.key = Zeroizing::default();
        match outcome {
            Outcome::Connection(Some(profile)) => {
                self.check_connection(true, Some(&profile.server));
                self.sync_preference(&profile);
                self.use_server(profile);
            }
            Outcome::Connection(None) => {
                self.check_connection(true, None);
                self.direct.0 = Some(Box::new(Editor::new(None, String::new(), false)));
            }
            Outcome::Forgotten => {
                self.check_connection(true, None);
                self.status = Some("OpenAI connection removed".into());
            }
        }
    }

    pub(super) fn openai_button(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> View {
        let previous = self.server().cloned();
        Button::new()
            .is_enabled(idle)
            .on_click(ctx.callback(move |_| event(id, Action::Choose(previous.clone()))))
            .content("Use OpenAI")
    }

    pub(super) fn openai_controls(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        active: &provider::WebModel,
    ) -> KeyedView {
        if !active.current {
            return KeyedView::new("reload-openai", self.openai_button(id, ctx, idle));
        }
        let button = |label: &'static str, forget| {
            let server = active.server.clone();
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| event(id, Action::Open(server.clone(), forget))))
                .content(label)
        };
        // A different window can rotate or remove the credential without
        // changing this tab's cached current flag. Allow an explicit reload
        // without making the user switch providers or retrying a request.
        let previous = active.server.clone();
        let reload = "Reload OpenAI connection";
        KeyedView::new(
            "openai-controls",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    button("Edit OpenAI connection", false),
                    button("Forget OpenAI connection", true),
                    title_tools::button(reload)
                        .is_enabled(idle)
                        .on_click(
                            ctx.callback(move |_| {
                                event(id, Action::Choose(Some(previous.clone())))
                            }),
                        )
                        .content(
                            FontIcon::new()
                                .glyph("\u{e72c}")
                                .tooltip_with(title_tools::below(reload)),
                        ),
                )),
        )
    }

    pub(super) fn direct_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) -> bool {
        let Some(editor) = &self.direct.0 else {
            return false;
        };
        let missing = if editor.forget {
            fields.push(line("forget-openai", format!(
                "Remove the saved key and model for {}? Analyses using this connection will need a new connection before sending.", editor.address
            )));
            None
        } else {
            let address_ticket = editor.ticket.clone();
            let model_ticket = editor.ticket.clone();
            let owner = editor.key_owner.clone();
            fields.extend([
                line("direct-intro", "OpenAI or compatible API · Use the base URL before /chat/completions. Saving protects the key for this Windows user without contacting the server."),
                KeyedView::new(
                    "direct-url",
                    TextBox::new()
                        .automation_name("OpenAI API base URL")
                        .placeholder_text(DEFAULT_URL)
                        .text(&editor.address)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |s| event(id, Action::Address(address_ticket.clone(), s)))),
                ),
                KeyedView::new(
                    "direct-edit-model",
                    TextBox::new()
                        .automation_name("OpenAI model ID")
                        .placeholder_text("Model ID (optional)")
                        .text(&editor.model)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |s| event(id, Action::Model(model_ticket.clone(), s)))),
                ),
                line("direct-key-label", if editor.keep_key() {
                    "OpenAI API key · Leave blank to keep the saved key for this URL."
                } else {
                    "OpenAI API key · Changing the URL clears this field."
                }),
                KeyedView::new(
                    "direct-key",
                    PasswordBox::new()
                        .automation_name("OpenAI API key")
                        .password_reveal_mode(PasswordRevealMode::Hidden)
                        .password(editor.key.as_str())
                        .is_enabled(idle)
                        .on_password_changed(ctx.callback(move |s| event(id, Action::Key(owner.clone(), Zeroizing::new(s))))),
                ),
            ]);
            editor.missing()
        };
        if let Some(reason) = missing.filter(|_| idle) {
            fields.push(line("direct-required", reason));
        }
        let commit = editor.ticket.clone();
        let cancel = editor.ticket.clone();
        fields.push(KeyedView::new(
            "direct-actions",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .is_enabled(idle && missing.is_none())
                        .on_click(ctx.callback(move |_| event(id, Action::Commit(commit.clone()))))
                        .content(if editor.forget {
                            "Confirm forget OpenAI"
                        } else {
                            "Save and use OpenAI"
                        }),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| event(id, Action::Cancel(cancel.clone()))))
                        .content("Cancel"),
                )),
        ));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(direct: bool, revision: u64) -> Server {
        serde_json::from_value(serde_json::json!({
            "name": "Lab", "address": "https://example.org/v1/",
            "is_openai": direct, "revision": revision
        }))
        .unwrap()
    }

    #[test]
    fn changing_the_api_url_wipes_the_key_and_rejects_late_password_callbacks() {
        let fresh = Editor::new(None, String::new(), false);
        assert!(fresh.missing().is_some());
        let mut edit = Editor::new(Some(server(true, 1)), String::new(), false);
        assert!(edit.key.is_empty());
        assert!(edit.missing().is_none());
        let owner = edit.key_owner.clone();
        edit.update(Action::Key(
            owner.clone(),
            Zeroizing::new("original".into()),
        ));
        assert!(edit.missing().is_none());
        edit.update(Action::Address(
            edit.ticket.clone(),
            "https://example.org/other/".into(),
        ));
        assert!(edit.key.is_empty());
        edit.update(Action::Key(owner, Zeroizing::new("previous".into())));
        assert!(edit.key.is_empty());
        assert!(edit.missing().is_some());
    }

    #[test]
    fn reloading_a_replaced_connection_preserves_the_draft_but_retires_review_and_old_destinations()
    {
        let mut page = PageState::default();
        let original = server(true, 1);
        page.use_server(Profile {
            server: original.clone(),
            preferred: Some("first".into()),
        });
        page.question = "earlier".into();
        page.switch_away();
        let earlier = page.sequence;
        page.evidence = "draft".into();
        page.question = "current".into();
        page.review = Some(
            Review::prepare_via(
                Task::Explain,
                Preferences {
                    model: "first".into(),
                    require_zdr: false,
                },
                page.evidence.clone(),
                Some(original.clone()),
            )
            .unwrap(),
        );
        let ticket = page.review.as_ref().unwrap().ticket();
        assert!(page.can_submit());

        let replacement = server(true, 2);
        page.direct_outcome(Outcome::Connection(Some(Profile {
            server: replacement.clone(),
            preferred: Some("second".into()),
        })));
        assert!(page.review.is_none());
        assert!(page.take_review(&ticket).is_none());
        assert_eq!(page.evidence, "draft");
        assert_eq!(page.question, "current");
        assert_eq!(page.server(), Some(&replacement));
        assert_eq!(page.selected_model(), "second");
        assert!(page.can_submit());

        page.resume(earlier);
        assert_eq!(page.server(), Some(&original));
        assert!(!page.can_submit());
    }

    #[test]
    fn reloading_a_removed_connection_opens_setup_without_router_fallback() {
        let mut page = PageState::default();
        page.saved_key = true;
        let original = server(true, 1);
        page.use_server(original.clone().into());
        page.direct_outcome(Outcome::Connection(None));
        assert!(page.direct.editing());
        assert_eq!(page.server(), Some(&original));
        assert!(!page.can_submit());
        assert!(page.show_settings);
    }

    #[test]
    fn direct_and_webui_history_keep_their_own_connection_and_never_fall_back() {
        let mut page = PageState::default();
        page.saved_key = true;
        let direct = server(true, 1);
        let web = server(false, 1);
        page.direct_outcome(Outcome::Connection(Some(Profile {
            server: direct.clone(),
            preferred: Some("model".into()),
        })));
        assert!(page.can_submit());
        page.question = "first".into();
        page.switch_away();
        let first = page.sequence;
        page.use_server(web.clone().into());
        page.set_model("local".into());
        page.question = "second".into();
        page.check_server(Some(&web));
        page.resume(first);
        assert_eq!(page.server(), Some(&direct));
        assert_eq!(page.selected_model(), "model");
        assert!(page.can_submit());
        page.direct_outcome(Outcome::Forgotten);
        assert_eq!(page.server(), Some(&direct));
        assert!(!page.can_submit());
        page.resume(page.sequence);
        assert_eq!(page.server(), Some(&web));
        assert!(page.can_submit());
        page.check_connection(true, Some(&server(true, 2)));
        page.resume(page.sequence);
        assert_eq!(page.server(), Some(&direct));
        assert!(!page.can_submit());
        assert!(page.show_settings);
    }
}
