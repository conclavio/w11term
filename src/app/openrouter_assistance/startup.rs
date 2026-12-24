//! One explicit preference for new tabs. Switching in a live analysis is
//! independent, including when restoring an earlier draft from Recent.
use super::*;
use openrouter::webui::{Profile, Server, Startup};

pub struct Loaded {
    record: Option<Startup>,
    selected: Result<Option<Profile>, String>,
}

pub struct Edit {
    record: Arc<Option<Startup>>,
    destination: Option<Server>,
}

pub struct Saved {
    record: Option<Startup>,
    status: String,
}

pub(super) fn load() -> Loaded {
    match Startup::load() {
        Ok(record) => Loaded {
            selected: record.resolve().map_err(|e| format!("{e:#}")),
            record: Some(record),
        },
        Err(e) => Loaded {
            record: None,
            selected: Err(format!("{e:#}")),
        },
    }
}

impl PageState {
    pub(super) fn initialize_provider(&mut self, loaded: Loaded) {
        self.default_provider = Arc::new(loaded.record);
        match loaded.selected {
            Ok(None) => (),
            Ok(Some(profile)) => {
                // Startup also runs on the way into Saved analyses. Preserve
                // that navigation and any error while capturing the evidence.
                self.web_model = Some(Box::new(profile.into()));
                self.set_settings_visible(self.selected_model().is_empty());
            }
            Err(reason) => {
                self.needs_provider = true;
                self.review = None;
                self.show_settings = true;
                self.status = Some(match self.status.take() {
                    Some(status) => format!("{reason}\n{status}"),
                    None => reason,
                });
            }
        }
    }

    pub(super) fn update_startup(
        &mut self,
        id: TabId,
        edit: Edit,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if !self.loaded
            || !self.show_settings
            || !self.conversation_visible()
            || self.needs_provider
            || self.direct.editing()
            || self.web_model.as_ref().is_some_and(|w| !w.current)
            || !Arc::ptr_eq(&edit.record, &self.default_provider)
            || self.server() != edit.destination.as_ref()
        {
            return;
        }
        let (ticket, _) = self.begin("Updating the default provider…", false);
        run(ctx, id, ticket, move |_| {
            let saved = match edit.record.as_ref() {
                None => Saved {
                    record: Some(Startup::load()?),
                    status: "Default provider reloaded. This tab is unchanged.".into(),
                },
                Some(expected) => match expected.save(edit.destination.as_ref()) {
                    Ok(record) => Saved {
                        record: Some(record),
                        status: "New analysis tabs will use this provider.".into(),
                    },
                    Err(error) => Saved {
                        record: Startup::load().ok(),
                        status: format!("{error:#}"),
                    },
                },
            };
            Ok(Outcome::Startup(saved))
        });
    }

    pub(super) fn finish_startup(&mut self, saved: Saved) {
        self.default_provider = Arc::new(saved.record);
        self.status = Some(saved.status);
    }

    pub(super) fn startup_control(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> KeyedView {
        let destination = self.server().cloned();
        let record = self.default_provider.clone();
        let current = self.web_model.as_ref().is_none_or(|w| w.current);
        if current
            && record
                .as_ref()
                .as_ref()
                .is_some_and(|s| s.matches(destination.as_ref()))
        {
            return line("provider-default", "Default for new analyses");
        }
        let label = if record.is_some() {
            "Make default for new analyses"
        } else {
            "Reload default provider"
        };
        KeyedView::new(
            "save-provider",
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(idle && current)
                .on_click(ctx.callback(move |_| {
                    message(Action::Startup(
                        id,
                        Edit {
                            record: record.clone(),
                            destination: destination.clone(),
                        },
                    ))
                }))
                .content(label)
                .tooltip_with(title_tools::below(
                    "New tabs use the provider’s saved model. This tab stays as it is.",
                )),
        )
    }

    pub(super) fn choose_provider_view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let idle = self.pending.is_none();
        let mut fields = vec![KeyedView::new(
            "title",
            TextBlock::new()
                .font_size(22.0)
                .text("Choose an analysis provider"),
        )];
        if let Some(status) = &self.status {
            fields.push(line("status", status));
        }
        if !self.direct_fields(id, ctx, idle, &mut fields) {
            fields.push(line("note", "The saved default is unavailable. Choose a provider for this tab. To change the default, use Model settings."));
            let button = panel_button(id, ctx);
            fields.push(KeyedView::new(
                "choose",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button("Use OpenRouter", idle, Action::UseRouter),
                        self.openai_button(id, ctx, idle),
                        button("Use Open WebUI", idle, |id| {
                            Action::WebUi(id, webui::Action::ChooseProvider)
                        }),
                    )),
            ));
            if self.can_return_to_local_checks() {
                let sequence = self.sequence;
                fields.push(KeyedView::new(
                    "local-checks",
                    Button::new()
                        .on_click(ctx.callback(move |_| message(Action::Detach(id, sequence))))
                        .content("Back to SSH scratchpad")
                        .tooltip_with(title_tools::below(
                            "Remove the attached copy and keep the local results",
                        )),
                ));
            }
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .margin(16.0)
                .spacing(12.0)
                .max_width(720.0)
                .keyed_children(fields),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_first_does_not_close_the_library_or_lose_the_capture_warning() {
        let mut page = PageState::default();
        page.library = library::Panel::Opening;
        page.status = Some("capture warning".into());
        page.initialize_provider(Loaded {
            record: None,
            selected: Ok(Some(Profile {
                server: serde_json::from_value(serde_json::json!({
                    "name": "Lab", "address": "https://example.org/", "revision": 7
                }))
                .unwrap(),
                preferred: Some("test-model".into()),
            })),
        });
        assert!(matches!(page.library, library::Panel::Opening));
        assert_eq!(page.status.as_deref(), Some("capture warning"));
        assert_eq!(page.selected_model(), "test-model");
        assert!(page.can_submit());
    }

    #[test]
    fn unresolved_drafts_stay_blocked_even_when_a_router_key_is_available() {
        let mut page = PageState::default();
        page.saved_key = true;
        page.prefs.model = "old/model".into();
        page.initialize_provider(Loaded {
            record: None,
            selected: Err("unavailable".into()),
        });
        assert!(!page.can_submit());
        let saved = provider::Destination::capture(&page);
        page.needs_provider = false;
        assert!(page.can_submit());
        saved.restore(&mut page);
        assert!(page.show_settings && page.needs_provider && !page.can_submit());
    }
}
