use super::*;
use crate::app::health::inventory::saved_log::Entry;
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::timeline_report::{Correlation, CorrelationOutcome as Outcome},
};

const OPEN: &str = "Open another source at this time…";
const COMPARE: &str = "Compare all sources at this time";
const SAVE: &str = "Export SSH log source comparison as Markdown";
pub(super) const TITLE: &str = "SSH log source comparison";

pub enum Action {
    Compare(Arc<()>, usize),
    Loaded(Arc<()>, Result<Arc<Correlation>, String>),
    Back(Arc<()>),
    Open(Arc<()>, usize),
    Save(Arc<()>),
}

pub(in crate::app::health) struct Comparison {
    visit: Arc<()>,
    previous: Box<Browser>,
    phase: Phase,
}

enum Phase {
    Loading(Pending),
    Ready(Arc<Correlation>),
    Failed(String),
}

struct Pending(TransferCancel);

impl Drop for Pending {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

fn related(action: Action) -> Message {
    message(super::Action::Related(action))
}

pub(super) fn button(browser: &Browser, entry: usize, ctx: &ViewContext<TerminalApp>) -> View {
    let hit = &browser.report.timeline[entry];
    if entry_instant(hit).is_none() || browser.report.files.len() < 2 {
        return View::empty();
    }
    let sources: Vec<_> = browser
        .report
        .files
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != hit.file_index && browser.report.can_relink(*index))
        .map(|(index, source)| {
            let name = source.path.file_name().unwrap_or(source.path.as_os_str());
            let endpoint = source.endpoint.as_deref().unwrap_or_default();
            let label = format!(
                "{} · {} · Source {}",
                visible(&name.to_string_lossy(), 120),
                visible(endpoint, 100),
                index + 1
            );
            (index, label)
        })
        .collect();
    View::component::<RelatedMenu>(Input {
        visit: browser.visit.clone(),
        entry,
        sources,
        enabled: !browser.sources.busy(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    entry: usize,
    sources: Vec<(usize, String)>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.entry == other.entry
            && self.sources == other.sources
            && self.enabled == other.enabled
    }
}

struct RelatedMenu;

impl Component for RelatedMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let entry = input.entry;
        let sources = input.sources.clone();
        let mut items = vec![MenuItem::item("compare", COMPARE)];
        if !sources.is_empty() {
            items.push(MenuItem::separator("sources"));
        }
        items.extend(
            sources
                .iter()
                .map(|(index, label)| MenuItem::item(format!("source-{index}"), label)),
        );
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(OPEN)
            .is_enabled(input.enabled)
            .content(OPEN)
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    if label == COMPARE {
                        return related(Action::Compare(visit.clone(), entry));
                    }
                    sources.iter().find(|(_, name)| *name == label).map_or(
                        Message::ControlIdle,
                        |(source, _)| {
                            message(super::Action::OpenSourceAtTime(
                                visit.clone(),
                                entry,
                                *source,
                            ))
                        },
                    )
                }),
            ))
    }
}

