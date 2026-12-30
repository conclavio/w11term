//! Provider selection is scoped to the live analysis tab. Opening history
//! alone never switches the destination or changes saved OpenRouter settings.
use super::*;
use openrouter::webui::Server;

pub(super) struct WebModel {
    pub server: Server,
    pub model: String,
    pub preferred: Option<String>,
    pub current: bool,
    pub picker: Option<ModelPicker>,
}

impl From<openrouter::webui::Profile> for WebModel {
    fn from(profile: openrouter::webui::Profile) -> Self {
        Self {
            server: profile.server,
            model: profile.preferred.clone().unwrap_or_default(),
            preferred: profile.preferred,
            current: true,
            picker: None,
        }
    }
}

/// Recent analyses are only kept in this tab. Preserve the request target,
/// never a credential, approval, or cached picker.
pub(super) enum Destination {
    Unresolved,
    Router(Preferences),
    Web(Box<WebModel>),
}

impl Destination {
    pub(super) fn capture(page: &PageState) -> Self {
        if page.needs_provider {
            return Self::Unresolved;
        }
        match &page.web_model {
            Some(active) => Self::Web(Box::new(WebModel {
                server: active.server.clone(),
                model: active.model.clone(),
                preferred: active.preferred.clone(),
                current: active.current,
                picker: None,
            })),
            None => Self::Router(page.prefs.clone()),
        }
    }

    pub(super) fn provider(&self) -> &'static str {
        match self {
            Self::Unresolved => "Choose provider",
            Self::Router(_) => "OpenRouter",
            Self::Web(active) => active.server.provider(),
        }
    }

    pub(super) fn web_mut(&mut self) -> Option<&mut WebModel> {
        match self {
            Self::Web(active) => Some(active),
            Self::Unresolved | Self::Router(_) => None,
        }
    }

    pub(super) fn restore(self, page: &mut PageState) {
        page.review = None;
        page.direct = Default::default();
        page.key = Zeroizing::default();
        page.needs_provider = matches!(self, Self::Unresolved);
        match self {
            Self::Unresolved => page.web_model = None,
            Self::Router(prefs) => {
                page.web_model = None;
                page.prefs.model = prefs.model;
                // Restoring an older draft must never silently relax routing privacy.
                page.prefs.require_zdr |= prefs.require_zdr;
            }
            Self::Web(mut saved) => {
                if let Some(active) = &mut page.web_model
                    && active.server == saved.server
                {
                    saved.picker = active.picker.take();
                }
                page.web_model = Some(saved);
            }
        }
        page.show_settings = !page.can_submit() || page.selected_model().is_empty();
    }
}

impl PageState {
    pub(super) fn use_server(&mut self, profile: openrouter::webui::Profile) {
        self.needs_provider = false;
        if self
            .web_model
            .as_ref()
            .is_none_or(|active| active.server != profile.server)
        {
            self.web_model = Some(Box::new(profile.into()));
        }
        self.review = None;
        self.key = Zeroizing::default();
        self.direct = Default::default();
        self.web = None;
        self.library = library::Panel::Closed;
        self.show_settings = true;
        self.status = None;
    }

    fn web_selections(&mut self) -> impl Iterator<Item = &mut WebModel> {
        self.web_model.as_deref_mut().into_iter().chain(
            self.recent
                .iter_mut()
                .filter_map(|entry| entry.destination.web_mut()),
        )
    }

    pub(super) fn sync_preference(&mut self, profile: &openrouter::webui::Profile) {
        for active in self
            .web_selections()
            .filter(|active| active.server == profile.server)
        {
            active.preferred.clone_from(&profile.preferred);
        }
    }

    pub(super) fn check_server(&mut self, server: Option<&Server>) {
        self.check_connection(server.is_some_and(Server::is_openai), server);
    }

