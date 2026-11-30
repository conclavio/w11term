use super::*;
use chrono::{
    DateTime, Local, LocalResult, NaiveDateTime, NaiveTime, SecondsFormat, TimeDelta, TimeZone,
    Timelike, Utc,
};
use std::{cell::RefCell, rc::Rc};

const INPUT_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const DISPLAY_FORMAT: &str = "%Y-%m-%d %H:%M:%S %:z";

#[derive(Clone)]
pub enum Action {
    Open,
    Cancel,
    Load(Option<Preset>),
    Recent,
}

#[derive(Clone, Copy)]
pub enum Preset {
    Last15Minutes,
    LastHour,
    Last24Hours,
    Today,
}

impl Preset {
    const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Last15Minutes, "Last 15 minutes"),
        (Self::LastHour, "Last hour"),
        (Self::Last24Hours, "Last 24 hours"),
        (Self::Today, "Today"),
    ];

    fn range(self, now: DateTime<Utc>, zone: &impl TimeZone) -> anyhow::Result<LogRange> {
        // LogRange has whole-second precision and its upper bound is exclusive.
        let before = DateTime::from_timestamp(now.timestamp() + 1, 0)
            .context("The current Windows time is outside the supported log range")?;
        let from = match self {
            Self::Last15Minutes => before.checked_sub_signed(TimeDelta::minutes(15)),
            Self::LastHour => before.checked_sub_signed(TimeDelta::hours(1)),
            Self::Last24Hours => before.checked_sub_signed(TimeDelta::hours(24)),
            Self::Today => {
                let local = now.with_timezone(zone).naive_local();
                first_local_second(local, |time| {
                    zone.from_local_datetime(&time).map(|time| time.to_utc())
                })
            }
        }
        .context("The selected log range is outside the supported calendar")?;
        LogRange::new(from, before)
    }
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
        if resolve(midnight + TimeDelta::seconds(i64::from(middle)))
            .earliest()
            .is_some()
        {
            valid = middle;
        } else {
            missing = middle;
        }
    }
    resolve(midnight + TimeDelta::seconds(i64::from(valid))).earliest()
}

struct Draft {
    from: String,
    before: String,
    error: Option<String>,
}

impl Draft {
    fn new(range: Option<LogRange>) -> Self {
        let (from, before) = range.map_or_else(
            || {
                let now = Utc::now();
                (now - chrono::Duration::hours(1), now)
            },
            LogRange::bounds,
        );
        Self {
            from: edit_time(from),
            before: edit_time(before),
            error: None,
        }
    }

    fn load(&mut self, preset: Option<Preset>) -> Option<LogRange> {
        let result = match preset {
            Some(preset) => preset.range(Utc::now(), &Local),
            None => (|| {
                let from = parse_time(&self.from, &Local).context("From")?;
                let before = parse_time(&self.before, &Local).context("Before")?;
                LogRange::new(from, before)
            })(),
        };
        match result {
            Ok(range) => Some(range),
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                None
            }
        }
    }

    fn view(draft: &Rc<RefCell<Self>>, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let from = draft.clone();
        let before = draft.clone();
        let draft = draft.borrow();
        let choose_preset = visit.clone();
        let hint = "Enter Windows time as YYYY-MM-DD HH:MM or paste a timestamp with its offset.";
        // Apply native edits before Reactor renders another message or submits the range.
        StackPanel::new().spacing(5.0).children((
            ComboBox::new()
                .automation_name("Log range preset")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .placeholder_text("Quick range…")
                .items_source(Preset::OPTIONS.map(|(_, label)| label))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| Preset::OPTIONS.get(index))
                        .map_or(Message::ControlIdle, |&(preset, _)| {
                            send(&choose_preset, Action::Load(Some(preset)))
                        })
                })),
            caption(hint),
            caption("From"),
            TextBox::new()
                .automation_name("Log range from")
                .text(&draft.from)
                .on_text_changed(move |value| {
                    let mut draft = from.borrow_mut();
                    draft.from = value;
                    draft.error = None;
                }),
            caption("Before"),
            TextBox::new()
                .automation_name("Log range before")
                .text(&draft.before)
                .on_text_changed(move |value| {
                    let mut draft = before.borrow_mut();
                    draft.before = value;
                    draft.error = None;
                }),
            draft
                .error
                .as_deref()
                .map_or_else(View::empty, |text| caption(text).into()),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Load range", true, visit, Action::Load(None), ctx),
                    button("Cancel", true, visit, Action::Cancel, ctx),
                )),
        ))
    }
}

#[derive(Default)]
pub(super) struct History {
    draft: Option<Rc<RefCell<Draft>>>,
    pub(super) requested: Option<LogRange>,
    pub(super) loaded: Option<LogRange>,
}

impl History {
    pub(super) fn permits_follow(&self) -> bool {
        self.draft.is_none() && self.requested.is_none() && self.loaded.is_none()
    }

    pub(super) fn editing(&self) -> bool {
        self.draft.is_some()
    }