impl Comparison {
    pub(super) fn save_action(
        &self,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        if !matches!(&self.phase, Phase::Ready(_)) {
            return None;
        }
        let visit = self.visit.clone();
        Some(
            title_tools::button(SAVE)
                .width(32.0)
                .height(32.0)
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| related(Action::Save(visit.clone()))))
                .content(
                    FontIcon::new()
                        .glyph("\u{e72d}")
                        .tooltip_with(title_tools::below(SAVE)),
                ),
        )
    }

    pub(super) fn back(&self, ctx: &ViewContext<TerminalApp>) -> (&'static str, Callback<()>) {
        let visit = self.visit.clone();
        (
            "Return to SSH log timeline",
            ctx.callback(move |_| related(Action::Back(visit.clone()))),
        )
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let report = match &self.phase {
            Phase::Loading(_) => return caption("Checking saved SSH log sources…").into(),
            Phase::Failed(error) => return caption(&visible(error, 700)).into(),
            Phase::Ready(report) => report,
        };
        let anchor = &report.anchor;
        let summary = format!("Timeline entry {} · {}", anchor.entry, anchor.timestamp);
        let mut rows = vec![KeyedView::new(
            "anchor",
            StackPanel::new().spacing(4.0).children((
                caption(&summary),
                caption(&visible(&anchor.text, 2048)).text_wrapping(TextWrapping::Wrap),
            )),
        )];
        for source in &report.sources {
            let name = source.path.file_name().unwrap_or(source.path.as_os_str());
            let number = source.file_index + 1;
            let mut details = vec![KeyedView::new(
                "name",
                caption(&format!(
                    "{} · Source {number}",
                    visible(&name.to_string_lossy(), 180)
                ))
                .text_wrapping(TextWrapping::Wrap),
            )];
            if let Some(endpoint) = &source.endpoint {
                details.push(KeyedView::new(
                    "endpoint",
                    caption(&format!("SSH {}", visible(endpoint, 140))),
                ));
            }
            match &source.outcome {
                Outcome::Matched {
                    line,
                    timestamp,
                    delta_ms,
                    text,
                    ..
                } => {
                    let visit = self.visit.clone();
                    let file_index = source.file_index;
                    details.extend([
                        KeyedView::new(
                            "entry",
                            caption(&format!("{timestamp} · +{delta_ms} ms · Line {line}")),
                        ),
                        KeyedView::new(
                            "excerpt",
                            caption(&visible(text, 2048))
                                .text_wrapping(TextWrapping::Wrap)
                                .is_text_selection_enabled(true),
                        ),
                        KeyedView::new(
                            "open",
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .automation_name(format!("Open matched line in source {number}"))
                                .on_click(ctx.callback(move |_| {
                                    related(Action::Open(visit.clone(), file_index))
                                }))
                                .content("Open matching line"),
                        ),
                    ]);
                }
                Outcome::NoEntry { latest_timestamp } => {
                    let status = if let Some(latest) = latest_timestamp {
                        format!("No later entry · Latest captured time {latest}")
                    } else {
                        "No timestamped entries".to_owned()
                    };
                    details.push(KeyedView::new(
                        "status",
                        caption(&status).text_wrapping(TextWrapping::Wrap),
                    ));
                }
                Outcome::Unavailable { error } => {
                    details.push(KeyedView::new(
                        "status",
                        caption(&format!("Source unavailable · {}", visible(error, 700)))
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
            }
            rows.push(KeyedView::new(
                format!("source-{}", source.file_index),
                StackPanel::new().spacing(4.0).keyed_children(details),
            ));
        }
        StackPanel::new().spacing(12.0).keyed_children(rows)
    }
}

impl TerminalApp {
    pub(super) fn health_timeline_related_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Compare(visit, index) => self.compare_timeline_sources(&visit, index, ctx),
            Action::Loaded(visit, result) => {
                if let Some(saved::ViewState::LogTimeline(State::Comparison(comparison))) =
                    &mut self.health.saved
                    && Arc::ptr_eq(&comparison.visit, &visit)
                    && matches!(&comparison.phase, Phase::Loading(pending) if !pending.0.is_cancelled())
                {
                    comparison.phase = match result {
                        Ok(report) => Phase::Ready(report),
                        Err(error) => Phase::Failed(error),
                    };
                }
            }
            Action::Back(visit) => {
                if matches!(
                    &self.health.saved,
                    Some(saved::ViewState::LogTimeline(State::Comparison(comparison)))
                        if Arc::ptr_eq(&comparison.visit, &visit)
                ) && let Some(saved::ViewState::LogTimeline(State::Comparison(comparison))) =
                    self.health.saved.take()
                {
                    let mut previous = comparison.previous;
                    previous.visit = Arc::new(());
                    previous.refresh_filter(ctx);
                    self.health.saved = Some(saved::ViewState::LogTimeline(State::Ready(previous)));
                }
            }
            Action::Open(visit, index) => self.open_compared_timeline_line(&visit, index, ctx),
            Action::Save(visit) => {
                if let Some(saved::ViewState::LogTimeline(State::Comparison(comparison))) =
                    &self.health.saved
                    && Arc::ptr_eq(&visit, &comparison.visit)
                    && let Phase::Ready(report) = &comparison.phase
                {
                    let report = report.clone();
                    self.begin_text_export(
                        text_export::Subject::SshLogSourceComparisonMarkdown,
                        move |file| report.write_markdown(BufWriter::new(file)),
                        ctx,
                    );
                }
            }
        }
    }

    fn compare_timeline_sources(
        &mut self,
        visit: &Arc<()>,
        index: usize,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::LogTimeline(State::Ready(browser))) = &self.health.saved else {
            return;
        };
        if !Arc::ptr_eq(visit, &browser.visit)
            || browser.selected != Some(index)
            || browser.sources.busy()
        {
            return;
        }
        let Some(entry) = NonZeroUsize::new(browser.report.entry_offset + index + 1) else {
            return;
        };
        let report = browser.report.clone();
        let Some(saved::ViewState::LogTimeline(State::Ready(previous))) = self.health.saved.take()
        else {
            return;
        };
        let visit = Arc::new(());
        let cancel = TransferCancel::default();
        self.health.saved = Some(saved::ViewState::LogTimeline(State::Comparison(Box::new(
            Comparison {
                visit: visit.clone(),
                previous,
                phase: Phase::Loading(Pending(cancel.clone())),
            },
        ))));
        let rejected = related(Action::Loaded(
            visit.clone(),
            Err("Timeline source lookup worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = report
                    .correlate_entry(entry, &cancel)
                    .map(Arc::new)
                    .map_err(|error| format!("{error:#}"));
                related(Action::Loaded(visit, result))
            },
            rejected,
        );
    }

    fn open_compared_timeline_line(
        &mut self,
        visit: &Arc<()>,
        index: usize,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::LogTimeline(State::Comparison(comparison))) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, &comparison.visit) {
            return;
        }
        let Phase::Ready(report) = &comparison.phase else {
            return;
        };
        let Some(source) = report.sources.get(index) else {
            return;
        };
        let Outcome::Matched { line, original, .. } = &source.outcome else {
            return;
        };
        let entry = Entry {
            archive: None,
            path: source.path.clone(),
            source: original.file.clone(),
            header: original.header.clone(),
            number: Some(*line),
            occurrence: None,
        };
        let requested = report.anchor.instant;
        let actual = original.instant;
        if let Some(saved::ViewState::LogTimeline(State::Comparison(comparison))) =
            self.health.saved.take()
        {
            self.inspect_log_timeline_comparison(comparison, entry, requested, actual, ctx);
        }
    }
}
