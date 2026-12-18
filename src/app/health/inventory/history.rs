use super::*;
use chrono::{DateTime, Local, LocalResult, SecondsFormat, TimeDelta, TimeZone, Utc};
use std::{cell::RefCell, rc::Rc};
use w11term::ssh::health::parse_log_time as parse_time;

const INPUT_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const DISPLAY_FORMAT: &str = "%Y-%m-%d %H:%M:%S %:z";

#[derive(Clone, Copy)]
pub enum Action {
    Open(Option<DateTime<Utc>>),
    Cancel,
    EditAround(bool),
    Load(Option<Preset>),
    Adjacent { origin: LogRange, target: LogRange },
    Recent,
}

#[derive(Clone, Copy)]
pub enum Preset {
    Last15Minutes,
    LastHour,
    Last24Hours,
    Today,
}

impl Action {
    const OPTIONS: [(Self, &'static str); 6] = [
        (Self::Load(Some(Preset::Last15Minutes)), "Last 15 minutes"),
        (Self::Load(Some(Preset::LastHour)), "Last hour"),
        (Self::Load(Some(Preset::Last24Hours)), "Last 24 hours"),
        (Self::Load(Some(Preset::Today)), "Today"),
        (Self::EditAround(true), "Around a timestamp…"),
        (Self::EditAround(false), "From and before…"),
    ];

    fn options(loaded: Option<LogRange>) -> Vec<(Self, &'static str)> {
        let mut choices = Vec::with_capacity(Self::OPTIONS.len() + 2);
        if let Some(origin) = loaded {
            for (target, label) in [
                (origin.previous_window(), "Previous time window"),
                (origin.next_window(), "Next time window"),
            ] {
                if let Some(target) = target {
                    choices.push((Self::Adjacent { origin, target }, label));
                }
            }
        }
        choices.extend(Self::OPTIONS);
        choices
    }
}

impl Preset {
    fn range(self, now: DateTime<Utc>, zone: &impl TimeZone) -> anyhow::Result<LogRange> {
        match self {
            Self::Last15Minutes => LogRange::last(now, TimeDelta::minutes(15)),
            Self::LastHour => LogRange::last(now, TimeDelta::hours(1)),
            Self::Last24Hours => LogRange::last(now, TimeDelta::hours(24)),
            Self::Today => LogRange::today(now, zone),
        }
    }
}

pub(super) struct Draft {
    from: String,
    before: String,
    around: bool,
    at: String,
    width: String,
    error: Option<String>,
}

impl Draft {
    pub(super) fn new(range: Option<LogRange>) -> Self {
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
            around: false,
            at: String::new(),
            width: "5m".into(),
            error: None,
        }
    }

