use super::Target;
use anyhow::{Context, Result, bail, ensure};
use chrono::{
    DateTime, Datelike, Duration, LocalResult, NaiveDateTime, NaiveTime, SecondsFormat, TimeZone,
    Timelike, Utc,
};
use std::fs::File;
use tokio::{
    io::{AsyncWriteExt, BufWriter},
    sync::oneshot,
};

pub const LOG_RANGE_MAX_BYTES: usize = 128 * 1024 * 1024;
const DEADLINE: std::time::Duration = std::time::Duration::from_secs(30);

/// The start is inclusive and the end is exclusive, at whole-second resolution.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogRange {
    from: DateTime<Utc>,
    until: DateTime<Utc>,
}

impl LogRange {
    pub fn new(from: DateTime<Utc>, until: DateTime<Utc>) -> Result<Self> {
        ensure!(from < until, "From must be earlier than Before");
        ensure!(
            from.timestamp() >= 0
                && until.year() <= 9999
                && from.timestamp_subsec_nanos() == 0
                && until.timestamp_subsec_nanos() == 0,
            "Use dates from 1970 through 9999 and whole seconds"
        );
        Ok(Self { from, until })
    }

    pub fn bounds(self) -> (DateTime<Utc>, DateTime<Utc>) {
        (self.from, self.until)
    }

    /// A positive elapsed duration shared by interactive and CLI log queries.
    pub fn parse_duration(value: &str) -> Option<Duration> {
        let (digits, unit) = value.split_at_checked(value.len().checked_sub(1)?)?;
        let multiplier = match unit {
            "s" => 1,
            "m" => 60,
            "h" => 3600,
            "d" => 86_400,
            _ => return None,
        };
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits
            .parse::<i64>()
            .ok()
            .filter(|&amount| amount > 0)
            .and_then(|amount| amount.checked_mul(multiplier))
            .and_then(Duration::try_seconds)
    }

    /// Center a five-minute journal window on the recorded sample's whole second.
    pub fn around_sample(time: DateTime<impl TimeZone>) -> Option<Self> {
        Self::centered_on(time, 300)
    }

    /// Use the sample's whole second. With odd widths, the extra second follows the midpoint.
    pub fn centered_on(time: DateTime<impl TimeZone>, seconds: u64) -> Option<Self> {
        let second = time.timestamp();
        if second < 0 {
            return None;
        }
        let seconds = i64::try_from(seconds).ok()?;
        let from = DateTime::from_timestamp((second - seconds / 2).max(0), 0)?;
        let before = DateTime::from_timestamp(second.checked_add(seconds - seconds / 2)?, 0)?;
        Self::new(from, before).ok()
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.from < other.until && other.from < self.until
    }

    /// Move by the elapsed span in UTC, without repeating a boundary second.
    pub fn previous_window(self) -> Option<Self> {
        let from = self.from.checked_sub_signed(self.until - self.from)?;
        Self::new(from, self.from).ok()
    }

    pub fn next_window(self) -> Option<Self> {
        let until = self.until.checked_add_signed(self.until - self.from)?;
        Self::new(self.until, until).ok()
    }

    /// Start at the whole second containing the supplied journal entry.
    pub fn starting_at(first: DateTime<Utc>, duration: Duration) -> Result<Self> {
        let from = DateTime::from_timestamp(first.timestamp(), 0)
            .context("The first journal entry is outside the supported calendar")?;
        let until = from
            .checked_add_signed(duration)
            .context("The selected log range is outside the supported calendar")?;
        Self::new(from, until)
    }

    pub fn last(now: DateTime<Utc>, duration: Duration) -> Result<Self> {
        let before = end_of_current_second(now)?;
        let from = before
            .checked_sub_signed(duration)
            .context("The selected log range is outside the supported calendar")?;
        Self::new(from, before)
    }

    pub fn today(now: DateTime<Utc>, zone: &impl TimeZone) -> Result<Self> {
        let local = now.with_timezone(zone).naive_local();
        let from = first_local_second(local, |time| {
            zone.from_local_datetime(&time).map(|time| time.to_utc())
        })
        .context("The selected log range is outside the supported calendar")?;
        Self::new(from, end_of_current_second(now)?)
    }

