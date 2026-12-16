//! Shared catalog controls. Filters and selections stay local to the editor
//! that raised the event, even when a cached list is reused.
use super::*;

pub enum Change {
    Refresh,
    Filter(String),
    Pick(Arc<[String]>, usize),
}

fn description(facts: openrouter::ModelFacts) -> Option<String> {
    use billing::usd;
    let mut items = Vec::new();
    if let Some(tokens) = facts.context_tokens {
        let mut digits = tokens.to_string();
        for pos in (1..digits.len()).rev().skip(2).step_by(3) {
            digits.insert(pos, ',');
        }
        items.push(format!("{digits} context tokens"));
    }
    let mut rates = Vec::new();
    if let Some(input) = facts.input_per_million_nanos {
        rates.push(format!("{} input", usd(input)));
    }
    if let Some(output) = facts.output_per_million_nanos {
        rates.push(format!("{} output", usd(output)));
    }
    if !rates.is_empty() {
        items.push(format!("{} per 1M tokens", rates.join(" / ")));
    }
    if let Some(request) = facts.request_nanos.filter(|&amount| amount > 0) {
        items.push(format!("{} per request", usd(request)));
    }
    if items.is_empty() {
        return None;
    }
    if facts.conditional && (!rates.is_empty() || facts.request_nanos.is_some_and(|n| n > 0)) {
        items.push("Rates vary by condition".into());
    }
    Some(format!("OpenRouter catalog · {}", items.join(" · ")))
}

impl PageState {
    pub(super) fn catalog_description(&self, id: &str) -> Option<String> {
        if self.web_model.is_some() {
            return None;
        }
        // Each editor owns its own catalog snapshot. A filtered list or
        // manually typed ID must never show another model's rates.
        let picker = match &self.opinion {
            Some(panel) => panel.picker.as_ref()?,
            None => self.model_picker.as_ref()?,
        };
        let model = picker.catalog.iter().find(|m| m.id == id.trim())?;
        description(model.facts)
    }

    /// Only a refresh for the active editor returns a model to fetch around.
    pub(super) fn catalog_change(
        &mut self,
        owner: Option<Arc<()>>,
        change: Change,
    ) -> Option<String> {
        let (picker, model) = match (&mut self.opinion, &owner) {
            (None, None) => match &mut self.web_model {
                Some(active) => (&mut active.picker, &active.model),
                None => (&mut self.model_picker, &self.prefs.model),
            },
            (Some(panel), Some(ticket))
                if panel.second.is_none() && Arc::ptr_eq(ticket, &panel.ticket) =>
            {
                (&mut panel.picker, &panel.model)
            }
            _ => return None,
        };
        match change {
            Change::Refresh => return Some(model.clone()),
            Change::Filter(query) => {
                if let Some(picker) = picker.as_mut().filter(|p| p.filter != query) {
                    picker.filter(query);
                }
            }
            Change::Pick(ids, index) => {
                let choice = picker.as_ref()?.choice(&ids, index)?;
                if let Some(ticket) = owner {
                    self.opinion_action(opinion::Action::Model(ticket, choice));
                } else {
                    self.set_model(choice);
                }
            }
        }
        None
    }

