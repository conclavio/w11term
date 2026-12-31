use super::CompletedCommand;
use w11term::command_timing::RunBaseline;

/// Leading metadata filters. Malformed or quoted terms remain searchable
/// shell text. Once the command or output query begins, consume no more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct Filters {
    exit: Option<i32>,
    watched: Option<bool>,
    min_ms: Option<u64>,
    max_ms: Option<u64>,
    change: Option<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Slower(Threshold),
    Faster(Threshold),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Threshold {
    Milliseconds(u64),
    Percent(u32),
}

impl Threshold {
    fn parse(value: &str) -> Option<Self> {
        if let Some(count) = value.strip_suffix('%') {
            if !count.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(Self::Percent(count.parse().ok()?))
        } else {
            milliseconds(value).map(Self::Milliseconds)
        }
    }
}

impl Filters {
    pub(super) fn parse(text: &str) -> (Self, &str) {
        Self::prefix(text, true)
    }

    pub(in crate::app) fn running(text: &str, fuzzy: bool) -> (Self, &str) {
        // A live command can exceed the median, but cannot establish a
        // speedup or exit status yet. Keep faster: and exit: as text.
        let (filters, text) = Self::prefix(text, false);
        if !fuzzy
            && let Some(literal) = text.strip_prefix('\'')
            && Self::prefix(literal, false).0 != Self::default()
        {
            return (filters, literal);
        }
        (filters, text)
    }

    fn prefix(mut text: &str, completed: bool) -> (Self, &str) {
        let mut filters = Self::default();
        while let Some((next, rest)) = filters.consume(text, completed) {
            filters = next;
            text = rest;
        }
        (filters, text)
    }