    pub fn cover_command(timing: wezterm_term::CommandTiming) -> Result<Self> {
        let started = timing
            .started_unix_ms
            .filter(|&ms| ms != 0)
            .context("This command has no recorded start time")?;
        Self::cover_millis(started, timing.finished_unix_ms)
    }

    pub(crate) fn cover_millis(started: u64, finished: u64) -> Result<Self> {
        ensure!(
            finished >= started,
            "The command's recorded finish precedes its start"
        );
        // Keep both boundary seconds, including a command that finishes at an exact second.
        let from = DateTime::from_timestamp(i64::try_from(started / 1000)?, 0)
            .context("Invalid SSH log start time")?;
        let before = DateTime::from_timestamp(i64::try_from(finished / 1000)? + 1, 0)
            .context("Invalid SSH log end time")?;
        Self::new(from, before)
    }

    pub(super) fn journal_options(self) -> String {
        // journalctl includes the upper bound and has microsecond precision.
        format!(
            "--since=@{} --until=@{}.999999",
            self.from.timestamp(),
            (self.until - Duration::seconds(1)).timestamp(),
        )
    }

    pub(super) fn docker_options(self) -> String {
        // Do not set --tail. Docker can take the tail before filtering by time.
        format!(
            "--since={} --until={}",
            self.from.to_rfc3339_opts(SecondsFormat::Secs, true),
            (self.until - Duration::nanoseconds(1)).to_rfc3339_opts(SecondsFormat::Nanos, true),
        )
    }
}

fn end_of_current_second(now: DateTime<Utc>) -> Result<DateTime<Utc>> {
    // Include the whole current second, since the upper bound is exclusive.
    DateTime::from_timestamp(now.timestamp() + 1, 0)
        .context("The current Windows time is outside the supported log range")
}

fn first_local_second(
    local_now: NaiveDateTime,
    resolve: impl Fn(NaiveDateTime) -> LocalResult<DateTime<Utc>>,
) -> Option<DateTime<Utc>> {
    let midnight = local_now.date().and_time(NaiveTime::MIN);
    if let Some(start) = resolve(midnight).earliest() {
        return Some(start);
    }
    // A forward transition at midnight can skip the start of the local day.
    // The current local second exists, so find the end of that gap.
    let mut missing = 0;
    let mut valid = local_now.time().num_seconds_from_midnight();
    while valid - missing > 1 {
        let middle = missing + (valid - missing) / 2;
        if resolve(midnight + Duration::seconds(i64::from(middle)))
            .earliest()
            .is_some()
        {
            valid = middle;
        } else {
            missing = middle;
        }
    }
    resolve(midnight + Duration::seconds(i64::from(valid))).earliest()
}

impl Target {
    pub(super) fn read_log_range(
        self,
        operation: &'static str,
        command: String,
        cancel: &mut oneshot::Receiver<()>,
        combined: bool,
    ) -> Result<File> {
        let file = tempfile::tempfile().context("Creating local SSH log storage")?;
        super::super::NETWORK.block_on(async {
            let mut output = BufWriter::with_capacity(64 * 1024, tokio::fs::File::from_std(file));
            let read = async {
                self.read_on_connection_into(
                    operation,
                    command,
                    DEADLINE,
                    LOG_RANGE_MAX_BYTES,
                    combined,
                    &mut output,
                )
                .await?;
                output
                    .flush()
                    .await
                    .context("Writing local SSH log storage")?;
                Ok(output.into_inner().into_std().await)
            };
            tokio::select! {
                biased;
                _ = cancel => bail!("{operation} was canceled"),
                result = read => result,
            }
        })
    }
}

impl super::triage::DiagnosticStdout for BufWriter<tokio::fs::File> {
    async fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.write_all(bytes)
            .await
            .context("Writing local SSH log storage")
    }
}

