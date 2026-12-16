//! Optional hints from the OpenRouter model list. Never use these as charges.
use super::cost;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::value::RawValue;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
    pub context_tokens: Option<u64>,
    pub input_per_million_nanos: Option<u64>,
    pub output_per_million_nanos: Option<u64>,
    pub request_nanos: Option<u64>,
    pub conditional: bool,
}

// Read each optional field independently. Incomplete metadata should not
// remove a usable model or imply that a missing price is zero.
#[derive(Deserialize, Default)]
struct Pricing<'a> {
    #[serde(borrow)]
    prompt: Option<&'a RawValue>,
    #[serde(borrow)]
    completion: Option<&'a RawValue>,
    #[serde(borrow)]
    request: Option<&'a RawValue>,
    #[serde(borrow)]
    overrides: Option<&'a RawValue>,
}

fn price(value: Option<&RawValue>, scale: u8) -> Option<u64> {
    // Each price is a string containing a decimal. Validate its JSON number
    // syntax before the shared parser indexes digits, without converting to f64.
    let decimal: String = serde_json::from_str(value?.get()).ok()?;
    if decimal.len() > 64 || decimal.trim() != decimal {
        return None;
    }
    cost::nanos(serde_json::from_str(&decimal).ok()?, scale)
}

impl ModelFacts {
    /// Price only the reviewed output allowance at the catalog base rate.
    /// An input, even a short one, also needs room in the context window.
    pub fn output_at_limit(self, limit: super::ReplyLimit) -> Option<u64> {
        if self.conditional || self.context_tokens.is_some_and(|n| n <= u64::from(limit.0)) {
            return None;
        }
        let scaled = u128::from(limit.0) * u128::from(self.output_per_million_nanos?);
        let nanos = u64::try_from((scaled + 500_000) / 1_000_000).ok()?;
        (nanos > 0 || scaled == 0).then_some(nanos)
    }

    pub(super) fn parse(context: Option<&RawValue>, pricing: Option<&RawValue>) -> Self {
        let rates: Pricing<'_> = pricing
            .and_then(|raw| serde_json::from_str(raw.get()).ok())
            .unwrap_or_default();
        Self {
            context_tokens: context
                .and_then(|raw| serde_json::from_str::<u64>(raw.get()).ok())
                .filter(|&n| n > 0),
            input_per_million_nanos: price(rates.prompt, 6),
            output_per_million_nanos: price(rates.completion, 6),
            request_nanos: price(rates.request, 0),
            conditional: rates.overrides.is_some_and(|raw| {
                serde_json::from_str::<Vec<IgnoredAny>>(raw.get()).is_ok_and(|v| !v.is_empty())
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::parse_catalog;
    use serde_json::json;

    #[test]
    fn output_scenario_excludes_fees_and_omits_unusable_or_ambiguous_prices() {
        use crate::openrouter::ReplyLimit;
        let mut facts = ModelFacts {
            request_nanos: Some(1_000_000),
            ..Default::default()
        };
        let limit = ReplyLimit::default();
        assert_eq!(facts.output_at_limit(limit), None);
        facts.output_per_million_nanos = Some(10_000_000_000);
        assert_eq!(facts.output_at_limit(limit), Some(40_960_000));
        assert_eq!(
            facts.output_at_limit(ReplyLimit::CHOICES[2]),
            Some(163_840_000)
        );
        facts.conditional = true;
        assert_eq!(facts.output_at_limit(limit), None);
        facts.conditional = false;
        facts.context_tokens = Some(4096);
        assert_eq!(facts.output_at_limit(limit), None);
        facts.context_tokens = Some(32_768);
        for (rate, result) in [(0, Some(0)), (1, None), (123, Some(1))] {
            facts.output_per_million_nanos = Some(rate);
            assert_eq!(facts.output_at_limit(limit), result);
        }
    }

    #[test]
    fn catalog_keeps_base_rates_and_context_with_the_first_eligible_model() {
        let bytes = br#"{"data":[
            {"id":"z/model","name":"Image","context_length":9,
             "architecture":{"input_modalities":["text"],"output_modalities":["image"]}},
            {"id":"z/model","name":"Text","context_length":1048576,
             "pricing":{"prompt":"0.0000025","completion":"1.25E-5","request":"0.001",
                        "overrides":[{"min_prompt_tokens":200000,"prompt":"0.000005"}]}},
            {"id":"a/model","name":"Free","pricing":{"prompt":"0","completion":"0","overrides":[]}},
            {"id":"z/model","name":"Duplicate","pricing":{"prompt":"0"}}
        ]}"#;
        let rows = parse_catalog(bytes, "z/model").unwrap().models;
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].facts,
            ModelFacts {
                input_per_million_nanos: Some(0),
                output_per_million_nanos: Some(0),
                ..Default::default()
            }
        );
        assert_eq!(rows[1].name, "Text");
        assert_eq!(
            rows[1].facts,
            ModelFacts {
                context_tokens: Some(1_048_576),
                input_per_million_nanos: Some(2_500_000_000),
                output_per_million_nanos: Some(12_500_000_000),
                request_nanos: Some(1_000_000),
                conditional: true,
            }
        );
    }

    #[test]
    fn bad_hints_are_unknown_and_never_erase_sibling_fields() {
        for malformed in [
            json!(-1),
            json!("0é3"),
            json!("0."),
            json!("01"),
            json!("0 1"),
            json!("-1"),
            json!("1e99"),
            json!("1e-19"),
            json!({}),
            json!(null),
        ] {
            let bytes = serde_json::to_vec(&json!({"data":[
                {"id":"a/model","name":"A","context_length":0,
                 "pricing":{"prompt":malformed,"completion":"2.5e-10","request":"2.5e-10","overrides":false}},
                {"id":"b/model","name":"B","context_length":32768,"pricing":malformed},
                {"id":"c/model","name":"C","context_length":malformed}
            ]})).unwrap();
            let rows = parse_catalog(&bytes, "").unwrap().models;
            assert_eq!(
                rows[0].facts,
                ModelFacts {
                    output_per_million_nanos: Some(250_000),
                    ..Default::default()
                }
            );
            assert_eq!(
                rows[1].facts,
                ModelFacts {
                    context_tokens: Some(32768),
                    ..Default::default()
                }
            );
            assert_eq!(rows[2].facts, ModelFacts::default());
        }
    }
}
