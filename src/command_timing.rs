//! Client-observed shell marker durations, in reference then selected order.

/// Wall clocks can change and old captures can lack a start marker. Only use
/// the monotonic intervals recorded by the terminal, including a measured zero.
pub fn delta_ms([before, after]: [Option<u64>; 2]) -> Option<i64> {
    (i128::from(after?) - i128::from(before?)).try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_duration_delta_is_signed_and_requires_both_readings() {
        assert_eq!(delta_ms([Some(4), Some(10)]), Some(6));
        assert_eq!(delta_ms([Some(10), Some(4)]), Some(-6));
        assert_eq!(delta_ms([Some(0); 2]), Some(0));
        assert_eq!(delta_ms([Some(i64::MAX as u64), Some(0)]), Some(-i64::MAX));
        assert_eq!(delta_ms([Some(0), Some(u64::MAX)]), None);
        assert_eq!(delta_ms([None, Some(0)]), None);
        assert_eq!(delta_ms([Some(4), None]), None);
    }
}
