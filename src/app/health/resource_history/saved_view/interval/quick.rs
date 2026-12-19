//! Compare against a measured neighbor without dragging across tiny buckets.
use super::*;

const LABEL: &str = "Compare intervals";

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    selected: Option<usize>,
    sampled: [bool; SLOTS],
    sender: LocalSender<Message>,
}

// A shell redraw should not dismiss the open flyout.
impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.selected == other.selected
            && self.sampled == other.sampled
    }
}

pub(super) fn menu(
    inspection: Inspection,
    sampled: [bool; SLOTS],
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<CompareMenu>(Input {
        visit: visit.clone(),
        selected: inspection.baseline.is_none().then_some(inspection.selected),
        sampled,
        sender: ctx.sender(),
    })
}

fn choices(sampled: &[bool], selected: usize) -> Vec<(usize, String)> {
    if sampled.get(selected) != Some(&true) {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut add = |label: &str, candidate: Option<usize>| {
        if let Some(index) = candidate {
            let seconds = index.abs_diff(selected) as u64 * POLL.as_secs();
            let direction = if index < selected { "earlier" } else { "later" };
            results.push((index, format!("{label} reading · {seconds} s {direction}")));
        }
    };
    let mut before = (0..selected).filter(|&i| sampled[i]);
    let mut after = (selected + 1..sampled.len()).filter(|&i| sampled[i]);
    add("Previous", before.next_back());
    add("Next", after.next());
    add("Earliest", before.next());
    add("Latest", after.next_back());
    results
}

struct CompareMenu;

impl Component for CompareMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let Some(selected) = input.selected else {
            return button("Clear the baseline to compare another pair", false);
        };
        let options = choices(&input.sampled, selected);
        if options.is_empty() {
            return button(
                "Select a reading in a history with at least two samples",
                false,
            );
        }
        let items: Vec<_> = options
            .iter()
            .map(|(i, name)| MenuItem::item(*i as u64, name))
            .collect();
        let visit = input.visit.clone();
        button(LABEL, true).menu(Menu::new(
            items,
            input.sender.callback(move |name: String| {
                let Some((other, _)) = options.iter().find(|(_, label)| *label == name) else {
                    return Message::ControlIdle;
                };
                Message::Health(Action::CompareSavedHistoryIntervals(
                    visit.clone(),
                    selected,
                    *other,
                ))
            }),
        ))
    }
}

fn button(tip: &str, enabled: bool) -> View {
    title_tools::button(LABEL)
        .width(20.0)
        .height(32.0)
        .is_enabled(enabled)
        .content(
            TextBlock::new()
                .text("▾")
                .tooltip_with(title_tools::below(tip)),
        )
}

impl Inspection {
    pub(in super::super) fn compare_readings(
        &mut self,
        selected: usize,
        other: usize,
        measured: impl Fn(usize) -> bool,
    ) -> bool {
        if self.selected != selected || self.baseline.is_some() || selected == other {
            return false;
        }
        if !measured(selected) || !measured(other) {
            return false;
        }
        self.baseline = Some(selected.min(other));
        self.selected = selected.max(other);
        self.full_range = false;
        self.changes_only = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_orders_readings_and_rejects_stale_or_missing_endpoints() {
        let measured = |index| matches!(index, 2 | 5);
        let mut inspection = Inspection {
            selected: 5,
            baseline: None,
            changes_only: false,
            full_range: false,
        };
        assert!(!inspection.compare_readings(2, 5, measured));
        assert!(!inspection.compare_readings(5, 5, measured));
        assert!(!inspection.compare_readings(5, 4, measured));
        assert!(inspection.compare_readings(5, 2, measured));
        assert_eq!((inspection.baseline, inspection.selected), (Some(2), 5));
        assert!(!inspection.compare_readings(5, 2, measured));
        inspection.baseline = None;
        inspection.selected = 2;
        assert!(inspection.compare_readings(2, 5, measured));
        assert_eq!((inspection.baseline, inspection.selected), (Some(2), 5));
        assert!(!inspection.full_range && !inspection.changes_only);
    }

    #[test]
    fn compare_skips_gaps_and_keeps_each_endpoint_once() {
        let samples = [true, false, true, true, false, true, false, true];
        let options = choices(&samples, 3);
        assert_eq!(
            options,
            [
                (2, "Previous reading · 5 s earlier".to_owned()),
                (5, "Next reading · 10 s later".to_owned()),
                (0, "Earliest reading · 15 s earlier".to_owned()),
                (7, "Latest reading · 20 s later".to_owned()),
            ]
        );
        assert!(choices(&samples, 1).is_empty());
        assert!(choices(&[true], 0).is_empty());
        assert_eq!(choices(&[true, false, true], 0).len(), 1);
        assert_eq!(choices(&[true, false, true], 2).len(), 1);
    }
}
