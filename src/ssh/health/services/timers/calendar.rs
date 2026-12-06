use super::{QUERY_DEADLINE, Target, inspector_query, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDateTime, Utc};
use tokio::sync::oneshot;

const OCCURRENCES: usize = 5;
const MAX_OUTPUT: usize = 16 * 1024;

impl Target {
    pub fn systemd_calendar_blocking(
        self,
        expression: &str,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DateTime<Utc>>> {
        inspector_query(self.systemd_calendar(expression), cancel)
    }

    pub(crate) async fn systemd_calendar(&self, expression: &str) -> Result<Vec<DateTime<Utc>>> {
        let output = self
            .read_on_connection(
                "SSH systemd calendar preview",
                command(expression)?,
                QUERY_DEADLINE,
                MAX_OUTPUT,
                false,
            )
            .await?;
        parse(&output)
    }
}

fn command(expression: &str) -> Result<String> {
    ensure!(
        !expression.trim().is_empty()
            && expression.len() <= 1024
            && !expression.chars().any(char::is_control),
        "Invalid systemd calendar expression"
    );
    Ok(format!(
        "exec env -u TZ LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 systemd-analyze --no-pager --iterations={OCCURRENCES} -- calendar {}",
        triage::quote(expression),
    ))
}

fn parse(output: &[u8]) -> Result<Vec<DateTime<Utc>>> {
    let output = std::str::from_utf8(output).context("Systemd calendar output is not UTF-8")?;
    let mut dates = Vec::new();
    let mut saw_next = false;
    let mut supplied_utc = false;
    for line in output.lines() {
        let Some((field, value)) = line.trim().split_once(':') else {
            continue;
        };
        let value = value.trim();
        if field == "Next elapse" {
            ensure!(!saw_next, "Duplicate next calendar occurrence");
            saw_next = true;
            if value != "never" {
                dates.push(utc_timestamp(value)?);
            }
        } else if let Some(number) = field
            .strip_prefix("Iteration #")
            .or_else(|| field.strip_prefix("Iter. #"))
        {
            ensure!(
                !dates.is_empty()
                    && dates.len() < OCCURRENCES
                    && number.parse::<usize>().ok() == Some(dates.len() + 1),
                "Invalid calendar occurrence number"
            );
            dates.push(utc_timestamp(value)?);
            supplied_utc = false;
        } else if field == "(in UTC)" {
            ensure!(!supplied_utc, "Duplicate UTC calendar timestamp");
            let date = dates
                .last_mut()
                .context("Unexpected UTC calendar timestamp")?;
            let utc = utc_timestamp(value)?.context("Invalid UTC calendar timestamp")?;
            ensure!(
                date.is_none_or(|local| local == utc),
                "Conflicting UTC calendar timestamp"
            );
            *date = Some(utc);
            supplied_utc = true;
        }
    }
    ensure!(saw_next, "Systemd did not return calendar occurrences");
    dates
        .into_iter()
        .map(|date| date.context("A calendar occurrence is missing a UTC timestamp"))
        .collect()
}

fn utc_timestamp(value: &str) -> Result<Option<DateTime<Utc>>> {
    let Some((date, "UTC" | "GMT")) = value.rsplit_once(' ') else {
        return Ok(None);
    };
    Ok(Some(
        NaiveDateTime::parse_from_str(date, "%a %Y-%m-%d %H:%M:%S%.f")
            .context("Invalid systemd calendar timestamp")?
            .and_utc(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_direct_utc_and_both_iteration_labels() -> Result<()> {
        let dates = parse(
            concat!(
                "Normalized form: daily\n",
                "Next elapse: Mon 2026-03-09 00:00:00 UTC\n",
                "Iter. #2: Tue 2026-03-10 00:00:00 UTC\n",
                "Iteration #3: Wed 2026-03-11 00:00:00 UTC\n",
            )
            .as_bytes(),
        )?;
        assert_eq!(dates.len(), 3);
        assert_eq!(dates[0].to_rfc3339(), "2026-03-09T00:00:00+00:00");
        assert_eq!(dates[2].to_rfc3339(), "2026-03-11T00:00:00+00:00");
        assert!(parse(b"Normalized form: 2000-01-01\nNext elapse: never\n")?.is_empty());
        Ok(())
    }

    #[test]
    fn uses_the_utc_follow_up_on_either_side_of_daylight_saving() -> Result<()> {
        let dates = parse(
            concat!(
                "Next elapse: Sat 2026-03-07 03:30:00 PST\n",
                "(in UTC): Sat 2026-03-07 11:30:00 UTC\n",
                "From now: 1 day left\n",
                "Iteration #2: Sun 2026-03-08 03:30:00 PDT\n",
                "(in UTC): Sun 2026-03-08 10:30:00 UTC\n",
            )
            .as_bytes(),
        )?;
        assert_eq!((dates[1] - dates[0]).num_hours(), 23);
        assert!(parse(b"Next elapse: Sun 2026-03-08 03:30:00 PDT\n").is_err());
        assert!(parse(b"Next elapse: never\nIteration #2: Sun 2026-03-08 10:30:00 UTC\n").is_err());
        Ok(())
    }

    #[test]
    fn calendar_command_preserves_host_timezone_and_bounds_iterations() -> Result<()> {
        let command = command("Mon *-*-* 02:00:00 America/Los_Angeles")?;
        assert!(command.starts_with("exec env -u TZ "));
        assert!(
            command
                .ends_with("--iterations=5 -- calendar 'Mon *-*-* 02:00:00 America/Los_Angeles'")
        );
        assert!(super::command("daily\nweekly").is_err());
        Ok(())
    }
}
