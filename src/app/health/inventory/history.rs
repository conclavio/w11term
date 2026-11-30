use super::*;
use chrono::{DateTime, Local, LocalResult, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use std::{cell::RefCell, rc::Rc};

const INPUT_FORMAT: &str = "%Y-%m-%d %H:%M:%S";
const DISPLAY_FORMAT: &str = "%Y-%m-%d %H:%M:%S %:z";

#[derive(Clone)]
pub enum Action {
    Open,
    Cancel,
    Load,
    Recent,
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

    fn load(&mut self) -> Option<LogRange> {
        let result = (|| {
            let from = parse_time(&self.from, &Local).context("From")?;
            let before = parse_time(&self.before, &Local).context("Before")?;
            LogRange::new(from, before)
        })();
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
        let hint = "Enter Windows time as YYYY-MM-DD HH:MM or paste a timestamp with its offset.";
        // Apply native edits before Reactor renders another message or submits the range.
        StackPanel::new().spacing(5.0).children((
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
                    button("Load range", true, visit, Action::Load, ctx),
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
            Action::Load => {
                if let Some(range) = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.borrow_mut().load())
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

pub(super) fn range_caption(range: LogRange) -> TextBlock {
    let (from, before) = range.bounds();
    caption(&format!(
        "From {} · Before {}",
        local_label(from),
        local_label(before),
    ))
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
