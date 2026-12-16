//! Bucket on the Windows client's local calendar at completion. Reopening the
//! app in a different time zone never moves a reply to another day.
use super::*;
use chrono::{Datelike, Days};

const RETAIN_DAYS: usize = 90;

/// Accept the same fixed-width local date format we display in usage reports.
pub fn parse_local_date(text: &str) -> Option<NaiveDate> {
    text.parse::<NaiveDate>()
        .ok()
        .filter(|day| text.len() == 10 && day.to_string() == text)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Period {
    #[default]
    SinceReset,
    Today,
    Last7Days,
    Last30Days,
    ThisMonth,
    LastMonth,
}

impl Period {
    pub const ALL: [Self; 6] = [
        Self::SinceReset,
        Self::Today,
        Self::Last7Days,
        Self::Last30Days,
        Self::ThisMonth,
        Self::LastMonth,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::SinceReset => "since-reset",
            Self::Today => "today",
            Self::Last7Days => "last-7-days",
            Self::Last30Days => "last-30-days",
            Self::ThisMonth => "this-month",
            Self::LastMonth => "last-month",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::SinceReset => "Since reset",
            Self::Today => "Today",
            Self::Last7Days => "Last 7 days",
            Self::Last30Days => "Last 30 days",
            Self::ThisMonth => "This month",
            Self::LastMonth => "Last month",
        }
    }

    fn dates(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        let first = today.with_day(1).unwrap();
        Some(match self {
            Self::SinceReset => return None,
            Self::Today => (today, today),
            Self::Last7Days => (today - Days::new(6), today),
            Self::Last30Days => (today - Days::new(29), today),
            Self::ThisMonth => (first, today),
            Self::LastMonth => {
                let last = first - Days::new(1);
                (last.with_day(1).unwrap(), last)
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Day {
    // Calendar date as a signed count of days from 1970-01-01.
    date: i32,
    totals: Totals,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Calendar {
    undated_replies: u64,
    days: Vec<Day>,
}

impl Row {
    pub(super) fn record_day(&mut self, date: NaiveDate, one: Totals) -> Result<()> {
        let calendar = self.calendar.get_or_insert_with(|| Calendar {
            undated_replies: self.totals.replies,
            days: Vec::new(),
        });
        let date = date.to_epoch_days();
        let days = &mut calendar.days;
        match days.binary_search_by_key(&date, |day| day.date) {
            Ok(i) => days[i].totals = days[i].totals.add(one)?,
            Err(i) => days.insert(i, Day { date, totals: one }),
        }
        Ok(())
    }
}

impl Calendar {
    pub(super) fn prune(&mut self, today: NaiveDate) {
        let cutoff = today.to_epoch_days() - (RETAIN_DAYS as i32 - 1);
        self.days.retain(|day| day.date >= cutoff);
        // Allow out-of-order completions or a clock correction. If future
        // dates fill the window, favor the days we can actually display.
        self.days.truncate(RETAIN_DAYS);
    }

    pub(super) fn validate(&self, row: &Row) -> Result<()> {
        ensure!(
            self.days.len() <= RETAIN_DAYS,
            "Too many analysis usage days"
        );
        let mut previous = None;
        let mut dated = Totals::default();
        for day in &self.days {
            ensure!(
                NaiveDate::from_epoch_days(day.date).is_some()
                    && previous.is_none_or(|old| old < day.date),
                "Invalid analysis usage date"
            );
            previous = Some(day.date);
            validate_totals(day.totals, row.provider)?;
            dated = dated.add(day.totals)?;
        }
        // Any subset of these days must also fit the checked device totals.
        let all = row.totals;
        ensure!(
            dated.replies <= all.replies
                && self.undated_replies <= all.replies - dated.replies
                && dated.priced_replies <= all.priced_replies
                && dated.estimated_replies <= all.estimated_replies
                && dated.token_replies <= all.token_replies
                && dated.split_replies <= all.split_replies
                && dated.replies - dated.split_replies <= all.replies - all.split_replies
                && dated.cost_usd_nanos <= all.cost_usd_nanos
                && dated.estimated_usd_nanos <= all.estimated_usd_nanos
                && dated.total_tokens <= all.total_tokens
                && dated.prompt_tokens <= all.prompt_tokens
                && dated.completion_tokens <= all.completion_tokens
                && dated.cached_tokens <= all.cached_tokens,
            "Analysis usage by date exceeds provider totals"
        );
        Ok(())
    }
}

/// Inclusive local dates. The unfiltered view includes undated usage and
/// usage older than the retained daily summaries.
pub struct Report {
    pub from: Option<NaiveDate>,
    pub through: Option<NaiveDate>,
    pub undated_replies: u64,
    pub totals: Totals,
    /// Includes empty days in ascending order. Since reset spans undated
    /// and expired entries, so it has no complete daily breakdown.
    pub daily: Vec<(NaiveDate, Totals)>,
    providers: [Totals; Provider::ALL.len()],
    daily_providers: Vec<[Totals; Provider::ALL.len()]>,
}

impl Report {
    pub fn provider(&self, provider: Provider) -> Totals {
        self.providers[provider as usize]
    }

    /// Quiet days have zero totals. Dates outside this report, including
    /// every date in a since-reset report, have no daily breakdown.
    pub fn day_provider(&self, date: NaiveDate, provider: Provider) -> Option<Totals> {
        let index = usize::try_from((date - self.from?).num_days()).ok()?;
        Some(self.daily_providers.get(index)?[provider as usize])
    }
}

impl Ledger {
    pub fn report(&self, period: Period) -> Report {
        self.report_on(period, Local::now().date_naive())
    }

    fn report_on(&self, period: Period, today: NaiveDate) -> Report {
        self.report_for_dates(period.dates(today))
    }

    /// Anchor both reports to the same local day even across midnight.
    /// Never show pruned dates as a quiet part of the comparison.
    pub fn report_with_previous(&self, period: Period) -> (Report, Option<Report>) {
        self.compare_on(period, Local::now().date_naive())
    }

    fn compare_on(&self, period: Period, today: NaiveDate) -> (Report, Option<Report>) {
        self.compare_dates(period.dates(today), today)
    }

    /// Both bounds are inclusive local dates. Refuse expired days instead
    /// of returning apparent zero spend for a period no longer on disk.
    pub fn report_between(
        &self,
        from: NaiveDate,
        through: NaiveDate,
    ) -> Result<(Report, Option<Report>)> {
        self.between_on(from, through, Local::now().date_naive())
    }

    fn between_on(
        &self,
        from: NaiveDate,
        through: NaiveDate,
        today: NaiveDate,
    ) -> Result<(Report, Option<Report>)> {
        ensure!(
            from <= through,
            "The start date must be on or before the end date"
        );
        ensure!(
            through <= today && (today - from).num_days() < RETAIN_DAYS as i64,
            "Choose dates within the last {RETAIN_DAYS} local dates, including today"
        );
        Ok(self.compare_dates(Some((from, through)), today))
    }

    fn compare_dates(
        &self,
        dates: Option<(NaiveDate, NaiveDate)>,
        today: NaiveDate,
    ) -> (Report, Option<Report>) {
        let prior = dates.and_then(|(start, end)| {
            let span = (end - start).num_days() as u64 + 1;
            let from = start.checked_sub_days(Days::new(span))?;
            if (today - from).num_days() >= RETAIN_DAYS as i64 {
                return None;
            }
            Some(self.report_for_dates(Some((from, start.pred_opt()?))))
        });
        (self.report_for_dates(dates), prior)
    }

    fn report_for_dates(&self, dates: Option<(NaiveDate, NaiveDate)>) -> Report {
        let daily: Vec<_> = dates
            .into_iter()
            .flat_map(|(first, last)| first.iter_days().take_while(move |day| *day <= last))
            .map(|day| (day, Totals::default()))
            .collect();
        let mut result = Report {
            from: dates.map(|d| d.0),
            through: dates.map(|d| d.1),
            undated_replies: 0,
            totals: Totals::default(),
            daily_providers: vec![[Totals::default(); Provider::ALL.len()]; daily.len()],
            daily,
            providers: [Totals::default(); Provider::ALL.len()],
        };
        for row in &self.0 {
            let calendar = row.calendar.as_ref();
            result.undated_replies += calendar.map_or(row.totals.replies, |c| c.undated_replies);
            let selected = match dates {
                None => row.totals,
                Some((start, end)) => {
                    let range = start.to_epoch_days()..=end.to_epoch_days();
                    calendar
                        .into_iter()
                        .flat_map(|c| &c.days)
                        .filter(|day| range.contains(&day.date))
                        .try_fold(Totals::default(), |t, day| {
                            let index = (day.date - start.to_epoch_days()) as usize;
                            // Validation guarantees one bucket per provider and date.
                            result.daily_providers[index][row.provider as usize] = day.totals;
                            let daily = &mut result.daily[index].1;
                            *daily = daily.add(day.totals)?;
                            t.add(day.totals)
                        })
                        .expect("day counters bounded by checked provider totals")
                }
            };
            result.totals = result
                .totals
                .add(selected)
                .expect("provider sum validated on load");
            result.providers[row.provider as usize] = selected;
        }
        result
    }
}

#[cfg(test)]
mod tests;