    pub(super) fn catalog_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let idle = self.pending.is_none() && self.loaded;
        let (owner, picker, model) = match &self.opinion {
            Some(panel) => (
                Some(panel.ticket.clone()),
                &panel.picker,
                panel.model.as_str(),
            ),
            None => (None, self.selected_picker(), self.selected_model()),
        };
        let refresh_owner = owner.clone();
        let server = self.server().cloned();
        let refresh_server = server.clone();
        let filter_server = server.clone();
        let web = server.is_some();
        let direct = self.is_direct();
        fields.push(KeyedView::new(
            "catalog",
            Button::new()
                .is_enabled(idle)
                .on_click(ctx.callback(move |_| {
                    message(Action::Catalog(
                        id,
                        refresh_owner.clone(),
                        refresh_server.clone(),
                        Change::Refresh,
                    ))
                }))
                .content(if direct {
                    "Refresh OpenAI models"
                } else if web {
                    "Refresh Open WebUI models"
                } else {
                    "Refresh model catalog"
                }),
        ));
        let Some(picker) = picker else { return };
        let filter_owner = owner.clone();
        fields.push(KeyedView::new(
            "model-search",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::STAR, GridLength::Auto])
                .children((
                    TextBox::new()
                        .automation_name(if direct {
                            "Filter OpenAI models"
                        } else if web {
                            "Filter Open WebUI models"
                        } else {
                            "Filter OpenRouter models"
                        })
                        .placeholder_text("Filter models by name or ID")
                        .text(&picker.filter)
                        .is_enabled(idle)
                        .on_text_changed(ctx.callback(move |query| {
                            message(Action::Catalog(
                                id,
                                filter_owner.clone(),
                                filter_server.clone(),
                                Change::Filter(query),
                            ))
                        })),
                    TextBlock::new()
                        .grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!(
                            "{} of {} models",
                            picker.ids.len(),
                            picker.catalog.len()
                        )),
                )),
        ));
        let ids = picker.ids.clone();
        fields.push(KeyedView::new(
            "model-catalog",
            // Cloning the configured control shares the reactor's source strings.
            picker
                .control
                .clone()
                .automation_name(if direct {
                    "OpenAI model catalog"
                } else if web {
                    "Open WebUI model catalog"
                } else {
                    "OpenRouter model catalog"
                })
                .selected_index(picker.index_of(model))
                .is_enabled(idle && !picker.ids.is_empty())
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::Catalog(
                            id,
                            owner.clone(),
                            server.clone(),
                            Change::Pick(ids.clone(), index),
                        ))
                    })
                })),
        ));
        if self.review.is_none()
            && let Some(description) = self.catalog_description(model)
        {
            fields.push(line("model-facts", description));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_facts_show_exact_context_and_distinguish_missing_rates_from_zero() {
        let mut facts = openrouter::ModelFacts::default();
        assert!(description(facts).is_none());
        facts.context_tokens = Some(1_048_576);
        facts.input_per_million_nanos = Some(0);
        facts.request_nanos = Some(0);
        assert_eq!(
            description(facts).as_deref(),
            Some("OpenRouter catalog · 1,048,576 context tokens · $0.00 input per 1M tokens")
        );
        facts.output_per_million_nanos = Some(120_000_000);
        facts.request_nanos = Some(1);
        facts.conditional = true;
        assert_eq!(
            description(facts).as_deref(),
            Some(
                "OpenRouter catalog · 1,048,576 context tokens · $0.00 input / $0.12 output per 1M tokens · $0.000000001 per request · Rates vary by condition"
            )
        );
    }

    #[test]
    fn comparison_uses_the_cached_catalog_with_its_own_filter_and_approval() {
        let mut page = PageState::default();
        page.saved_key = true;
        page.prefs.model = "first/name".into();
        page.evidence = "evidence".into();
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "first".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let models = ["first/name", "other/name"].map(|id| Model {
            id: id.into(),
            name: "Demo".into(),
            facts: openrouter::ModelFacts {
                context_tokens: Some(if id == "first/name" { 8192 } else { 262144 }),
                ..Default::default()
            },
        });
        page.model_picker = Some(ModelPicker::new(models.to_vec()));
        page.catalog_change(None, Change::Filter("first".into()));
        assert!(page.catalog_description("first").is_none());
        assert!(
            page.catalog_description(" first/name ")
                .unwrap()
                .contains("8,192 context tokens")
        );
        page.opinion_action(opinion::Action::Open(0, 1));
        let panel = page.opinion.as_ref().unwrap();
        let owner = Some(panel.ticket.clone());
        let ids = panel.picker.as_ref().unwrap().ids.clone();
        assert_eq!(ids.len(), 2);
        page.opinion_action(opinion::Action::Review(panel.ticket.clone()));
        assert!(page.review.is_some());
        assert!(page.catalog_change(None, Change::Refresh).is_none());
        page.catalog_change(owner.clone(), Change::Filter("other".into()));
        page.catalog_change(owner.clone(), Change::Pick(ids, 1));
        assert!(page.review.is_some());
        let ids = page
            .opinion
            .as_ref()
            .unwrap()
            .picker
            .as_ref()
            .unwrap()
            .ids
            .clone();
        assert_eq!(ids.len(), 1);
        page.catalog_change(owner.clone(), Change::Pick(ids.clone(), 0));
        assert!(page.review.is_none());
        assert_eq!(
            page.catalog_change(owner.clone(), Change::Refresh)
                .as_deref(),
            Some("other/name")
        );
        assert_eq!(page.prefs.model, "first/name");
        assert!(
            page.catalog_description("other/name")
                .unwrap()
                .contains("262,144 context tokens")
        );
        assert_eq!(page.model_picker.as_ref().unwrap().filter, "first");
        let close = page.opinion.as_ref().unwrap().ticket.clone();
        page.opinion_action(opinion::Action::Close(close));
        assert!(
            page.catalog_change(owner.clone(), Change::Refresh)
                .is_none()
        );
        page.catalog_change(owner, Change::Pick(ids, 0));
        assert_eq!(
            page.catalog_change(None, Change::Refresh).as_deref(),
            Some("first/name")
        );
    }
}