    pub(super) fn check_connection(&mut self, openai: bool, server: Option<&Server>) {
        // Only Open WebUI has a chat history. Rotating the separate direct
        // credential must leave those links and their approvals alone.
        if !openai {
            for link in std::iter::once(&mut self.created_chat)
                .chain(self.recent.iter_mut().map(|entry| &mut entry.created_chat))
            {
                link.take_if(|chat| Some(chat.link.server()) != server);
            }
        }
        for active in self
            .web_selections()
            .filter(|m| m.server.is_openai() == openai)
        {
            active.current = Some(&active.server) == server;
            if !active.current {
                active.preferred = None;
                active.picker = None;
            }
        }
        if self
            .web_model
            .as_ref()
            .is_some_and(|active| !active.current)
        {
            self.review = None;
        }
    }

    pub(super) fn server(&self) -> Option<&Server> {
        self.web_model.as_ref().map(|selection| &selection.server)
    }

    pub(super) fn selected_picker(&self) -> &Option<ModelPicker> {
        self.web_model
            .as_ref()
            .map_or(&self.model_picker, |web| &web.picker)
    }

    pub(super) fn can_submit(&self) -> bool {
        !self.needs_provider
            && !self.direct.editing()
            && self
                .web_model
                .as_ref()
                .map_or(self.saved_key, |active| active.current)
    }

    pub(super) fn selected_model(&self) -> &str {
        self.web_model
            .as_ref()
            .map_or(self.prefs.model.as_str(), |active| active.model.as_str())
    }

    pub(super) fn take_review(&mut self, ticket: &Arc<()>) -> Option<Review> {
        let review = self.review.as_ref()?;
        if !self.can_submit()
            || !Arc::ptr_eq(ticket, &review.ticket())
            || review.web_server() != self.server()
        {
            return None;
        }
        self.review.take()
    }