    pub(super) fn load(
        &mut self,
        preset: Option<Preset>,
    ) -> Option<(LogRange, Option<DateTime<Utc>>)> {
        let mut event = None;
        let result = match preset {
            Some(preset) => preset.range(Utc::now(), &Local),
            None if self.around => (|| {
                let at = parse_time(&self.at, &Local).context("Event time")?;
                event = Some(at);
                let width = LogRange::parse_duration(self.width.trim())
                    .context("Use a positive duration such as 30s, 5m, 1h or 1d.")?;
                LogRange::centered_on(at, u64::try_from(width.num_seconds())?)
                    .context("The window around this timestamp falls outside supported dates")
            })(),
            None => (|| {
                let from = parse_time(&self.from, &Local).context("From")?;
                let before = parse_time(&self.before, &Local).context("Before")?;
                LogRange::new(from, before)
            })(),
        };
        match result {
            Ok(range) => Some((range, event)),
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                None
            }
        }
    }

    fn view(
        draft: &Rc<RefCell<Self>>,
        loaded: Option<LogRange>,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let choose_preset = visit.clone();
        let options = Action::options(loaded);
        let fields = if draft.borrow().around {
            [
                ("Event time", "Log event time"),
                ("Total duration (30s, 5m, 1h or 1d)", "Log window duration"),
            ]
        } else {
            [("From", "Log range from"), ("Before", "Log range before")]
        };
        StackPanel::new().spacing(5.0).children((
            ComboBox::new()
                .automation_name("Log range preset")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .placeholder_text("Quick range…")
                .items_source(options.iter().map(|&(_, label)| label))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index
                        .and_then(|index| options.get(index))
                        .map_or(Message::ControlIdle, |&(action, _)| {
                            send(&choose_preset, action)
                        })
                })),
            Self::fields(draft, fields),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Load range", true, visit, Action::Load(None), ctx),
                    button("Cancel", true, visit, Action::Cancel, ctx),
                )),
        ))
    }

    pub(super) fn fields(
        draft: &Rc<RefCell<Self>>,
        [(from_label, from_name), (before_label, before_name)]: [(&str, &str); 2],
    ) -> View {
        let from = draft.clone();
        let before = draft.clone();
        let draft = draft.borrow();
        let around = draft.around;
        // Apply native edits before Reactor renders another message or submits the range.
        StackPanel::new().spacing(5.0).children((
            caption("Enter Windows time as YYYY-MM-DD HH:MM or paste a timestamp with its offset."),
            caption(from_label),
            TextBox::new()
                .automation_name(from_name)
                .text(if around { &draft.at } else { &draft.from })
                .on_text_changed(move |value| {
                    let mut draft = from.borrow_mut();
                    if draft.around != around {
                        return;
                    }
                    if around {
                        draft.at = value;
                    } else {
                        draft.from = value;
                    }
                    draft.error = None;
                }),
            caption(before_label),
            TextBox::new()
                .automation_name(before_name)
                .text(if around { &draft.width } else { &draft.before })
                .on_text_changed(move |value| {
                    let mut draft = before.borrow_mut();
                    if draft.around != around {
                        return;
                    }
                    if around {
                        draft.width = value;
                    } else {
                        draft.before = value;
                    }
                    draft.error = None;
                }),
            draft
                .error
                .as_deref()
                .map_or_else(View::empty, |text| caption(text).into()),
        ))
    }
}