    fn consume(mut self, text: &str, completed: bool) -> Option<(Self, &str)> {
        let (key, rest) = text.split_once(':')?;
        let (value, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if completed && key.eq_ignore_ascii_case("exit") && self.exit.is_none() {
            self.exit = Some(value.parse().ok()?);
        } else if key.eq_ignore_ascii_case("slower") && self.change.is_none() {
            self.change = Some(Change::Slower(Threshold::parse(value)?));
        } else if completed && key.eq_ignore_ascii_case("faster") && self.change.is_none() {
            self.change = Some(Change::Faster(Threshold::parse(value)?));
        } else if !completed && key.eq_ignore_ascii_case("is") && self.watched.is_none() {
            self.watched = Some(if value.eq_ignore_ascii_case("watched") {
                true
            } else if value.eq_ignore_ascii_case("unwatched") {
                false
            } else {
                return None;
            });
        } else if key.eq_ignore_ascii_case("duration") {
            let (op, amount) = value.split_at(value.find(|c: char| c.is_ascii_digit())?);
            let ms = milliseconds(amount)?;
            let (min, max) = match op {
                ">" => (Some(ms.checked_add(1)?), None),
                ">=" => (Some(ms), None),
                "<" => (None, Some(ms.checked_sub(1)?)),
                "<=" => (None, Some(ms)),
                "" | "=" => (Some(ms), Some(ms)),
                _ => return None,
            };
            if let Some(lower) = min {
                self.min_ms = Some(self.min_ms.unwrap_or(0).max(lower));
            }
            if let Some(upper) = max {
                self.max_ms = Some(self.max_ms.unwrap_or(u64::MAX).min(upper));
            }
        } else {
            return None;
        }
        Some((self, tail.trim_start()))
    }

    pub(super) fn matches(self, entry: &CompletedCommand) -> bool {
        self.exit.is_none_or(|code| entry.exit_code == Some(code))
            && match entry.timing.duration_ms {
                Some(ms) => self.matches_elapsed(ms),
                None => self.min_ms.is_none() && self.max_ms.is_none(),
            }
    }

    pub(in crate::app) fn needs_baseline(self) -> bool {
        self.change.is_some()
    }

    pub(in crate::app) fn matches_change(
        self,
        elapsed: Option<u64>,
        baseline: Option<RunBaseline>,
    ) -> bool {
        let Some(change) = self.change else {
            return true;
        };
        let (Some(elapsed), Some(baseline)) = (elapsed, baseline) else {
            return false;
        };
        let delta = baseline.twice_delta_ms(elapsed);
        let threshold = match change {
            Change::Slower(limit) if delta > 0 => limit,
            Change::Faster(limit) if delta < 0 => limit,
            _ => return false,
        };
        // Keep half-millisecond precision. A doubled u64 duration times
        // a u32 percentage fits in u128, even at the largest input.
        match threshold {
            Threshold::Milliseconds(ms) => delta.unsigned_abs() >= 2 * u128::from(ms),
            Threshold::Percent(percent) => {
                baseline.twice_median_ms != 0
                    && delta.unsigned_abs() * 100 >= baseline.twice_median_ms * u128::from(percent)
            }
        }
    }

    pub(in crate::app) fn matches_running(
        self,
        ms: u64,
        watch: impl FnOnce() -> Option<bool>,
    ) -> bool {
        self.matches_elapsed(ms)
            && self
                .watched
                .is_none_or(|expected| watch() == Some(expected))
    }

    fn matches_elapsed(self, ms: u64) -> bool {
        self.min_ms.is_none_or(|min| ms >= min) && self.max_ms.is_none_or(|max| ms <= max)
    }
}

fn milliseconds(value: &str) -> Option<u64> {
    let (count, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit())?);
    let scale = if unit.eq_ignore_ascii_case("ms") {
        1
    } else if unit.eq_ignore_ascii_case("s") {
        1_000
    } else if unit.eq_ignore_ascii_case("m") {
        60_000
    } else if unit.eq_ignore_ascii_case("h") {
        3_600_000
    } else {
        return None;
    };
    count.parse::<u64>().ok()?.checked_mul(scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_duration_bounds_admit_and_expire_the_same_command() {
        let (filters, query) = Filters::running("duration:>=2s duration:<1m bld ^test@", true);
        assert_eq!(query, "bld ^test@");
        assert!(!filters.matches_elapsed(1999));
        assert!(filters.matches_elapsed(2000));
        assert!(filters.matches_elapsed(59999));
        assert!(!filters.matches_elapsed(60000));
        for text in ["exit:2", "duration:soon", "build duration:5s"] {
            assert_eq!(Filters::running(text, false), (Filters::default(), text));
        }
        assert_eq!(
            Filters::running("'duration:5s", false),
            (Filters::default(), "duration:5s")
        );
        assert_eq!(Filters::running("'duration:5s", true).1, "'duration:5s");
        assert_eq!(Filters::running("duration:>0s exit:2", true).1, "exit:2");
    }

    #[test]
    fn running_watch_filters_distinguish_unavailable_and_preserve_shell_text() {
        let (watched, query) = Filters::running("IS:WATCHED duration:>=2s bld ^ops@", true);
        assert_eq!(query, "bld ^ops@");
        assert!(watched.matches_running(2000, || Some(true)));
        assert!(!watched.matches_running(1999, || Some(true)));
        assert!(!watched.matches_running(2000, || Some(false)));
        assert!(!watched.matches_running(2000, || None));
        let (unwatched, query) = Filters::running("duration:<5m is:unwatched build", false);
        assert_eq!(query, "build");
        assert!(unwatched.matches_running(0, || Some(false)));
        assert!(!unwatched.matches_running(300_000, || Some(false)));
        assert!(!unwatched.matches_running(0, || Some(true)));
        assert!(!unwatched.matches_running(0, || None));
        assert!(Filters::default().matches_running(0, || None));
        for text in ["is:watch", "build is:watched"] {
            assert_eq!(Filters::running(text, false), (Filters::default(), text));
        }
        assert_eq!(
            Filters::running("is:watched is:unwatched", false).1,
            "is:unwatched"
        );
        assert_eq!(Filters::running("'is:watched", true).1, "'is:watched");
        assert_eq!(
            Filters::running("'is:watched", false),
            (Filters::default(), "is:watched")
        );
        assert_eq!(
            Filters::parse("is:watched"),
            (Filters::default(), "is:watched")
        );
    }

    #[test]
    fn bounds_are_checked_in_milliseconds_and_stop_at_shell_text() {
        let (filters, rest) = Filters::parse("duration:>2s EXIT:-1 Duration:<1M out:exit:2");
        assert_eq!(
            filters,
            Filters {
                exit: Some(-1),
                watched: None,
                min_ms: Some(2001),
                max_ms: Some(59999),
                change: None,
            }
        );
        assert_eq!(rest, "out:exit:2");
        assert_eq!(Filters::parse("duration:1h").0.min_ms, Some(3_600_000));
        assert_eq!(Filters::parse("duration:<=0ms").0.max_ms, Some(0));
        for input in [
            "exit:",
            "exit:2147483648",
            "exit:2x",
            "git exit:1",
            "雪:1",
            "duration:30",
            "duration:5d",
            "duration:1.2s",
            "duration:18446744073709551615h",
            "duration:>18446744073709551615ms",
        ] {
            assert_eq!(Filters::parse(input), (Filters::default(), input));
        }
    }

    #[test]
    fn changes_combine_with_other_filters_and_stop_at_the_first_literal() {
        let (filters, rest) = Filters::parse("exit:2 SLOWER:1S duration:<1m out:timeout");
        assert_eq!(rest, "out:timeout");
        assert_eq!(filters.exit, Some(2));
        assert_eq!(filters.max_ms, Some(59_999));
        assert_eq!(
            filters.change,
            Some(Change::Slower(Threshold::Milliseconds(1_000)))
        );
        assert!(filters.needs_baseline());
        let (filters, rest) = Filters::parse("FaStEr:25% slower:1m exit:0");
        assert_eq!(filters.change, Some(Change::Faster(Threshold::Percent(25))));
        assert_eq!(rest, "slower:1m exit:0");
        assert_eq!(Filters::parse("slower:1h slower:1ms").1, "slower:1ms");
        for text in [
            "slower:",
            "slower:%",
            "slower:2",
            "slower:+5%",
            "faster:>10ms",
            "faster:-1%",
            "faster:0.5s",
            "slower:4294967296%",
            "faster:18446744073709551615m",
            "build slower:50ms",
            "'slower:5s",
            "slower:先%",
        ] {
            assert_eq!(Filters::parse(text), (Filters::default(), text));
        }
    }

    fn baseline(a: u64, b: u64) -> Option<RunBaseline> {
        RunBaseline::from_earlier([(1, Some(0), Some(a)), (2, Some(0), Some(b))].into_iter())
    }

    #[test]
    fn running_command_search_can_cross_a_slowdown_threshold_while_open() {
        let (limit, text) = Filters::running("is:watched slower:25% duration:<1m ^build", true);
        let stats = baseline(400, 800);
        assert_eq!(text, "^build");
        assert!(limit.needs_baseline());
        assert!(limit.matches_running(750, || Some(true)));
        assert!(!limit.matches_running(750, || Some(false)));
        assert!(!limit.matches_running(60_000, || Some(true)));
        assert!(!limit.matches_change(Some(749), stats));
        assert!(limit.matches_change(Some(750), stats));
        assert!(!limit.matches_change(Some(750), None));
        assert_eq!(
            Filters::running("faster:1s build", false),
            (Filters::default(), "faster:1s build")
        );
        assert_eq!(
            Filters::running("'slower:2m", false),
            (Filters::default(), "slower:2m")
        );
    }

    #[test]
    fn change_limits_preserve_half_milliseconds_and_require_the_requested_direction() {
        let matches =
            |text, elapsed, stats| Filters::parse(text).0.matches_change(Some(elapsed), stats);
        let half = baseline(3, 4);
        assert!(matches("slower:0ms", 4, half));
        assert!(!matches("slower:1ms", 4, half));
        assert!(matches("faster:0ms", 3, half));
        assert!(!matches("faster:1ms", 3, half));
        assert!(matches("slower:14%", 4, half));
        assert!(!matches("slower:15%", 4, half));
        assert!(matches("faster:14%", 3, half));
        assert!(!matches("faster:15%", 3, half));
        let four = baseline(3, 5);
        assert!(matches("slower:25%", 5, four));
        assert!(matches("faster:1ms", 3, four));
        assert!(!matches("slower:0%", 3, four));
        assert!(!matches("faster:0ms", 5, four));
        assert!(!matches("faster:0%", 4, four));
        assert!(!matches("slower:0ms", 4, four));
    }

    #[test]
    fn change_limits_handle_zero_missing_and_extreme_durations() {
        let zero = baseline(0, 0);
        assert!(!Filters::default().needs_baseline());
        assert!(Filters::default().matches_change(None, None));
        let slower = Filters::parse("slower:1ms").0;
        assert!(!slower.matches_change(Some(5), None));
        assert!(!slower.matches_change(None, zero));
        assert!(slower.matches_change(Some(1), zero));
        assert!(!Filters::parse("slower:0%").0.matches_change(Some(1), zero));
        let max = baseline(u64::MAX, u64::MAX);
        assert!(Filters::parse("faster:100%").0.matches_change(Some(0), max));
        assert!(
            !Filters::parse("faster:4294967295%")
                .0
                .matches_change(Some(0), max)
        );
        assert!(
            Filters::parse("slower:4294967295%")
                .0
                .matches_change(Some(u64::MAX), baseline(0, 1))
        );
        assert!(
            Filters::parse("slower:18446744073709551615ms")
                .0
                .matches_change(Some(u64::MAX), zero)
        );
    }
}
