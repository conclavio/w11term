//! Local catalog ordering. Rates are published base rates, never usage amounts.
use super::*;
#[cfg(test)]
use openrouter::ModelFacts;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Best,
    Input,
    Output,
    Context,
    Sample {
        input: u32,
        output: u32,
        direct: bool,
    },
}

pub(super) fn digits(tokens: u64) -> String {
    let mut digits = tokens.to_string();
    for pos in (1..digits.len()).rev().skip(2).step_by(3) {
        digits.insert(pos, ',');
    }
    digits
}

impl Order {
    fn label(self) -> &'static str {
        match self {
            Self::Best => "Best match",
            Self::Input => "Lowest input rate",
            Self::Output => "Lowest output rate",
            Self::Context => "Largest context",
            Self::Sample { .. } => "Cost at last usage",
        }
    }

    fn value(self, model: &Model) -> Option<u64> {
        let facts = model.facts;
        match self {
            Self::Best => Some(0),
            Self::Input => facts.input_per_million_nanos,
            Self::Output => facts.output_per_million_nanos,
            Self::Context => facts.context_tokens,
            Self::Sample {
                input,
                output,
                direct: true,
            } => Model::openai_sample_cost(&model.id, input, output),
            Self::Sample {
                input,
                output,
                direct: false,
            } => sample::cost(facts, input, output),
        }
    }

    pub(in crate::app::openrouter_assistance) fn available(self, catalog: &[Model]) -> bool {
        catalog.iter().any(|m| self.value(m).is_some())
    }

    pub(in crate::app::openrouter_assistance) fn key(self, model: &Model) -> (bool, u64) {
        match self.value(model) {
            None => (true, 0),
            Some(n) if self == Self::Context => (false, u64::MAX - n),
            Some(n) => (false, n),
        }
    }

    pub(in crate::app::openrouter_assistance) fn row(self, model: &Model) -> String {
        let label = if model.name.is_empty() {
            model.id.clone()
        } else {
            format!("{} · {}", model.name, model.id)
        };
        let value = match (self, self.value(model)) {
            (Self::Best, _) => return label,
            (Self::Context, Some(n)) => format!("{} tokens", digits(n)),
            (Self::Context, None) => "Context unknown".into(),
            (Self::Sample { .. }, Some(n)) => billing::usd(n),
            (Self::Sample { .. }, None) => "No estimate".into(),
            (_, Some(n)) => format!("{}/1M", billing::usd(n)),
            (_, None) => "Rate unknown".into(),
        };
        format!("{value} · {label}")
    }
}

impl ModelPicker {
    pub(super) fn order_control(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        owner: Option<Arc<()>>,
        server: Option<openrouter::webui::Server>,
        idle: bool,
        sample: Option<Order>,
    ) -> View {
        let catalog = self.catalog.clone();
        let choices: Vec<_> = [Order::Best, Order::Input, Order::Output, Order::Context]
            .into_iter()
            .chain(sample)
            .filter(|order| order.available(&catalog))
            .collect();
        if choices.len() < 2 {
            return View::empty();
        }
        let direct = server.is_some();
        ComboBox::new()
            .grid_column(1)
            .automation_name(if direct { "Sort OpenAI models" } else { "Sort OpenRouter models" })
            .items_source(choices.iter().map(|o| o.label()).collect::<Vec<_>>())
            .selected_index(choices.iter().position(|&o| o == self.order))
            .is_enabled(idle)
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index.and_then(|i| choices.get(i)).map_or(Message::ControlIdle, |&order| {
                    message(Action::Catalog(id, owner.clone(), server.clone(), Change::Order(catalog.clone(), order)))
                })
            }))
            .tooltip_with(title_tools::below(if direct && sample.is_some() {
                "Cost at last usage uses standard uncached OpenAI text rates, including any long-context adjustment. Unknown prices sort last."
            } else if direct {
                "Local OpenAI standard text rates in USD per million tokens. Long-context rates can be higher."
            } else if sample.is_some() {
                "Rates are USD per million tokens. Cost at last usage includes one request fee. Incomplete prices, conditional rates and insufficient context are marked No estimate."
            } else {
                "Rates are USD per million tokens. Request fees and conditional rates can change the final cost."
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<Model> {
        [
            ("unknown", None, None, None),
            ("paid", Some(12), Some(42), Some(1_000_000)),
            ("free-input", Some(0), Some(50), Some(128_000)),
            ("small", Some(12), Some(1), Some(64_000)),
        ]
        .map(|(name, input, output, context_tokens)| Model {
            id: format!("lab/{name}"),
            name: String::new(),
            facts: ModelFacts {
                input_per_million_nanos: input,
                output_per_million_nanos: output,
                context_tokens,
                ..Default::default()
            },
        })
        .into()
    }

    #[test]
    fn order_combines_with_context_and_fuzzy_filters_and_preserves_manual_selection() {
        let mut page = PageState::default();
        page.prefs.model = "lab/manual".into();
        page.model_picker = Some(ModelPicker::from_catalog(fixture()));
        let picker = page.model_picker.as_ref().unwrap();
        let original = picker.ids.clone();
        let catalog = picker.catalog.clone();
        let set_order = |p: &mut PageState, o| {
            p.catalog_change(None, Change::Order(catalog.clone(), o));
            p.model_picker.as_ref().unwrap().ids.clone()
        };
        assert_eq!(
            &*set_order(&mut page, Order::Input),
            ["lab/free-input", "lab/paid", "lab/small", "lab/unknown"]
        );
        page.catalog_change(None, Change::Pick(original.clone(), 0));
        assert_eq!(page.prefs.model, "lab/manual");
        assert_eq!(
            &*set_order(&mut page, Order::Output),
            ["lab/small", "lab/paid", "lab/free-input", "lab/unknown"]
        );
        assert_eq!(
            &*set_order(&mut page, Order::Context),
            ["lab/paid", "lab/free-input", "lab/small", "lab/unknown"]
        );
        assert_eq!(set_order(&mut page, Order::Best), original);
        page.catalog_change(None, Change::Minimum(catalog.clone(), 2));
        page.catalog_change(None, Change::Filter("^lab !small".into()));
        assert_eq!(
            &*set_order(&mut page, Order::Input),
            ["lab/free-input", "lab/paid"]
        );
        page.model_picker = Some(ModelPicker::from_catalog(fixture()));
        assert_eq!(set_order(&mut page, Order::Input), original);
    }

    #[test]
    fn rows_show_the_relevant_unit_and_never_infer_a_missing_price() {
        let models = fixture();
        assert_eq!(Order::Input.row(&models[0]), "Rate unknown · lab/unknown");
        assert_eq!(Order::Input.row(&models[2]), "$0.00/1M · lab/free-input");
        assert_eq!(Order::Output.row(&models[1]), "$0.000000042/1M · lab/paid");
        assert_eq!(
            Order::Context.row(&models[1]),
            "1,000,000 tokens · lab/paid"
        );
        assert_eq!(Order::Best.row(&models[0]), "lab/unknown");
        assert!(!Order::Input.available(&models[..1]));
    }
}
