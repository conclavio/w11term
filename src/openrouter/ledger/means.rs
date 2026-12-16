//! Per-reply token counts for the current report, calculated from aggregate
//! counts so short days and long days get the correct weight.
use super::Totals;

/// Hundredths of one token. The scaled total of a valid u64 can exceed u64.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct TokenMean(u128);

impl TokenMean {
    fn new(count: u64, replies: u64) -> Option<Self> {
        let n = u128::from(replies);
        let value = (u128::from(count) * 100 + n / 2).checked_div(n)?;
        (count == 0 || value != 0).then_some(Self(value))
    }

    pub fn abs_diff(self, other: Self) -> Self {
        Self(self.0.abs_diff(other.0))
    }
}

impl std::fmt::Display for TokenMean {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{:02}", self.0 / 100, self.0 % 100)
    }
}

impl Totals {
    pub fn average_tokens(self) -> Option<TokenMean> {
        if self.token_replies != self.replies {
            return None;
        }
        TokenMean::new(self.total_tokens, self.replies)
    }

    pub fn average_input_tokens(self) -> Option<TokenMean> {
        if !self.has_token_breakdown() {
            return None;
        }
        TokenMean::new(self.prompt_tokens, self.replies)
    }

    pub fn average_output_tokens(self) -> Option<TokenMean> {
        if !self.has_token_breakdown() {
            return None;
        }
        TokenMean::new(self.completion_tokens, self.replies)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_coverage_and_breakdown_coverage_are_distinct() {
        let mut t = Totals::default();
        assert_eq!(t.average_tokens(), None);
        t.replies = 3;
        t.total_tokens = 11;
        t.token_replies = 2;
        t.prompt_tokens = 10;
        t.completion_tokens = 1;
        t.split_replies = 2;
        assert_eq!(t.average_tokens(), None);
        t.token_replies = 3;
        assert_eq!(t.average_tokens().unwrap().to_string(), "3.67");
        assert_eq!(t.average_input_tokens(), None);
        assert_eq!(t.average_output_tokens(), None);
        t.split_replies = 3;
        assert_eq!(t.average_input_tokens().unwrap().to_string(), "3.33");
        assert_eq!(t.average_output_tokens().unwrap().to_string(), "0.33");
    }

    #[test]
    fn round_once_at_full_width_and_keep_zero_distinct_from_unavailable() {
        for (count, replies, expected) in [
            (0, 1, "0.00"),
            (1, 200, "0.01"),
            (1, 8, "0.13"),
            (u64::MAX, 1, "18446744073709551615.00"),
            (u64::MAX, u64::MAX, "1.00"),
        ] {
            assert_eq!(
                TokenMean::new(count, replies).unwrap().to_string(),
                expected
            );
        }
        assert_eq!(TokenMean::new(1, 201), None);
    }
}
