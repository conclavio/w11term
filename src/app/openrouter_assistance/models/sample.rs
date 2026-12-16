//! Compare catalog entries against the original request's measured workload.
//! This scenario never reads or writes a charge.
use super::*;
use openrouter::{ModelFacts, Usage, ledger::Provider};

pub(super) fn from_reply(usage: &Usage, direct: bool) -> Option<Order> {
    let input = u32::try_from(usage.prompt_tokens?).ok()?;
    let output = u32::try_from(usage.completion_tokens?).ok()?;
    let total = u64::from(input) + u64::from(output);
    let expected = if direct {
        Provider::OpenAI
    } else {
        Provider::OpenRouter
    };
    (usage.provider == Some(expected) && total > 0 && usage.tokens() == Some(total)).then_some(
        Order::Sample {
            input,
            output,
            direct,
        },
    )
}

pub(super) fn cost(facts: ModelFacts, input: u32, output: u32) -> Option<u64> {
    if facts.conditional
        || facts
            .context_tokens
            .is_some_and(|n| n < u64::from(input) + u64::from(output))
    {
        return None;
    }
    // u32 counts times u64 rates and a u64 fee scaled by 1M fit in u128.
    // Round once, after combining both prices and the single request fee.
    let scaled = u128::from(input) * u128::from(facts.input_per_million_nanos?)
        + u128::from(output) * u128::from(facts.output_per_million_nanos?)
        + 1_000_000 * u128::from(facts.request_nanos?);
    let nanos = u64::try_from((scaled + 500_000) / 1_000_000).ok()?;
    (nanos > 0 || scaled == 0).then_some(nanos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(facts: ModelFacts) -> Model {
        Model {
            id: "test/a".into(),
            name: String::new(),
            facts,
        }
    }

    fn rates(input: u64, output: u64, fee: u64) -> ModelFacts {
        ModelFacts {
            input_per_million_nanos: Some(input),
            output_per_million_nanos: Some(output),
            request_nanos: Some(fee),
            ..Default::default()
        }
    }

    #[test]
    fn only_complete_consistent_openrouter_counts_supply_a_sample() {
        let mut usage = Usage {
            prompt_tokens: Some(50_000),
            completion_tokens: Some(100),
            cached_tokens: Some(20_000),
            reasoning_tokens: Some(75),
            provider: Some(Provider::OpenRouter),
            ..Default::default()
        };
        assert!(
            from_reply(&usage, false)
                == Some(Order::Sample {
                    input: 50_000,
                    output: 100,
                    direct: false
                })
        );
        usage.provider = Some(Provider::Compatible);
        assert!(from_reply(&usage, false).is_none());
        usage.provider = Some(Provider::OpenRouter);
        usage.total_tokens = Some(50_101);
        assert!(from_reply(&usage, false).is_none());
        usage.total_tokens = None;
        usage.prompt_tokens = None;
        assert!(from_reply(&usage, false).is_none());
        usage.prompt_tokens = Some(u64::MAX);
        assert!(from_reply(&usage, false).is_none());
        usage.prompt_tokens = Some(0);
        usage.completion_tokens = Some(0);
        assert!(from_reply(&usage, false).is_none());
    }

    #[test]
    fn ordering_depends_on_workload_and_includes_one_request_fee() {
        let a = rates(1_000_000_000, 10_000_000_000, 1_000_000);
        let b = rates(2_000_000_000, 3_000_000_000, 0);
        let log = Order::Sample {
            input: 50_000,
            output: 100,
            direct: false,
        };
        let essay = Order::Sample {
            input: 100,
            output: 50_000,
            direct: false,
        };
        assert!(log.key(&entry(a)) < log.key(&entry(b)));
        assert!(essay.key(&entry(b)) < essay.key(&entry(a)));
        assert_eq!(log.key(&entry(a)), (false, 52_000_000));
        assert_eq!(log.row(&entry(a)), "$0.052 · test/a");
        assert_eq!(cost(rates(300_000, 300_000, 0), 1, 1), Some(1));
        assert_eq!(cost(rates(1, 1, 0), 1, 1), None);
        assert_eq!(
            cost(rates(u64::MAX, u64::MAX, u64::MAX), u32::MAX, u32::MAX),
            None
        );
    }

    #[test]
    fn direct_comparison_uses_the_recorded_prompt_for_the_tier_but_never_assumes_a_cache_hit() {
        let mut usage = Usage {
            provider: Some(Provider::OpenAI),
            prompt_tokens: Some(272_000),
            cached_tokens: Some(100_000),
            completion_tokens: Some(100),
            ..Default::default()
        };
        let mut model = entry(rates(0, 0, 0));
        model.id = "gpt-5.4".into();
        assert!(from_reply(&usage, false).is_none());
        assert_eq!(
            from_reply(&usage, true).unwrap().key(&model),
            (false, 681_500_000)
        );
        usage.prompt_tokens = Some(272_001);
        let order = from_reply(&usage, true).unwrap();
        assert_eq!(order.key(&model), (false, 1_362_255_000));
        model.id = "gpt-5.4-other".into();
        assert_eq!(order.row(&model), "No estimate · gpt-5.4-other");
        usage.total_tokens = Some(40);
        assert!(from_reply(&usage, true).is_none());
        usage.total_tokens = None;
        usage.provider = Some(Provider::Compatible);
        assert!(from_reply(&usage, true).is_none());
    }

    #[test]
    fn incomplete_conditional_or_undersized_models_rank_after_explicit_zero() {
        let free = rates(0, 0, 0);
        let sample = Order::Sample {
            input: 100,
            output: 50,
            direct: false,
        };
        assert_eq!(sample.key(&entry(free)), (false, 0));
        for unavailable in [
            ModelFacts {
                request_nanos: None,
                ..free
            },
            ModelFacts {
                input_per_million_nanos: None,
                ..free
            },
            ModelFacts {
                output_per_million_nanos: None,
                ..free
            },
            ModelFacts {
                conditional: true,
                ..free
            },
            ModelFacts {
                context_tokens: Some(149),
                ..free
            },
        ] {
            assert_eq!(sample.key(&entry(unavailable)), (true, 0));
        }
    }
}