pub fn parse_time(zone_time: &str, zone: &impl TimeZone) -> anyhow::Result<DateTime<Utc>> {
    let value = zone_time.trim();
    if let Ok(stamped) = DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S %:z"))
    {
        return Ok(stamped.to_utc());
    }
    let naive = NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M"))
        .context("Use YYYY-MM-DD HH:MM or a date and time with a UTC offset")?;
    match zone.from_local_datetime(&naive) {
        LocalResult::Single(local) => Ok(local.to_utc()),
        LocalResult::Ambiguous(..) => anyhow::bail!(
            "This time occurs twice. Include its UTC offset, for example 2026-11-01 01:30:00 -07:00"
        ),
        LocalResult::None => anyhow::bail!("This time does not exist in the Windows time zone"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn starts_at_the_earlier_midnight_or_the_first_second_after_a_midnight_gap() {
        let instant = |value| DateTime::parse_from_rfc3339(value).unwrap().to_utc();
        let early = instant("2026-11-01T07:00:00Z");
        let late = instant("2026-11-01T08:00:00Z");
        let local = instant("2026-11-01T00:45:00Z").naive_utc();
        let midnight = local.date().and_time(NaiveTime::MIN);
        assert_eq!(
            first_local_second(local, |time| {
                assert_eq!(time, midnight);
                LocalResult::Ambiguous(early, late)
            }),
            Some(early),
        );
        let first = midnight + Duration::seconds(37);
        let new_offset = FixedOffset::east_opt(3600).unwrap();
        let resolve = |time| {
            if time < first {
                LocalResult::None
            } else {
                new_offset
                    .from_local_datetime(&time)
                    .map(|time| time.to_utc())
            }
        };
        assert_eq!(first_local_second(local, resolve), resolve(first).single());
    }

    #[test]
    fn adjacent_windows_are_gapless_and_reversible_during_the_repeated_hour() {
        let instant = |value| DateTime::parse_from_rfc3339(value).unwrap().to_utc();
        let start = instant("2026-11-01T01:59:57-07:00");
        let end = instant("2026-11-01T01:00:04-08:00");
        let range = LogRange::new(start, end).unwrap();
        let earlier = range.previous_window().unwrap();
        let later = range.next_window().unwrap();
        assert_eq!(earlier.bounds(), (start - Duration::seconds(7), start));
        assert_eq!(later.bounds(), (end, end + Duration::seconds(7)));
        assert!(!range.overlaps(earlier));
        assert!(!range.overlaps(later));
        assert_eq!(earlier.next_window(), Some(range));
        assert_eq!(later.previous_window(), Some(range));
        assert!(
            earlier
                .docker_options()
                .ends_with("--until=2026-11-01T08:59:56.999999999Z")
        );
        assert!(later.journal_options().starts_with("--since=@1793523604 "));
    }

    #[test]
    fn adjacent_windows_reject_partial_spans_at_both_calendar_limits() {
        let epoch = DateTime::UNIX_EPOCH;
        let end = DateTime::parse_from_rfc3339("9999-12-31T23:59:59Z")
            .unwrap()
            .to_utc();
        let range =
            LogRange::new(epoch + Duration::seconds(1), end - Duration::seconds(1)).unwrap();
        assert!(range.previous_window().is_none());
        assert!(range.next_window().is_none());
        let initial = LogRange::new(epoch, epoch + Duration::seconds(1)).unwrap();
        assert!(initial.previous_window().is_none());
        assert_eq!(
            initial.next_window().unwrap().previous_window(),
            Some(initial)
        );
    }

    #[test]
    fn queries_absolute_half_open_windows_without_a_tail() {
        let range = LogRange::new(
            DateTime::from_timestamp(1_767_225_900, 0).unwrap(),
            DateTime::from_timestamp(1_767_226_200, 0).unwrap(),
        )
        .unwrap();
        assert_eq!(
            range.journal_options(),
            "--since=@1767225900 --until=@1767226199.999999"
        );
        assert_eq!(
            range.docker_options(),
            "--since=2026-01-01T00:05:00Z --until=2026-01-01T00:09:59.999999999Z"
        );
        let (from, until) = range.bounds();
        assert!(LogRange::new(until, from).is_err());
        assert!(LogRange::new(from, from).is_err());
        assert!(LogRange::new(from + Duration::milliseconds(1), until).is_err());
    }
}
