//! Shared catalog controls. Filters and selections stay local to the editor
//! that raised the event, even when a cached list is reused.
use super::*;
mod order;
mod sample;
pub use order::Order;

pub enum Change {
    Refresh,
    Filter(String),
    Minimum(Arc<[Model]>, usize),
    Order(Arc<[Model]>, Order),
    Pick(Arc<[String]>, usize),
}

const CONTEXTS: [(u64, &str); 6] = [
    (0, "Any context"),
    (64_000, "64K+ tokens"),
    (128_000, "128K+ tokens"),
    (256_000, "256K+ tokens"),
    (512_000, "512K+ tokens"),
    (1_000_000, "1M+ tokens"),
];

impl ModelPicker {
    /// Share the new catalog, never another editor's search or selection.
    pub(super) fn refresh(slot: &mut Option<Self>, catalog: Arc<[Model]>) {
        let Some(picker) = slot else {
            *slot = Some(Self::from_catalog(catalog));
            return;
        };
        picker.catalog = catalog;
        if !picker.has_context_sizes() {
            picker.minimum_context = 0;
        }
        if !picker.order.available(&picker.catalog) {
            picker.order = Order::Best;
        }
        // Rebuild the row identities even if the same IDs are still visible.
        picker.filter(picker.filter.clone());
    }

    pub(super) fn has_context_sizes(&self) -> bool {
        self.catalog
            .iter()
            .any(|m| m.facts.context_tokens.is_some())
    }
}

