//! Separate the effects of changing the reply count and changing the mean
//! price. Keep the calculation local to one fully priced provider at a time.
use super::{Provider, Totals};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AmountChange {
    pub negative: bool,
    pub nanos: u128,
}

impl AmountChange {
    fn between(before: u128, after: u128) -> Self {
        Self {
            negative: after < before,
            nanos: after.abs_diff(before),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpendChange {
    pub total: AmountChange,
    pub reply_count: AmountChange,
    pub average_cost: AmountChange,
}

impl Totals {
    fn complete_price(self, provider: Provider) -> Option<u128> {
        let (priced, amount) = match provider {
            Provider::OpenRouter => (self.priced_replies, self.cost_usd_nanos),
            Provider::OpenAI => (self.estimated_replies, self.estimated_usd_nanos),
            _ => return None,
        };
        (priced > 0 && priced == self.replies).then_some(u128::from(amount))
    }

    /// Effective nanodollars per million total tokens. The numerator and
    /// denominator must cover the same replies, including free replies.
    /// This blends the workload's input, output, cache effects and fees.
    pub fn per_million_tokens_nanos(self, provider: Provider) -> Option<u128> {
        if self.token_replies != self.replies {
            return None;
        }
        let amount = self.complete_price(provider)?;
        let tokens = u128::from(self.total_tokens);
        // Divide once for the whole period. A u64 price scaled by a million
        // fits u128, but even a valid result can exceed u64 for a small input.
        let rate = (amount * 1_000_000 + tokens / 2).checked_div(tokens)?;
        (rate != 0 || amount == 0).then_some(rate)
    }

    /// First change the number of replies at the previous average, then
    /// change the average at the new count. The two effects always add up.
    pub fn spend_change_from(self, previous: Self, provider: Provider) -> Option<SpendChange> {
        let before = previous.complete_price(provider)?;
        let after = self.complete_price(provider)?;
        // Round the intermediate total only once, half up. The product of
        // two u64 values plus half a u64 fits u128, but can exceed i128.
        let denominator = u128::from(previous.replies);
        let projected = (before * u128::from(self.replies) + denominator / 2) / denominator;
        Some(SpendChange {
            total: AmountChange::between(before, after),
            reply_count: AmountChange::between(before, projected),
            average_cost: AmountChange::between(projected, after),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn charged(replies: u64, cost_usd_nanos: u64) -> Totals {
        Totals {
            replies,
            priced_replies: replies,
            cost_usd_nanos,
            ..Default::default()
        }
    }

    #[test]
    fn effective_prices_weight_days_by_tokens_and_require_consistent_coverage() {
        let paid = Totals {
            token_replies: 1,
            total_tokens: 10_000,
            ..charged(1, 100_000_000)
        };
        let free = Totals {
            token_replies: 1,
            total_tokens: 90_000,
            ..charged(1, 0)
        };
        let combined = paid.add(free).unwrap();
        let rate = |t: Totals| t.per_million_tokens_nanos(Provider::OpenRouter);
        assert_eq!(rate(paid), Some(10_000_000_000));
        assert_eq!(rate(free), Some(0));
        assert_eq!(rate(combined), Some(1_000_000_000));
        assert_eq!(
            rate(Totals {
                token_replies: 1,
                ..combined
            }),
            None
        );
        assert_eq!(
            rate(Totals {
                priced_replies: 1,
                ..combined
            }),
            None
        );
        assert_eq!(
            rate(Totals {
                total_tokens: 0,
                ..free
            }),
            None
        );
        let estimate = Totals {
            replies: 1,
            estimated_replies: 1,
            estimated_usd_nanos: 1,
            token_replies: 1,
            total_tokens: 2_000_000,
            ..Default::default()
        };
        assert_eq!(estimate.per_million_tokens_nanos(Provider::OpenAI), Some(1));
        assert_eq!(rate(estimate), None);
        for provider in Provider::ALL {
            assert_eq!(
                paid.add(estimate)
                    .unwrap()
                    .per_million_tokens_nanos(provider),
                None
            );
        }
    }

    #[test]
    fn effective_price_preserves_large_amounts_and_never_displays_false_zero() {
        let rate = |amount, total_tokens| {
            Totals {
                token_replies: 1,
                total_tokens,
                ..charged(1, amount)
            }
            .per_million_tokens_nanos(Provider::OpenRouter)
        };
        assert_eq!(rate(1, 2_000_001), None);
        assert_eq!(rate(u64::MAX, 1), Some(u128::from(u64::MAX) * 1_000_000));
        assert_eq!(rate(u64::MAX, u64::MAX), Some(1_000_000));
    }

    #[test]
    fn separate_reply_volume_from_per_reply_cost_including_offsets_and_free_replies() {
        for (before, after, expected) in [
            (charged(2, 50), charged(4, 90), [40, 50, -10]),
            (charged(4, 100), charged(2, 100), [0, -50, 50]),
            (charged(2, 0), charged(4, 5), [5, 0, 5]),
            (charged(3, 1), charged(6, 3), [2, 1, 1]),
            (charged(2, 1), charged(1, 0), [-1, 0, -1]),
        ] {
            let change = after
                .spend_change_from(before, Provider::OpenRouter)
                .unwrap();
            let actual = [change.total, change.reply_count, change.average_cost].map(|c| {
                let n = i64::try_from(c.nanos).unwrap();
                if c.negative { -n } else { n }
            });
            assert_eq!(actual, expected);
            assert_eq!(actual[0], actual[1] + actual[2]);
        }
    }

    #[test]
    fn missing_or_mixed_prices_never_support_a_breakdown() {
        let complete = charged(2, 100);
        let estimate = Totals {
            replies: 1,
            estimated_replies: 1,
            estimated_usd_nanos: 100,
            ..Default::default()
        };
        assert!(
            estimate
                .spend_change_from(estimate, Provider::OpenAI)
                .is_some()
        );
        for missing in [
            Totals::default(),
            Totals {
                replies: 3,
                ..complete
            },
            estimate,
        ] {
            assert!(
                complete
                    .spend_change_from(missing, Provider::OpenRouter)
                    .is_none()
            );
            assert!(
                missing
                    .spend_change_from(complete, Provider::OpenRouter)
                    .is_none()
            );
        }
        for p in [Provider::WebUI, Provider::Compatible, Provider::OpenAI] {
            assert!(complete.spend_change_from(complete, p).is_none());
        }
    }

    #[test]
    fn opposing_changes_need_the_full_unsigned_width() {
        let change = charged(u64::MAX, 0)
            .spend_change_from(charged(1, u64::MAX), Provider::OpenRouter)
            .unwrap();
        assert!(change.average_cost.negative && !change.reply_count.negative);
        assert!(change.average_cost.nanos > i128::MAX as u128);
        assert_eq!(
            change.average_cost.nanos - change.reply_count.nanos,
            u128::from(u64::MAX)
        );
    }
}