    pub(super) fn update(&mut self, action: Action) -> bool {
        match action {
            Action::Open if self.draft.is_none() => {
                self.draft = Some(Rc::new(RefCell::new(Draft::new(
                    self.requested.or(self.loaded),
                ))));
            }
            Action::Cancel => self.draft = None,
            Action::Load(preset) => {
                if let Some(range) = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.borrow_mut().load(preset))
                {
                    self.requested = Some(range);
                    self.draft = None;
                    return true;
                }
            }
            Action::Recent if self.loaded.is_some() || self.requested.is_some() => {
                self.draft = None;
                self.requested = None;
                return true;
            }
            _ => {}
        }
        false
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        available: bool,
        save: View,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        if let Some(draft) = &self.draft {
            return Draft::view(draft, visit, ctx);
        }
        StackPanel::new().spacing(5.0).children((
            self.loaded
                .map_or_else(View::empty, |range| range_caption(range).into()),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Time range…", available, visit, Action::Open, ctx),
                    if self.loaded.is_some() || self.requested.is_some() {
                        button("Recent logs", available, visit, Action::Recent, ctx)
                    } else {
                        View::empty()
                    },
                    save,
                )),
        ))
    }
}

pub(in crate::app::health) fn range_caption(range: LogRange) -> TextBlock {
    caption(&range_label(range))
}

pub(in crate::app::health) fn range_label(range: LogRange) -> String {
    let (from, before) = range.bounds();
    format!(
        "From {} · Before {}",
        local_label(from),
        local_label(before),
    )
}

fn send(visit: &Arc<()>, action: Action) -> Message {
    message(super::Action::History(visit.clone(), action))
}

fn button(
    label: &str,
    enabled: bool,
    visit: &Arc<()>,
    action: Action,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = visit.clone();
    Button::new()
        .style(ButtonStyle::Subtle)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| send(&visit, action.clone())))
        .content(label)
}

fn local_label(instant: DateTime<Utc>) -> String {
    instant
        .with_timezone(&Local)
        .format(DISPLAY_FORMAT)
        .to_string()
}

fn edit_time(instant: DateTime<Utc>) -> String {
    let local = instant.with_timezone(&Local);
    let naive = local.naive_local();
    if matches!(
        Local.from_local_datetime(&naive),
        LocalResult::Ambiguous(..)
    ) {
        local.to_rfc3339_opts(SecondsFormat::Secs, false)
    } else {
        naive.format(INPUT_FORMAT).to_string()
    }
}

fn parse_time(zone_time: &str, zone: &impl TimeZone) -> anyhow::Result<DateTime<Utc>> {
    let value = zone_time.trim();
    if let Ok(stamped) = DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_str(value, DISPLAY_FORMAT))
    {
        return Ok(stamped.to_utc());
    }
    let naive = NaiveDateTime::parse_from_str(value, INPUT_FORMAT)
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

    fn instant(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    #[test]
    fn elapsed_presets_include_the_current_second_and_keep_their_full_duration() {
        let now = instant("2026-11-01T09:00:00.875Z");
        let before = instant("2026-11-01T09:00:01Z");
        let zone = FixedOffset::west_opt(8 * 3600).unwrap();
        for (preset, duration) in [
            (Preset::Last15Minutes, TimeDelta::minutes(15)),
            (Preset::LastHour, TimeDelta::hours(1)),
            (Preset::Last24Hours, TimeDelta::hours(24)),
        ] {
            assert_eq!(
                preset.range(now, &zone).unwrap().bounds(),
                (before - duration, before),
            );
        }
    }

    #[test]
    fn today_uses_the_local_date_and_includes_the_first_second_of_a_new_day() {
        for (time, west, start, before) in [
            (
                "2026-01-01T00:05:00Z",
                8,
                "2025-12-31T08:00:00Z",
                "2026-01-01T00:05:01Z",
            ),
            (
                "2026-07-01T07:00:00Z",
                7,
                "2026-07-01T07:00:00Z",
                "2026-07-01T07:00:01Z",
            ),
        ] {
            let zone = FixedOffset::west_opt(west * 3600).unwrap();
            assert_eq!(
                Preset::Today.range(instant(time), &zone).unwrap().bounds(),
                (instant(start), instant(before)),
            );
        }
    }

    #[test]
    fn starts_at_the_earlier_midnight_or_the_first_second_after_a_midnight_gap() {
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

        let first = midnight + TimeDelta::seconds(37);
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
    fn applies_a_local_offset_and_accepts_explicit_offsets_for_the_repeated_hour() {
        let pacific = FixedOffset::west_opt(8 * 3600).unwrap();
        assert_eq!(
            parse_time("2025-12-31 16:05", &pacific)
                .unwrap()
                .to_rfc3339(),
            "2026-01-01T00:05:00+00:00"
        );
        let first = parse_time("2026-11-01T01:30:00-07:00", &pacific).unwrap();
        let second = parse_time("2026-11-01T01:30:00-08:00", &pacific).unwrap();
        assert_eq!(second - first, chrono::Duration::hours(1));
        assert!(parse_time("now; whoami", &pacific).is_err());
    }

    #[test]
    fn pasted_windows_labels_distinguish_both_occurrences_of_the_repeated_hour() {
        let first = parse_time("2026-11-01 01:30:00 -07:00", &Utc).unwrap();
        let second = parse_time("2026-11-01 01:30:00 -08:00", &Utc).unwrap();
        assert_eq!(first.to_rfc3339(), "2026-11-01T08:30:00+00:00");
        assert_eq!(second - first, chrono::Duration::hours(1));
        assert!(LogRange::new(first, second).is_ok());
        assert!(LogRange::new(second, first).is_err());
    }

    #[test]
    fn uses_the_client_zone_for_winter_and_summer_across_midnight() {
        for utc in ["2026-01-01T00:05:00Z", "2026-07-01T00:05:00Z"] {
            let instant = DateTime::parse_from_rfc3339(utc).unwrap().to_utc();
            assert_eq!(parse_time(&edit_time(instant), &Local).unwrap(), instant);
            assert_eq!(parse_time(&local_label(instant), &Local).unwrap(), instant);
        }
    }
}