fn description(facts: openrouter::ModelFacts) -> Option<String> {
    use billing::usd;
    let mut items = Vec::new();
    if let Some(tokens) = facts.context_tokens {
        items.push(format!("{} context tokens", order::digits(tokens)));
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

pub(super) struct WorkloadEstimate {
    pub(super) nanos: u64,
    input: u32,
    output: u32,
    direct: bool,
}

impl PageState {
    fn original_workload(&self) -> Option<Order> {
        self.opinion.as_ref()?;
        let direct = match &self.web_model {
            None => false,
            Some(active) if active.current && active.server.has_openai_pricing() => true,
            Some(_) => return None,
        };
        sample::from_reply(self.turns.last()?.reply.usage.as_ref()?, direct)
    }

    /// Use the same measured workload for the price label and the reminder.
    /// A projection never becomes a recorded charge.
    pub(super) fn workload_estimate(&self, review: &Review) -> Option<WorkloadEstimate> {
        if review.web_server() != self.server() {
            return None;
        }
        let Order::Sample {
            input,
            output,
            direct,
        } = self.original_workload()?
        else {
            return None;
        };
        let id = review.model();
        let nanos = if direct {
            Model::openai_sample_cost(id, input, output)?
        } else {
            sample::cost(self.catalog_facts(id)?, input, output)?
        };
        Some(WorkloadEstimate {
            nanos,
            input,
            output,
            direct,
        })
    }

    /// Compare the reviewed choice even if the list is filtered or a direct
    /// model was typed by hand.
    pub(super) fn reviewed_model_description(&self, review: &Review) -> Option<String> {
        if review.web_server() != self.server() {
            return None;
        }
        let mut text = self.catalog_description(review.model())?;
        if let Some(estimate) = self.workload_estimate(review) {
            let basis = if estimate.direct {
                "uncached"
            } else {
                "uncached, includes one request fee"
            };
            text.push_str(&format!(
                " · Estimated {} at previous usage ({} input, {} output, {basis})",
                billing::usd(estimate.nanos),
                order::digits(estimate.input.into()),
                order::digits(estimate.output.into())
            ));
        }
        Some(text)
    }

    pub(super) fn catalog_description(&self, id: &str) -> Option<String> {
        if let Some(active) = &self.web_model {
            if !active.current {
                return None;
            }
            let rates = active.server.openai_rates(id.trim())?;
            return Some(format!(
                "OpenAI standard rates · {} input / {} output per 1M tokens{}",
                billing::usd(rates.input_per_million_nanos?),
                billing::usd(rates.output_per_million_nanos?),
                if rates.conditional {
                    " · Higher rates for long context"
                } else {
                    ""
                }
            ));
        }
        description(self.catalog_facts(id)?)
    }

    pub(super) fn catalog_facts(&self, id: &str) -> Option<openrouter::ModelFacts> {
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
        Some(model.facts)
    }

    /// Only a refresh for the active editor returns a model to fetch around.
    pub(super) fn catalog_change(
        &mut self,
        owner: Option<Arc<()>>,
        change: Change,
    ) -> Option<String> {
        if let Change::Order(_, order @ Order::Sample { .. }) = &change
            && Some(*order) != self.original_workload()
        {
            return None;
        }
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
            Change::Minimum(catalog, index) => {
                let picker = picker.as_mut()?;
                let &(minimum, _) = CONTEXTS.get(index)?;
                if Arc::ptr_eq(&picker.catalog, &catalog)
                    && picker.minimum_context != minimum
                    && picker.has_context_sizes()
                {
                    picker.minimum_context = minimum;
                    picker.filter(picker.filter.clone());
                }
            }
            Change::Order(catalog, order) => {
                let picker = picker.as_mut()?;
                if Arc::ptr_eq(&picker.catalog, &catalog)
                    && order != picker.order
                    && order.available(&catalog)
                {
                    picker.order = order;
                    picker.filter(picker.filter.clone());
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
        let Some(picker) = picker else {
            if self.review.is_none()
                && let Some(description) = self.catalog_description(model)
            {
                fields.push(line("model-facts", description));
            }
            return;
        };
        let filter_owner = owner.clone();
        let minimum = if !web && picker.has_context_sizes() {
            let owner = owner.clone();
            let catalog = picker.catalog.clone();
            ComboBox::new()
                .grid_column(1)
                .automation_name("Minimum model context")
                .items_source(CONTEXTS.map(|(_, label)| label))
                .selected_index(CONTEXTS.iter().position(|&(minimum, _)| minimum == picker.minimum_context))
                .is_enabled(idle)
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        message(Action::Catalog(id, owner.clone(), None, Change::Minimum(catalog.clone(), index)))
                    })
                }))
                .tooltip_with(title_tools::below("Minimum advertised context in tokens. This filters the list without changing the selected model."))
        } else {
            View::empty()
        };
        fields.push(KeyedView::new(
            "model-search",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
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
                    minimum,
                    TextBlock::new()
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text(format!(
                            "{} of {} models",
                            picker.ids.len(),
                            picker.catalog.len()
                        )),
                )),
        ));
        let ids = picker.ids.clone();
        let order = picker.order_control(
            id,
            ctx,
            owner.clone(),
            server.clone(),
            idle,
            self.original_workload(),
        );
        // Cloning the configured control shares the reactor's source strings.
        let list = picker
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
            }));
        fields.push(KeyedView::new(
            "model-catalog",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::STAR, GridLength::Auto])
                .children((list, order)),
        ));
        if let Order::Sample {
            input,
            output,
            direct,
        } = picker.order
        {
            let basis = if direct {
                "Uncached OpenAI text rates with applicable long-context pricing. Check model limits separately."
            } else {
                "Base rates plus one request fee."
            };
            fields.push(line(
                "cost-sample",
                format!(
                    "At the original {} input and {} output tokens · {basis} Actual token counts, caching and charges can differ.",
                    order::digits(input.into()), order::digits(output.into())
                ),
            ));
        }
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

    fn receive_models(page: &mut PageState, models: Vec<Model>) {
        let (ticket, _) = page.begin("Loading catalog", true);
        page.finish(
            ticket,
            Ok(Outcome::Models(ModelCatalog {
                models,
                shortened: false,
            })),
        );
    }

    #[test]
    fn direct_sorting_uses_only_known_rates_for_the_resolved_openai_api() {
        let mut page = PageState::default();
        let catalog = || {
            ["unlisted", "gpt-4.1", "gpt-5.4-mini", "gpt-5.4"]
                .map(|id| Model {
                    id: id.into(),
                    name: String::new(),
                    // Ignore price claims in the account catalog.
                    facts: openrouter::ModelFacts {
                        input_per_million_nanos: Some(0),
                        ..Default::default()
                    },
                })
                .to_vec()
        };
        let server = |address: &str, direct: bool| -> openrouter::webui::Server {
            serde_json::from_value(serde_json::json!({
                "address": address, "name":"account", "revision":1, "is_openai":direct
            }))
            .unwrap()
        };
        page.use_server(server("https://api.openai.com/v1/", true).into());
        page.set_model("gpt-4.1".into());
        assert_eq!(
            page.catalog_description(" gpt-4.1 ").as_deref(),
            Some("OpenAI standard rates · $2.00 input / $8.00 output per 1M tokens")
        );
        assert!(
            page.catalog_description("gpt-5.4")
                .unwrap()
                .contains("Higher rates")
        );
        assert!(page.catalog_description("gpt-4.1-extra").is_none());
        receive_models(&mut page, catalog());
        let picker = page.selected_picker().as_ref().unwrap();
        let old = picker.ids.clone();
        let rates = picker.catalog.clone();
        page.catalog_change(None, Change::Order(rates.clone(), Order::Output));
        assert_eq!(
            &*page.selected_picker().as_ref().unwrap().ids,
            ["gpt-5.4-mini", "gpt-4.1", "gpt-5.4", "unlisted"]
        );
        page.catalog_change(None, Change::Pick(old, 0));
        assert_eq!(page.selected_model(), "gpt-4.1");
        page.catalog_change(None, Change::Filter("gpt".into()));
        receive_models(&mut page, catalog());
        let picker = page.selected_picker().as_ref().unwrap();
        assert_eq!(&*picker.ids, ["gpt-5.4-mini", "gpt-4.1", "gpt-5.4"]);
        for (address, direct) in [
            ("https://api.openai.com/v1/", false),
            ("https://api.openai.com/v1", true),
            ("https://api.openai.com:8443/v1/", true),
            ("https://example.org/v1/", true),
        ] {
            page.use_server(server(address, direct).into());
            receive_models(&mut page, catalog());
            page.catalog_change(None, Change::Order(rates.clone(), Order::Input));
            let picker = page.selected_picker().as_ref().unwrap();
            assert!(!Order::Input.available(&picker.catalog));
            assert!(picker.order == Order::Best);
            assert!(page.catalog_description("gpt-4.1").is_none());
        }
    }

    #[test]
    fn direct_second_opinion_ranks_only_the_current_providers_measured_workload() {
        use openrouter::{Usage, ledger::Provider};
        let mut page = PageState::default();
        let server: openrouter::webui::Server = serde_json::from_value(serde_json::json!({
            "address":"https://api.openai.com/v1/", "name":"account", "revision":1, "is_openai":true
        }))
        .unwrap();
        page.use_server(server.into());
        page.set_model("gpt-4.1".into());
        page.evidence = "test evidence".into();
        let usage = Usage {
            provider: Some(Provider::OpenAI),
            prompt_tokens: Some(50_000),
            completion_tokens: Some(100),
            ..Default::default()
        };
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "first".into(),
                model: None,
                truncated: false,
                usage: Some(usage.clone()),
            },
            formatted: Default::default(),
        });
        let catalog = || {
            ["unknown", "gpt-4.1", "gpt-5.4-mini"]
                .map(|id| Model {
                    id: id.into(),
                    name: String::new(),
                    facts: Default::default(),
                })
                .to_vec()
        };
        assert!(page.original_workload().is_none());
        page.opinion_action(opinion::Action::Open(page.sequence, 1));
        let ticket = page.opinion.as_ref().unwrap().ticket.clone();
        page.opinion_action(opinion::Action::Review(ticket));
        let review = page.review.as_ref().unwrap();
        assert_eq!(page.workload_estimate(review).unwrap().nanos, 100_800_000);
        assert!(
            page.reviewed_model_description(review).unwrap().ends_with(
                "Estimated $0.1008 at previous usage (50,000 input, 100 output, uncached)"
            )
        );
        receive_models(&mut page, catalog());
        let panel = page.opinion.as_ref().unwrap();
        let owner = Some(panel.ticket.clone());
        let rates = panel.picker.as_ref().unwrap().catalog.clone();
        let order = page.original_workload().unwrap();
        page.catalog_change(
            owner.clone(),
            Change::Order(
                rates.clone(),
                Order::Sample {
                    input: 999,
                    output: 100,
                    direct: true,
                },
            ),
        );
        assert!(
            page.opinion
                .as_ref()
                .unwrap()
                .picker
                .as_ref()
                .unwrap()
                .order
                == Order::Best
        );
        page.catalog_change(owner, Change::Order(rates, order));
        receive_models(&mut page, catalog());
        let picker = page.opinion.as_ref().unwrap().picker.as_ref().unwrap();
        assert_eq!(&*picker.ids, ["gpt-5.4-mini", "gpt-4.1", "unknown"]);
        assert!(page.selected_picker().as_ref().unwrap().order == Order::Best);
        assert_eq!(page.turns[0].reply.usage.as_ref(), Some(&usage));
        page.web_model.as_mut().unwrap().current = false;
        assert!(page.original_workload().is_none());
        let active = page.web_model.as_mut().unwrap();
        active.current = true;
        active.server.address = "https://example.org/v1/".into();
        assert!(page.original_workload().is_none());
        assert!(
            page.reviewed_model_description(page.review.as_ref().unwrap())
                .is_none()
        );
    }

    #[test]
    fn refresh_reapplies_supported_controls_and_ignores_old_rows_and_metadata() {
        let mut page = PageState::default();
        page.prefs.model = "my/manual".into();
        let rows = ["lab/a", "lab/b", "other/a"].map(|id| Model {
            id: id.into(),
            name: String::new(),
            facts: openrouter::ModelFacts {
                context_tokens: Some(128_000),
                input_per_million_nanos: Some(1),
                ..Default::default()
            },
        });
        receive_models(&mut page, rows.to_vec());
        let original = page.model_picker.as_ref().unwrap().catalog.clone();
        page.catalog_change(None, Change::Filter("^lab".into()));
        page.catalog_change(None, Change::Minimum(original.clone(), 2));
        page.catalog_change(None, Change::Order(original.clone(), Order::Input));
        let old_ids = page.model_picker.as_ref().unwrap().ids.clone();
        let mut changed = rows.to_vec();
        changed[1].facts.input_per_million_nanos = Some(0);
        receive_models(&mut page, changed);
        page.catalog_change(None, Change::Pick(old_ids, 0));
        page.catalog_change(None, Change::Order(original.clone(), Order::Best));
        page.catalog_change(None, Change::Minimum(original, 0));
        let picker = page.model_picker.as_ref().unwrap();
        assert_eq!(picker.minimum_context, 128_000);
        assert_eq!(&*picker.ids, ["lab/b", "lab/a"]);
        assert_eq!(page.prefs.model, "my/manual");
        let mut missing = rows.to_vec();
        for row in &mut missing {
            row.facts = Default::default();
        }
        receive_models(&mut page, missing);
        let picker = page.model_picker.as_ref().unwrap();
        assert_eq!(picker.minimum_context, 0);
        assert!(picker.order == Order::Best);
        assert_eq!(picker.filter, "^lab");
        assert_eq!(&*picker.ids, ["lab/a", "lab/b"]);
    }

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
    fn context_floor_combines_with_search_and_never_switches_the_selected_model() {
        let mut page = PageState::default();
        page.prefs.model = "lab/unknown".into();
        let catalog = [
            ("lab/unknown", None),
            ("lab/short", Some(999_999)),
            ("lab/long", Some(1_000_000)),
            ("other/long", Some(1_048_576)),
        ]
        .map(|(id, context_tokens)| Model {
            id: id.into(),
            name: String::new(),
            facts: openrouter::ModelFacts {
                context_tokens,
                ..Default::default()
            },
        });
        page.model_picker = Some(ModelPicker::from_catalog(catalog.clone()));
        let original = page.model_picker.as_ref().unwrap();
        let stale = original.ids.clone();
        let models = original.catalog.clone();
        page.catalog_change(None, Change::Minimum(models.clone(), 5));
        page.catalog_change(None, Change::Pick(stale, 1));
        assert_eq!(page.prefs.model, "lab/unknown");
        assert_eq!(
            &*page.model_picker.as_ref().unwrap().ids,
            ["lab/long", "other/long"]
        );
        page.catalog_change(None, Change::Filter("^lab !short".into()));
        assert_eq!(&*page.model_picker.as_ref().unwrap().ids, ["lab/long"]);
        page.catalog_change(None, Change::Minimum(models.clone(), 0));
        assert_eq!(
            &*page.model_picker.as_ref().unwrap().ids,
            ["lab/unknown", "lab/long"]
        );
        page.model_picker = Some(ModelPicker::from_catalog(catalog));
        page.catalog_change(None, Change::Minimum(models, 5));
        assert_eq!(page.model_picker.as_ref().unwrap().ids.len(), 4);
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
        page.model_picker = Some(ModelPicker::from_catalog(models.clone()));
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
        let catalog = page.model_picker.as_ref().unwrap().catalog.clone();
        page.catalog_change(owner.clone(), Change::Order(catalog, Order::Context));
        assert!(page.review.is_some());
        let panel = page.opinion.as_ref().unwrap();
        assert_eq!(panel.picker.as_ref().unwrap().ids[0], "other/name");
        assert!(page.model_picker.as_ref().unwrap().order == Order::Best);
        assert!(page.catalog_change(None, Change::Refresh).is_none());
        page.catalog_change(owner.clone(), Change::Filter("other".into()));
        receive_models(&mut page, models.to_vec());
        let panel = page.opinion.as_ref().unwrap().picker.as_ref().unwrap();
        let primary = page.model_picker.as_ref().unwrap();
        assert!(Arc::ptr_eq(&panel.catalog, &primary.catalog));
        assert!(panel.order == Order::Context && primary.order == Order::Best);
        assert_eq!(&*panel.ids, ["other/name"]);
        assert_eq!(&*primary.ids, ["first/name"]);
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
