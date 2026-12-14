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

impl PageState {
    pub(super) fn use_server(&mut self, profile: openrouter::webui::Profile) {
        let openrouter::webui::Profile { server, preferred } = profile;
        if self
            .web_model
            .as_ref()
            .is_none_or(|active| active.server != server)
        {
            self.web_model = Some(Box::new(WebModel {
                server,
                model: preferred.clone().unwrap_or_default(),
                preferred,
                current: true,
                picker: None,
            }));
        }
        self.review = None;
        self.key = Zeroizing::default();
        self.web = None;
        self.library = library::Panel::Closed;
        self.show_settings = true;
        self.status = None;
    }

    pub(super) fn check_server(&mut self, server: Option<&Server>) {
        if let Some(active) = &mut self.web_model {
            active.current = Some(&active.server) == server;
            if !active.current {
                self.review = None;
            }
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
        self.web_model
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
        if self.web_model.is_some() {
            "Waiting for Open WebUI…"
        } else {
            "Waiting for OpenRouter…"
        }
    }

    pub(super) fn provider_controls(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> KeyedView {
        let button = panel_button(id, ctx);
        let switch = if self.web_model.is_some() {
            button("Use OpenRouter", idle, Action::UseRouter)
        } else {
            button("Use Open WebUI", idle, |id| {
                Action::WebUi(id, webui::Action::ChooseProvider)
            })
        };
        KeyedView::new(
            "providers",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((switch, webui::entry(id, idle, ctx))),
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
        fields.push(line(
            "web-target",
            format!(
                "Open WebUI · {} · {}",
                approval_text_preview(&server.name, 64),
                server.address
            ),
        ));
        if !active.current {
            fields.push(line("changed", "The connection changed. Choose a connection in Open WebUI history or switch to OpenRouter."));
        }
        if !self.show_settings {
            fields.push(line(
                "web-model-label",
                if active.model.is_empty() {
                    "Enter an Open WebUI model ID in Model settings.".into()
                } else {
                    format!("Model {}", approval_text_preview(&active.model, 200))
                },
            ));
            return;
        }
        fields.push(self.provider_controls(id, ctx, idle));
        fields.push(line("route-info", "This tab uses the selected server until you switch back or close it. The server controls model routing, filters and retention. OpenRouter privacy settings do not apply."));
        let saved = active.preferred.as_ref() == Some(&active.model);
        let name = if saved {
            "Forget preferred Open WebUI model"
        } else {
            "Set as preferred Open WebUI model"
        };
        let hint = if saved {
            name.to_owned()
        } else if let Some(previous) = &active.preferred {
            format!("Replace preferred model {previous} with this model")
        } else {
            "Use this model when you choose this Open WebUI connection".into()
        };
        let expected = active.preferred.clone();
        let model = active.model.clone();
        let target = server.clone();
        let restore = if let Some(preferred) = active.preferred.clone().filter(|_| !saved) {
            let target = server.clone();
            let hint = format!("Use {preferred}");
            title_tools::button("Use preferred Open WebUI model")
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
        fields.push(KeyedView::new(
            "web-model",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    TextBox::new()
                        .automation_name("Open WebUI model ID")
                        .placeholder_text("Open WebUI model ID")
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