#[derive(Default)]
pub(super) struct History {
    draft: Option<Rc<RefCell<Draft>>>,
    pub(super) requested: Option<LogRange>,
    pub(super) event: Option<DateTime<Utc>>,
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
            Action::Open(event) if self.draft.is_none() => {
                let mut draft = Draft::new(self.requested.or(self.loaded));
                if let Some(event) = event {
                    draft.at = event_label(event);
                }
                self.draft = Some(Rc::new(RefCell::new(draft)));
            }
            Action::Cancel => self.draft = None,
            Action::EditAround(around) => {
                if let Some(draft) = &self.draft {
                    let mut draft = draft.borrow_mut();
                    draft.around = around;
                    draft.error = None;
                }
            }
            // Only the displayed capture is a valid anchor, even after a failed load.
            Action::Adjacent { origin, target }
                if self.draft.is_some() && self.loaded == Some(origin) =>
            {
                self.requested = Some(target);
                self.event = None;
                self.draft = None;
                return true;
            }
            Action::Load(preset) => {
                if let Some((range, event)) = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.borrow_mut().load(preset))
                {
                    self.requested = Some(range);
                    self.event = event;
                    self.draft = None;
                    return true;
                }
            }
            Action::Recent if self.loaded.is_some() || self.requested.is_some() => {
                self.draft = None;
                self.requested = None;
                self.event = None;
                return true;
            }
            _ => {}
        }
        false
    }

    pub(super) fn view(
        &self,
        browser: &Browser,
        save: View,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = &browser.visit;
        let available = !browser.pending();
        if let Some(draft) = &self.draft {
            return Draft::view(draft, self.loaded, visit, ctx);
        }
        let event = browser
            .log
            .as_ref()
            .and_then(log::Document::selected_timestamp);
        StackPanel::new().spacing(5.0).children((
            self.loaded
                .map_or_else(View::empty, |range| browser.range_with_journals(range, ctx)),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button("Time range…", available, visit, Action::Open(event), ctx),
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
        .on_click(ctx.callback(move |_| send(&visit, action)))
        .content(label)
}

fn event_label(instant: DateTime<Utc>) -> String {
    if instant.timestamp_subsec_nanos() == 0 {
        return local_label(instant);
    }
    // The query is bounded in seconds but the local lookup can distinguish
    // entries in the same second. Keep those digits in the editable value.
    instant
        .with_timezone(&Local)
        .to_rfc3339_opts(SecondsFormat::AutoSi, false)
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    fn instant(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text).unwrap().to_utc()
    }

    #[test]
    fn steps_from_the_visible_result_after_a_failed_request_and_ignores_stale_choices() {
        let range = LogRange::new(
            instant("2026-01-01T00:00:00Z"),
            instant("2026-01-01T00:01:00Z"),
        )
        .unwrap();
        assert_eq!(Action::options(None).len(), Action::OPTIONS.len());
        let initial = LogRange::new(
            DateTime::UNIX_EPOCH,
            DateTime::UNIX_EPOCH + TimeDelta::seconds(1),
        )
        .unwrap();
        assert_eq!(Action::options(Some(initial))[0].1, "Next time window");
        let choices = Action::options(Some(range));
        let mut history = History {
            loaded: Some(range),
            ..History::default()
        };
        assert!(!history.update(choices[0].0));
        assert!(!history.update(Action::Open(None)));
        assert!(history.update(choices[0].0));
        assert_eq!(history.requested, range.previous_window());
        assert_eq!(history.loaded, Some(range));
        assert!(!history.editing());
        assert!(!history.update(Action::Open(None)));
        assert!(history.update(choices[1].0));
        assert_eq!(history.requested, range.next_window());
        history.loaded = history.requested;
        assert!(!history.update(Action::Open(None)));
        assert!(!history.update(choices[0].0));
        assert!(history.editing());
        assert_eq!(history.requested, range.next_window());
    }

    #[test]
    fn highlighted_events_seed_only_new_drafts_and_keep_the_repeated_hour_distinct() {
        let mut history = History::default();
        for hour in [7, 8] {
            let at = instant(&format!("2026-11-01T01:30:00.999999-0{hour}:00"));
            assert!(!history.update(Action::Open(Some(at))));
            let draft = history.draft.clone().unwrap();
            assert!(!draft.borrow().around);
            assert_eq!(parse_time(&draft.borrow().at, &Local).unwrap(), at);
            assert!(!history.update(Action::EditAround(true)));
            assert!(history.update(Action::Load(None)));
            assert_eq!(history.requested, LogRange::around_sample(at));
            assert_eq!(history.event, Some(at));
            history.loaded = history.requested;
            assert!(!history.update(Action::Open(None)));
            assert!(history.update(Action::options(history.loaded)[0].0));
            assert!(history.event.is_none());
        }
        assert!(!history.update(Action::Open(None)));
        let draft = history.draft.clone().unwrap();
        assert!(draft.borrow().at.is_empty());
        draft.borrow_mut().at = "my edit".into();
        assert!(!history.update(Action::Open(Some(DateTime::UNIX_EPOCH))));
        assert_eq!(history.draft.as_ref().unwrap().borrow().at, "my edit");
    }

    #[test]
    fn editing_an_event_preserves_absolute_bounds_and_only_submits_a_valid_window() {
        let mut history = History::default();
        assert!(!history.update(Action::Open(None)));
        let draft = history.draft.clone().unwrap();
        draft.borrow_mut().from = "2026-01-01T00:01:02Z".to_owned();
        assert!(!history.update(Action::EditAround(true)));
        assert!(!history.update(Action::Load(None)));
        assert!(
            draft
                .borrow()
                .error
                .as_ref()
                .unwrap()
                .contains("Event time")
        );
        draft.borrow_mut().at = "2026-11-01 01:30:00 -08:00".into();
        assert_eq!(draft.borrow().width, "5m");
        draft.borrow_mut().width = "0s".into();
        assert!(!history.update(Action::Load(None)));
        assert!(history.requested.is_none());
        assert!(
            draft
                .borrow()
                .error
                .as_ref()
                .unwrap()
                .contains("positive duration")
        );
        assert!(!history.update(Action::EditAround(false)));
        assert_eq!(draft.borrow().from, "2026-01-01T00:01:02Z");
        assert!(!history.update(Action::EditAround(true)));
        draft.borrow_mut().width = "7s".into();
        assert!(history.update(Action::Load(None)));
        assert_eq!(
            history.requested.unwrap().bounds(),
            (
                instant("2026-11-01T09:29:57Z"),
                instant("2026-11-01T09:30:04Z")
            )
        );
        assert!(!history.editing());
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
