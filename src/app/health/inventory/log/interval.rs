//! Local jumps within an SSH Health interval capture.
use super::*;
use w11term::ssh::health::log_snapshot::text::leading_timestamp;

const NEAREST: &str = "Find nearest log entry…";

impl Document {
    pub(super) fn with_sample_times(
        &self,
        navigation: View,
        times: LogTimes,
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

    pub(super) fn sample_offset(&self, line: usize, times: LogTimes) -> Option<String> {
        let event = leading_timestamp(self.line(line)?.as_bytes())?.to_utc();
        let mut label = distance(event - times.selected, "sample");
        if let Some(baseline) = times.baseline {
            label.push_str(" · ");
            label.push_str(&distance(event - baseline, "baseline"));
        }
        Some(label)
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
    times: LogTimes,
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
        let choice = |label, instant: DateTime<Utc>| {
            let local = instant
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S%.f %:z");
            (format!("{label} · {local}"), instant)
        };
        let mut choices = vec![choice("Selected sample", input.times.selected)];
        if let Some(baseline) = input.times.baseline {
            choices.push(choice("Pinned baseline", baseline));
        }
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
