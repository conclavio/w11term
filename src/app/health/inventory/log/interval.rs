//! Local jumps within an SSH Health interval capture.
use super::*;
use crate::app::health::resource_history::saved_view::LogTimes;
use w11term::ssh::health::log_snapshot::text::leading_timestamp;

const NEAREST: &str = "Find nearest log entry…";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::app::health::inventory) enum Anchors {
    Samples(LogTimes),
    Inspections {
        before: DateTime<Utc>,
        after: DateTime<Utc>,
    },
}

impl Anchors {
    fn choices(self) -> Vec<(String, DateTime<Utc>)> {
        let choice = |label, instant: DateTime<Utc>, format: &str| {
            let local = instant.with_timezone(&chrono::Local);
            (format!("{label} · {}", local.format(format)), instant)
        };
        match self {
            Self::Samples(times) => {
                const FORMAT: &str = "%Y-%m-%d %H:%M:%S%.f %:z";
                let mut choices = vec![choice("Selected sample", times.selected, FORMAT)];
                if let Some(baseline) = times.baseline {
                    choices.push(choice("Pinned baseline", baseline, FORMAT));
                }
                choices
            }
            Self::Inspections { before, after } => {
                // Match the comparison labels, but seek to the exact receipt times.
                const FORMAT: &str = "%Y-%m-%d %H:%M:%S %:z";
                vec![
                    choice("Before", before, FORMAT),
                    choice("After", after, FORMAT),
                ]
            }
        }
    }

    fn offset(self, event: DateTime<Utc>) -> String {
        match self {
            Self::Samples(times) => {
                let mut label = distance(event - times.selected, "sample");
                if let Some(baseline) = times.baseline {
                    label.push_str(" · ");
                    label.push_str(&distance(event - baseline, "baseline"));
                }
                label
            }
            Self::Inspections { before, after } => format!(
                "{} · {}",
                distance(event - before, "first reading"),
                distance(event - after, "second reading")
            ),
        }
    }
}

impl Browser {
    pub(in crate::app::health::inventory) fn inspection_log(
        &self,
    ) -> Option<(&inspection::Inspection, Anchors)> {
        // Only the original bounded log and its single related journal can
        // refer to the pair. A failed edit still displays the loaded bounds.
        let range = self.history.loaded?;
        let original = if self.host_journal().is_some() {
            self.return_browser.as_deref()?
        } else {
            self
        };
        let ticket = original.comparison_ticket.as_ref()?;
        let inspection = original.return_browser.as_ref()?.inspection.as_ref()?;
        let (expected, anchors) = inspection.changes.log_window(ticket)?;
        (range == expected && original.history.loaded == Some(expected))
            .then_some((inspection, anchors))
    }
}

impl TerminalApp {
    pub(in crate::app) fn inspection_log_times(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        let Anchors::Inspections { before, after } = self.log_anchors()? else {
            return None;
        };
        Some((before, after))
    }

    pub(in crate::app::health::inventory) fn log_anchors(&self) -> Option<Anchors> {
        if self.health.saved.is_some() || self.health.sftp_review.is_some() {
            return None;
        }
        if let Some(times) = self.interval_log_times() {
            return Some(Anchors::Samples(times));
        }
        let browser = self.health.inventory.as_ref()?;
        browser
            .inspection_log()
            .map(|(_, anchors)| anchors)
            .or_else(|| browser.service_list_anchors())
    }
}

impl Document {
    pub(super) fn with_anchors(
        &self,
        navigation: View,
        times: Anchors,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                navigation,
                Border::new()
                    .grid_column(1)
                    .content(View::component::<TimeMenu>(Input {
                        times,
                        visit: self.visit(),
                        enabled: self.search.is_none()
                            && self.page_request.is_none()
                            && !self.results.visible,
                        sender: ctx.sender(),
                    })),
            ))
    }

    pub(super) fn event_offset(&self, line: usize) -> Option<String> {
        let at = self.event?.at;
        let time = leading_timestamp(self.line(line)?.as_bytes())?.to_utc();
        Some(distance(time - at, "event"))
    }

    pub(super) fn anchor_offset(&self, line: usize, times: Anchors) -> Option<String> {
        let event = leading_timestamp(self.line(line)?.as_bytes())?.to_utc();
        Some(times.offset(event))
    }
}

fn distance(delta: chrono::TimeDelta, anchor: &str) -> String {
    if delta.is_zero() {
        return format!("At {anchor} time");
    }
    let direction = if delta < chrono::TimeDelta::zero() {
        "before"
    } else {
        "after"
    };
    let ms = delta.num_milliseconds().unsigned_abs();
    let amount = match ms {
        0 => "<1 ms".to_owned(),
        1..1000 => format!("{ms} ms"),
        _ => {
            let seconds = format!("{}.{:03}", ms / 1000, ms % 1000);
            format!("{} s", seconds.trim_end_matches('0').trim_end_matches('.'))
        }
    };
    format!("{amount} {direction} {anchor}")
}

#[derive(Clone)]
struct Input {
    times: Anchors,
    visit: Arc<()>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.times == other.times
            && self.enabled == other.enabled
            && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct TimeMenu;

impl Component for TimeMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let choices = input.times.choices();
        let items: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(index, (name, _))| MenuItem::item(index, name))
            .collect();
        title_tools::button(NEAREST)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e823}")
                    .tooltip_with(title_tools::below(NEAREST)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    let Some((_, instant)) = choices.iter().find(|(name, _)| *name == label) else {
                        return Message::ControlIdle;
                    };
                    message(super::super::Action::Document(
                        visit.clone(),
                        Action::NearestSample(*instant),
                    ))
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;

    #[test]
    fn same_second_inspections_seek_and_measure_from_distinct_instants() {
        let before = DateTime::UNIX_EPOCH + TimeDelta::milliseconds(150);
        let after = before + TimeDelta::milliseconds(600);
        let anchors = Anchors::Inspections { before, after };
        let choices = anchors.choices();
        assert_eq!(choices.len(), 2);
        assert_ne!(choices[0].0, choices[1].0);
        assert_eq!((choices[0].1, choices[1].1), (before, after));
        assert_eq!(
            anchors.offset(before + TimeDelta::milliseconds(80)),
            "80 ms after first reading · 520 ms before second reading"
        );
    }

    #[test]
    fn offsets_keep_direction_and_subsecond_differences() {
        assert_eq!(distance(TimeDelta::zero(), "sample"), "At sample time");
        assert_eq!(
            distance(TimeDelta::microseconds(-750), "sample"),
            "<1 ms before sample"
        );
        assert_eq!(
            distance(TimeDelta::milliseconds(500), "sample"),
            "500 ms after sample"
        );
        assert_eq!(
            distance(TimeDelta::milliseconds(-10_050), "baseline"),
            "10.05 s before baseline"
        );
        assert_eq!(
            distance(TimeDelta::seconds(10), "baseline"),
            "10 s after baseline"
        );
    }
}