    pub(super) fn waiting_label(&self) -> &'static str {
        match self.server() {
            Some(s) if s.is_openai() => "Waiting for the OpenAI endpoint…",
            Some(_) => "Waiting for Open WebUI…",
            None => "Waiting for OpenRouter…",
        }
    }

    pub(super) fn provider_controls(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> KeyedView {
        let button = panel_button(id, ctx);
        let router = || button("Use OpenRouter", idle, Action::UseRouter);
        let web = || {
            button("Use Open WebUI", idle, |id| {
                Action::WebUi(id, webui::Action::ChooseProvider)
            })
        };
        let api = || self.openai_button(id, ctx, idle);
        let (first, second) = match self.server() {
            Some(s) if s.is_openai() => (router(), web()),
            Some(_) => (router(), api()),
            None => (api(), web()),
        };
        let sequence = self.sequence;
        let terminal = Button::new()
            .is_enabled(idle && !self.redaction_pending())
            .on_click(ctx.callback(move |_| message(Action::ShowTerminalOutput(id, sequence))))
            .content("Open Terminal output");
        KeyedView::new(
            "providers",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((first, second, webui::entry(id, idle, ctx), terminal)),
        )
    }

    pub(super) fn web_model_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let Some(active) = self.web_model.as_ref() else {
            return;
        };
        let server = active.server.clone();
        let direct = server.is_openai();
        let provider = server.provider();
        fields.push(line(
            "web-target",
            if direct {
                format!("{provider} · {}", server.address)
            } else {
                format!(
                    "Open WebUI · {} · {}",
                    approval_text_preview(&server.name, 64),
                    server.address
                )
            },
        ));
        if !active.current {
            fields.push(line("changed", if direct {
                "This connection changed. Choose Use OpenAI to load the current connection."
            } else {
                "The connection changed. Choose a connection in Open WebUI history or switch to OpenRouter."
            }));
        }
        if !self.show_settings {
            fields.push(line(
                "web-model-label",
                if active.model.is_empty() {
                    format!("Enter an {provider} model ID in Model settings.")
                } else {
                    format!("Model {}", approval_text_preview(&active.model, 200))
                },
            ));
            return;
        }
        fields.push(self.provider_controls(id, ctx, idle));
        if direct {
            fields.push(self.openai_controls(id, ctx, idle, active));
            if !active.current {
                return;
            }
        }
        fields.push(line("route-info", "This tab uses the selected server until you switch back or close it. The server controls model routing, filters and retention. OpenRouter privacy settings do not apply."));
        let saved = active.preferred.as_ref() == Some(&active.model);
        let name = match (direct, saved) {
            (true, true) => "Forget preferred OpenAI model",
            (true, false) => "Set as preferred OpenAI model",
            (false, true) => "Forget preferred Open WebUI model",
            (false, false) => "Set as preferred Open WebUI model",
        };
        let hint = if saved {
            name.to_owned()
        } else if let Some(previous) = &active.preferred {
            format!("Replace preferred model {previous} with this model")
        } else {
            format!("Use this model when you choose this {provider} connection")
        };
        let expected = active.preferred.clone();
        let model = active.model.clone();
        let target = server.clone();
        let restore = if let Some(preferred) = active.preferred.clone().filter(|_| !saved) {
            let target = server.clone();
            let hint = format!("Use {preferred}");
            title_tools::button(if direct {
                "Use preferred OpenAI model"
            } else {
                "Use preferred Open WebUI model"
            })
            .grid_column(2)
            .is_enabled(idle && active.current)
            .on_click(ctx.callback(move |_| {
                message(Action::WebModel(id, target.clone(), preferred.clone()))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e7a7}")
                    .tooltip_with(title_tools::below(hint)),
            )
        } else {
            View::empty()
        };
        let model_label = if direct {
            "OpenAI model ID"
        } else {
            "Open WebUI model ID"
        };
        fields.push(KeyedView::new(
            if direct { "direct-model" } else { "web-model" },
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    TextBox::new()
                        .automation_name(model_label)
                        .placeholder_text(model_label)
                        .text(&active.model)
                        .is_enabled(idle && active.current)
                        .on_text_changed(ctx.callback(move |model| {
                            message(Action::WebModel(id, server.clone(), model))
                        })),
                    title_tools::button(name)
                        .grid_column(1)
                        .is_enabled(
                            idle && active.current && openrouter::webui::valid_model(&active.model),
                        )
                        .on_click(ctx.callback(move |_| {
                            message(Action::WebUi(
                                id,
                                webui::Action::Prefer(
                                    target.clone(),
                                    expected.clone(),
                                    model.clone(),
                                ),
                            ))
                        }))
                        .content(
                            FontIcon::new()
                                .glyph(if saved { "\u{e735}" } else { "\u{e734}" })
                                .tooltip_with(title_tools::below(hint)),
                        ),
                    restore,
                )),
        ));
        if active.current {
            self.catalog_fields(id, ctx, fields);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab(revision: u64) -> Server {
        serde_json::from_value(serde_json::json!({"name":"Lab", "address":"https://example.org/", "revision":revision})).unwrap()
    }

    #[test]
    fn analysis_titles_follow_the_selected_destination_without_connection_details() {
        let mut page = PageState::default();
        assert_eq!(page.assistance_title(), LABEL);
        page.use_server(lab(1).into());
        assert_eq!(page.assistance_title(), "Open WebUI assistance");
        page.check_server(Some(&lab(2)));
        assert_eq!(page.assistance_title(), "Choose provider");

        for (address, label) in [
            ("https://api.openai.com/v1/", "OpenAI assistance"),
            ("https://example.org/private/", "OpenAI compatible"),
        ] {
            let direct: Server = serde_json::from_value(serde_json::json!({
                "name":"Private connection", "address":address, "revision":2, "is_openai":true
            }))
            .unwrap();
            page.use_server(direct.into());
            assert_eq!(page.assistance_title(), label);
        }
        page.task = Some(Task::Scratchpad);
        assert_eq!(page.assistance_title(), "SSH scratchpad");
        page.attachment = Some(Attachment::Scratchpad {
            scratchpad: "private".into(),
        });
        assert_eq!(page.assistance_title(), "OpenAI compatible");
        page.needs_provider = true;
        assert_eq!(page.assistance_title(), "Choose provider");
    }

    #[test]
    fn quoted_chat_drafts_and_attachments_name_only_the_current_destination() {
        let mut page = PageState::default();
        page.task = Some(Task::WebChat);
        let router = "Review quoted conversation text before sharing with OpenRouter";
        let lab_label = "Review quoted conversation text before sharing with Open WebUI · Lab";
        assert_eq!(page.evidence_label(), router);
        page.use_server(lab(1).into());
        assert_eq!(page.evidence_label(), lab_label);
        page.task = Some(Task::CommandOutput);
        page.attachment = Some(Attachment::WebChat {
            web_chat: "sample".into(),
        });
        assert_eq!(page.evidence_label(), lab_label);
        page.check_server(Some(&lab(2)));
        assert!(!page.can_submit());
        assert_eq!(
            page.evidence_label(),
            "Choose a current connection before sharing quoted conversation text."
        );
        page.web_model = None;
        assert_eq!(page.evidence_label(), router);
        page.detach();
        assert_eq!(page.evidence_label(), "Explain completed command output");
    }

    #[test]
    fn recent_drafts_restore_their_own_route_and_preserve_the_stricter_retention_setting() {
        let mut page = PageState::default();
        page.saved_key = true;
        page.prefs.model = "first/router".into();
        page.prefs.require_zdr = false;
        page.question = "router draft".into();
        page.switch_away();
        let router = page.sequence;
        page.use_server(lab(1).into());
        page.set_model("lab:latest".into());
        page.prefs.model = "unrelated/router".into();
        page.prefs.require_zdr = true;
        page.question = "lab draft".into();
        page.review = Some(
            Review::prepare_via(Task::Draft, page.prefs.clone(), "test".into(), Some(lab(1)))
                .unwrap(),
        );
        page.resume(router);
        let web = page.sequence;
        assert!(page.review.is_none());
        assert!(page.server().is_none());
        assert_eq!(page.question, "router draft");
        assert_eq!(page.selected_model(), "first/router");
        assert!(page.prefs.require_zdr);
        page.sync_preference(&openrouter::webui::Profile {
            server: lab(1),
            preferred: Some("new-choice".into()),
        });
        page.resume(web);
        assert_eq!(page.server(), Some(&lab(1)));
        assert_eq!(page.selected_model(), "lab:latest");
        assert_eq!(
            page.web_model.as_ref().unwrap().preferred.as_deref(),
            Some("new-choice")
        );
        assert_eq!(page.question, "lab draft");
        page.resume(page.sequence);
        page.check_server(Some(&lab(2)));
        page.resume(page.sequence);
        assert_eq!(page.server(), Some(&lab(1)));
        assert!(!page.can_submit() && page.show_settings);
        assert!(page.web_model.as_ref().unwrap().preferred.is_none());
    }

    #[test]
    fn restoring_a_router_draft_keeps_its_original_retention_requirement() {
        let mut page = PageState::default();
        page.prefs.require_zdr = true;
        page.question = "only zero retention".into();
        page.switch_away();
        page.prefs.require_zdr = false;
        page.resume(page.sequence);
        assert!(page.prefs.require_zdr);
    }

    #[test]
    fn switching_routes_retires_approvals_and_changed_servers_never_fall_back() {
        let mut page = PageState::default();
        page.prefs.model = "router/model".into();
        page.question = "keep this".into();
        page.saved_key = true;
        let old = Review::prepare(Task::Draft, page.prefs.clone(), "test".into()).unwrap();
        let ticket = old.ticket();
        page.review = Some(old);
        page.use_server(lab(1).into());
        assert!(page.review.is_none() && page.selected_model().is_empty());
        let review =
            Review::prepare_via(Task::Draft, page.prefs.clone(), "test".into(), Some(lab(1)))
                .unwrap();
        let current = review.ticket();
        page.review = Some(review);
        assert!(page.take_review(&ticket).is_none());
        page.check_server(Some(&lab(2)));
        assert!(!page.can_submit());
        assert!(page.take_review(&current).is_none());
        assert_eq!(page.prefs.model, "router/model");
        assert_eq!(page.question, "keep this");
        page.saved_key = false;
        page.use_server(lab(2).into());
        assert!(page.can_submit());
        page.check_server(None);
        assert!(!page.can_submit());
    }
}
