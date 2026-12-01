use super::discovery::ViewState;
use super::*;

const SUGGESTION_LIMIT: usize = 50;
const SUGGESTION_SEPARATOR: &str = " · ";

pub(super) fn view(
    request: PairRequest,
    draft: &Arc<Mutex<Draft>>,
    suggestions: ViewState,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<PairControls>(Input {
        request,
        draft: draft.clone(),
        suggestions,
        enabled,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    request: PairRequest,
    draft: Arc<Mutex<Draft>>,
    suggestions: ViewState,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        let (left, right) = (&self.request, &other.request);
        Arc::ptr_eq(&left.visit, &right.visit)
            && left.same_selection(right)
            && self.enabled == other.enabled
            && self.suggestions == other.suggestions
    }
}

enum Edit {
    Source(Option<usize>),
    Unit(String),
    Severity(Option<usize>),
}

#[derive(Default)]
pub(in crate::app::health::history_comparison) struct Draft {
    service: bool,
    unit: String,
    severity: JournalSeverity,
}

struct PairControls(Arc<Mutex<Draft>>);

impl Component for PairControls {
    type Input = Input;
    type Message = Edit;

    fn create(input: &Input, _: &ComponentContext<Self>) -> Self {
        Self(input.draft.clone())
    }

    fn input_changed(&mut self, input: &Input, _: &ComponentContext<Self>) {
        self.0 = input.draft.clone();
    }

    fn update(&mut self, message: Edit, _: &ComponentContext<Self>) {
        let mut draft = self.0.lock().expect("peak journal settings");
        match message {
            Edit::Source(Some(index)) => draft.service = index == 1,
            Edit::Source(None) => {}
            Edit::Unit(unit) => draft.unit = unit,
            Edit::Severity(index) => {
                if let Some(value) = index.and_then(|index| JournalSeverity::OPTIONS.get(index)) {
                    draft.severity = *value;
                }
            }
        }
    }

    fn view(&self, input: &Input, ctx: &mut ViewContext<Self>) -> View {
        let draft = self.0.lock().expect("peak journal settings");
        let unit = draft.service.then(|| draft.unit.trim());
        let severity = draft.severity;
        let valid = unit.is_none_or(|unit| {
            journal_options(Some(unit), severity, None, None)
                .validate()
                .is_ok()
        });
        let fields = if draft.service {
            StackPanel::new().spacing(3.0).children((
                TextBox::new()
                    .automation_name("Peak journal service unit")
                    .placeholder_text("Service unit, e.g. worker.service")
                    .text(&draft.unit)
                    .on_text_changed(ctx.callback(Edit::Unit)),
                self.suggestions(input, draft.unit.trim(), ctx),
                if !valid && unit.is_some_and(|unit| !unit.is_empty()) {
                    caption("Enter an exact systemd service instance.").into()
                } else {
                    View::empty()
                },
            ))
        } else {
            View::empty()
        };
        let request = input.request.clone();
        let unit = unit.map(str::to_owned);
        StackPanel::new().spacing(4.0).children((
            ComboBox::new()
                .automation_name("Peak journal source")
                .items_source(["System journal", "Service journal"])
                .selected_index(Some(usize::from(draft.service)))
                .on_selection_changed(ctx.callback(Edit::Source)),
            fields,
            ComboBox::new()
                .automation_name("Peak journal severity")
                .items_source(JournalSeverity::OPTIONS.map(JournalSeverity::label))
                .selected_index(
                    JournalSeverity::OPTIONS
                        .iter()
                        .position(|value| *value == severity),
                )
                .is_enabled(input.enabled)
                .on_selection_changed(ctx.callback(Edit::Severity)),
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .style(ButtonStyle::Subtle)
                .is_enabled(input.enabled && valid)
                .on_click(input.sender.callback(move |_| {
                    message(Action::ComparePeakJournals(
                        request.clone(),
                        unit.clone(),
                        severity,
                    ))
                }))
                .content("Compare peak journals"),
        ))
    }
}

impl PairControls {
    fn suggestions(&self, input: &Input, query: &str, ctx: &ViewContext<Self>) -> View {
        let request = input.request.clone();
        let loading = input.suggestions == ViewState::Loading;
        let find = Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .is_enabled(input.enabled && !loading)
            .on_click(
                input
                    .sender
                    .callback(move |_| message(Action::FindPeakServices(request.clone()))),
            )
            .content("Find services in peak windows");
        let result: View = match &input.suggestions {
            ViewState::Idle => View::empty(),
            ViewState::Loading => caption("Reading services from both peak windows…").into(),
            ViewState::Ready(scan) => {
                let query = query.to_ascii_lowercase();
                let mut matches = scan
                    .units
                    .iter()
                    .filter(|(unit, _)| unit.to_ascii_lowercase().contains(&query));
                let choices: Vec<_> = matches.by_ref().take(SUGGESTION_LIMIT).collect();
                let more = matches.next().is_some();
                let picker: View = if choices.is_empty() {
                    let status = if scan.units.is_empty() {
                        "No service names found in the available journal entries."
                    } else {
                        "No discovered services match this text."
                    };
                    caption(status).into()
                } else {
                    let items = choices.into_iter().map(|(unit, side)| {
                        MenuItem::item(unit.as_str(), format!("{unit}{SUGGESTION_SEPARATOR}{side}"))
                    });
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .style(ButtonStyle::Subtle)
                        .content("Services found in peak windows")
                        .menu(Menu::new(
                            items,
                            ctx.callback(|label: String| {
                                let unit = label
                                    .split_once(SUGGESTION_SEPARATOR)
                                    .map_or(label.as_str(), |(unit, _)| unit);
                                Edit::Unit(unit.to_owned())
                            }),
                        ))
                };
                StackPanel::new().spacing(3.0).keyed_children(
                    std::iter::once(KeyedView::new("picker", picker))
                        .chain(more.then(|| {
                            KeyedView::new("limit", caption("Type to narrow the service list."))
                        }))
                        .chain(scan.notices.iter().enumerate().map(|(index, notice)| {
                            KeyedView::new(format!("notice-{index}"), caption(notice))
                        })),
                )
            }
        };
        StackPanel::new().spacing(3.0).children((find, result))
    }
}
