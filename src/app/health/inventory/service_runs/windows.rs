use super::*;
use chrono::Duration;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub(super) const BOTH: [Self; 2] = [Self::Before, Self::After];

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Edit {
    Open,
    Apply,
    Cancel,
    Recent,
}

#[derive(Clone, Copy)]
pub struct Preset {
    label: &'static str,
    seconds: i64,
}

impl Preset {
    pub(super) const OPTIONS: [Self; 4] = [
        Self {
            label: "First 30 seconds",
            seconds: 30,
        },
        Self {
            label: "First minute",
            seconds: 60,
        },
        Self {
            label: "First 5 minutes",
            seconds: 5 * 60,
        },
        Self {
            label: "First 15 minutes",
            seconds: 15 * 60,
        },
    ];

    pub(super) fn range(self, first: DateTime<Utc>) -> Option<LogRange> {
        let from = DateTime::from_timestamp(first.timestamp(), 0)?;
        let until = from.checked_add_signed(Duration::seconds(self.seconds))?;
        LogRange::new(from, until).ok()
    }

    pub(super) fn menu(
        visit: &Arc<()>,
        enabled: [bool; Self::OPTIONS.len()],
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        View::component::<PresetMenu>(PresetInput {
            visit: visit.clone(),
            enabled,
            sender: ctx.sender(),
        })
    }
}

#[derive(Clone)]
struct PresetInput {
    visit: Arc<()>,
    enabled: [bool; Preset::OPTIONS.len()],
    sender: LocalSender<Message>,
}

impl PartialEq for PresetInput {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct PresetMenu;

impl Component for PresetMenu {
    type Input = PresetInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        const LABEL: &str = "Match run windows…";
        let visit = input.visit.clone();
        let presets = Preset::OPTIONS
            .into_iter()
            .zip(input.enabled)
            .filter_map(|(preset, enabled)| enabled.then_some(preset));
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(input.enabled.contains(&true))
            .content(LABEL)
            .menu(Menu::new(
                presets
                    .clone()
                    .map(|preset| MenuItem::item(preset.label, preset.label)),
                input.sender.callback(move |label: String| {
                    let Some(preset) = presets.clone().find(|preset| preset.label == label) else {
                        return Message::ControlIdle;
                    };
                    message(Action::EditServiceRunComparison(
                        visit.clone(),
                        Change::MatchWindows(preset),
                    ))
                }),
            ))
    }
}

#[derive(Default)]
pub(super) struct Window {
    range: Option<LogRange>,
    draft: Option<Rc<RefCell<history::Draft>>>,
}

impl Window {
    pub fn range(&self) -> Option<LogRange> {
        self.range
    }

    pub(super) fn set_range(&mut self, range: LogRange) {
        self.range = Some(range);
    }

    pub fn editing(&self) -> bool {
        self.draft.is_some()
    }

    pub fn update(&mut self, edit: Edit, initial: Option<LogRange>) {
        match edit {
            Edit::Open if self.draft.is_none() => {
                self.draft = Some(Rc::new(RefCell::new(history::Draft::new(
                    self.range.or(initial),
                ))));
            }
            Edit::Apply => {
                let range = self
                    .draft
                    .as_ref()
                    .and_then(|draft| draft.borrow_mut().load(None));
                if let Some(range) = range {
                    self.range = Some(range);
                    self.draft = None;
                }
            }
            Edit::Cancel => self.draft = None,
            Edit::Recent if self.draft.is_none() => self.range = None,
            _ => {}
        }
    }

    pub fn view(
        &self,
        side: Side,
        available: bool,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let label = side.label();
        let button = |text: String, enabled, edit| {
            let visit = visit.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    message(Action::EditServiceRunComparison(
                        visit.clone(),
                        Change::Window(side, edit),
                    ))
                }))
                .content(text)
        };
        if let Some(draft) = &self.draft {
            return StackPanel::new().spacing(5.0).children((
                history::Draft::fields(
                    draft,
                    [
                        ("From (inclusive)", &format!("{label} window from")),
                        ("Until (exclusive)", &format!("{label} window until")),
                    ],
                ),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        button(format!("Apply {label} window"), true, Edit::Apply),
                        button(format!("Cancel {label} window"), true, Edit::Cancel),
                    )),
            ));
        }
        StackPanel::new().spacing(4.0).children((
            self.range
                .map_or_else(View::empty, |range| history::range_caption(range).into()),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    button(format!("{label} time window…"), available, Edit::Open),
                    self.range.map_or_else(View::empty, |_| {
                        button(
                            format!("Use recent {label} entries"),
                            available,
                            Edit::Recent,
                        )
                    }),
                )),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_use_elapsed_seconds_from_the_first_listed_second() {
        let first = DateTime::parse_from_rfc3339("2026-11-01T01:59:55.012345-07:00")
            .unwrap()
            .to_utc();
        for (preset, seconds) in Preset::OPTIONS.into_iter().zip([30, 60, 300, 900]) {
            let (from, until) = preset.range(first).unwrap().bounds();
            assert_eq!(from.timestamp(), first.timestamp());
            assert_eq!(from.timestamp_subsec_nanos(), 0);
            assert_eq!(until.signed_duration_since(from).num_seconds(), seconds);
        }
    }

    #[test]
    fn preset_rejects_a_window_outside_the_supported_calendar() {
        let first = DateTime::parse_from_rfc3339("9999-12-31T23:59:20Z")
            .unwrap()
            .to_utc();
        assert!(Preset::OPTIONS[0].range(first).is_some());
        assert!(Preset::OPTIONS[1].range(first).is_none());
    }
}
