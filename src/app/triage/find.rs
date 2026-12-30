//! Report-wide, local search. Only the current query may move the viewer.
use super::*;
use crate::ui_timer::RetryTimer;
use w11term::triage_search::{Hit, Scope as SearchScope, search_in};

mod pins;
pub(in crate::app) use pins::match_excerpt;

pub enum Event {
    Open(Weak<TriageReport>),
    Query(Arc<()>, String),
    Check(Arc<()>, Option<usize>),
    Stream(Arc<()>, Option<Stream>),
    Start(Arc<()>),
    Ready(Arc<()>, Result<Vec<Hit>, String>),
    Step(Arc<()>, bool),
    Inspect(Arc<()>, Hit),
    InspectPin(Arc<()>, Hit),
    TogglePin(Arc<()>, Arc<()>, Hit),
    RemovePin(Arc<()>, Hit),
    ExpandPins(Arc<()>, bool),
    CopyPins(Arc<()>),
    Close(Arc<()>),
}

fn send(event: Event) -> Message {
    message(Action::Find(event))
}

#[derive(Default)]
pub(super) struct Search {
    pub(super) id: u64,
    // Editing retains the field identity but retires navigation callbacks
    // and work from the previous query, including repeats of the same text.
    field: Arc<()>,
    revision: Arc<()>,
    query: String,
    scope: SearchScope,
    timer: Option<RetryTimer>,
    searching: bool,
    status: String,
    hits: Vec<Hit>,
    current: usize,
    pins: pins::Pins,
}

// A pin can be in another check, even with no match for the current query.
pub(super) struct Visit {
    pub(super) inspected: Hit,
    search: Search,
    sample: usize,
    offsets: [usize; 2],
}

impl Search {
    pub(super) fn hit(&self) -> Option<Hit> {
        self.hits.get(self.current).copied()
    }

    pub(super) fn close(&self) -> Message {
        send(Event::Close(self.field.clone()))
    }

    fn edit(&mut self, value: String) {
        self.query = value;
        self.restart();
    }

    fn restart(&mut self) {
        self.revision = Arc::new(());
        self.timer = None;
        self.current = 0;
        self.hits = Vec::new();
        self.searching = !self.query.trim().is_empty();
        self.status = if self.searching {
            "Searching…".into()
        } else {
            String::new()
        };
    }

    fn finish(&mut self, revision: &Arc<()>, result: Result<Vec<Hit>, String>) -> bool {
        if !Arc::ptr_eq(revision, &self.revision) {
            return false;
        }
        self.searching = false;
        self.status = match result {
            Err(error) => error,
            Ok(hits) if hits.is_empty() => "No matching lines".into(),
            Ok(hits) => {
                self.hits = hits;
                String::new()
            }
        };
        true
    }

    fn step(&mut self, revision: &Arc<()>, next: bool) -> bool {
        let n = self.hits.len();
        if n == 0 || !Arc::ptr_eq(revision, &self.revision) {
            return false;
        }
        self.current = if next {
            self.current + 1
        } else {
            self.current + n - 1
        } % n;
        true
    }

    pub(super) fn fields(
        &self,
        report: &TriageReport,
        actions: SearchActions,
        fields: &mut Vec<KeyedView>,
        ctx: &ViewContext<TerminalApp>,
    ) {
        let field = self.field.clone();
        let close = self.field.clone();
        let button = |label: &'static str, glyph: &'static str, next: bool| {
            let revision = self.revision.clone();
            title_tools::button(label)
                .is_enabled(self.hits.len() > 1)
                .on_click(ctx.callback(move |_| send(Event::Step(revision.clone(), next))))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(label))
        };
        fields.push(KeyedView::new(
            "triage-find",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    TextBox::new()
                        .automation_name("Search triage output")
                        .automation_id(crate::input::TRIAGE_SEARCH_TAG)
                        .placeholder_text("Find in report")
                        .text(&self.query)
                        .on_text_changed(
                            ctx.callback(move |text| send(Event::Query(field.clone(), text))),
                        ),
                    StackPanel::new()
                        .grid_column(1)
                        .orientation(Orientation::Horizontal)
                        .children((
                            button("Previous triage match", "\u{e70e}", false),
                            button("Next triage match", "\u{e70d}", true),
                            title_tools::button("Close triage search")
                                .on_click(ctx.callback(move |_| send(Event::Close(close.clone()))))
                                .content(FontIcon::new().glyph("\u{e711}"))
                                .tooltip_with(title_tools::below(if self.pins.hits.is_empty() {
                                    "Close triage search"
                                } else {
                                    "Close search and clear pinned matches"
                                })),
                        )),
                )),
        ));
        let checks = self.field.clone();
        let streams = self.field.clone();
        let samples = &report.collection.samples;
        let check = self.scope.sample.map_or(0, |i| i + 1);
        let outputs = [None, Some(Stream::Stdout), Some(Stream::Stderr)];
        let stream = outputs.iter().position(|&s| s == self.scope.stream);
        fields.push(KeyedView::new(
            "triage-find-scope",
            Grid::new()
                .columns([GridLength::STAR, GridLength::STAR])
                .column_spacing(6.0)
                .children((
                    ComboBox::new()
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .automation_name("Triage search check")
                        .items_source(
                            std::iter::once("All checks")
                                .chain(samples.iter().map(|sample| sample.id.as_str())),
                        )
                        .selected_index(check)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .filter(|&i| i != check)
                                .map_or(Message::ControlIdle, |i| {
                                    send(Event::Check(checks.clone(), i.checked_sub(1)))
                                })
                        })),
                    ComboBox::new()
                        .grid_column(1)
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .automation_name("Triage search stream")
                        .items_source(["All output", "stdout", "stderr"])
                        .selected_index(stream)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .filter(|i| Some(*i) != stream)
                                .and_then(|i| outputs.get(i))
                                .map_or(Message::ControlIdle, |&choice| {
                                    send(Event::Stream(streams.clone(), choice))
                                })
                        })),
                )),
        ));
        if let Some(hit) = self.hit() {
            let sample = &report.collection.samples[hit.sample()];
            let mut stream = hit.stream().to_owned();
            if stream == "stdout"
                && let Some(source) = sample.fallback_source()
            {
                stream.push_str(&format!(" · {source}"));
            }
            let revision = self.revision.clone();
            let inspect = "Inspect triage match";
            fields.push(KeyedView::new(
                "find-position",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap)
                            .text(format!(
                                "{} of {} · {} · {} line {}",
                                self.current + 1,
                                self.hits.len(),
                                sample.id,
                                stream,
                                hit.line()
                            )),
                        StackPanel::new()
                            .grid_column(1)
                            .orientation(Orientation::Horizontal)
                            .children((
                                title_tools::button(inspect)
                                    .on_click(ctx.callback(move |_| {
                                        send(Event::Inspect(revision.clone(), hit))
                                    }))
                                    .content(FontIcon::new().glyph("\u{e8a5}"))
                                    .tooltip_with(title_tools::below(
                                        "Inspect this match with nearby lines",
                                    )),
                                self.pins
                                    .toggle_button(report, hit, self.revision.clone(), ctx),
                                actions.current.unwrap_or_else(View::empty),
                            )),
                    )),
            ));
            fields.push(KeyedView::new(
                "find-excerpt",
                Border::new()
                    .background(Color::rgb(36, 66, 89))
                    .padding(Thickness::uniform(8.0))
                    .content(
                        TextBlock::new()
                            .text(hit.excerpt(report))
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                    ),
            ));
        } else {
            fields.push(detail(
                "find-position",
                if self.status.is_empty() {
                    "Search original output and errors · Ignore case"
                } else {
                    self.status.as_str()
                },
            ));
        }
        if !self.pins.hits.is_empty() {
            fields.push(self.pins.list(report, actions.pins, !self.searching, ctx));
            if let Some(note) = self.pins.feedback {
                fields.push(detail("pins-feedback", note));
            }
        }
    }
}

pub(super) fn button(owner: Weak<TriageReport>, ctx: &ViewContext<TerminalApp>) -> View {
    let label = "Find in triage report";
    title_tools::button(label)
        .on_click(ctx.callback(move |_| send(Event::Open(owner.clone()))))
        .content(FontIcon::new().glyph("\u{e721}"))
        .tooltip_with(title_tools::below(label))
}

impl Panel {
    pub(in crate::app) fn search_key(&mut self, id: u64, forward: Option<bool>) {
        if self.keyboard_search() != Some(SearchField::TriageSearch(id)) {
            return;
        }
        let Some(next) = forward else {
            self.search = None;
            return;
        };
        if let Some(state) = &mut self.search
            && state.step(&state.revision.clone(), next)
        {
            self.reveal_match();
        }
    }

    pub(in crate::app) fn search_match(&self) -> Option<(Weak<()>, Hit)> {
        let (_, sample, None) = self.report_selection()? else {
            return None;
        };
        let state = self.search.as_ref()?;
        let hit = state.hit()?;
        (sample == hit.sample()).then(|| (Arc::downgrade(&state.revision), hit))
    }

    pub(in crate::app) fn pinned_matches(&self) -> Option<(Weak<()>, &[Hit])> {
        let (_, _, None) = self.report_selection()? else {
            return None;
        };
        let pins = &self.search.as_ref()?.pins;
        (!pins.hits.is_empty()).then(|| (Arc::downgrade(&pins.revision), pins.hits.as_slice()))
    }

    fn inspect_match(&mut self, revision: &Arc<()>, hit: Hit) {
        let Some((owner, current)) = self.search_match() else {
            return;
        };
        if !owner.ptr_eq(&Arc::downgrade(revision)) || hit != current {
            return;
        }
        self.visit_match(hit);
    }

    fn inspect_pin(&mut self, revision: &Arc<()>, hit: Hit) {
        let Some((owner, pins)) = self.pinned_matches() else {
            return;
        };
        if !owner.ptr_eq(&Arc::downgrade(revision)) || !pins.contains(&hit) {
            return;
        }
        // Wait for the current worker to settle before suspending its search.
        if self.search.as_ref().is_some_and(|search| !search.searching) {
            self.visit_match(hit);
        }
    }

    fn visit_match(&mut self, hit: Hit) {
        let focus = if hit.stream() == "stderr" {
            Focus::Stderr(hit.line())
        } else {
            Focus::Stdout(hit.line())
        };
        let Some(search) = self.search.take() else {
            return;
        };
        let visit = Visit {
            inspected: hit,
            search,
            sample: self.sample,
            offsets: self.output_pages.each_ref().map(pages::Pages::offset),
        };
        if hit.sample() == self.sample {
            self.focus_line(Some(focus));
        } else {
            self.select_sample(hit.sample(), Some(focus));
        }
        if let Some(source) = &mut self.source {
            source.search = Some(Box::new(visit));
        }
    }

    pub(super) fn back_to_sample(&mut self) {
        if self.restore_cpu_reading() || self.restore_finding() {
            return;
        }
        if let Some(visit) = self.source.take().and_then(|source| source.search) {
            let Visit {
                mut search,
                sample,
                offsets,
                ..
            } = *visit;
            // Retire the field, button and keyboard callbacks from before inspection.
            search.id = log_text::next_view_id();
            search.field = Arc::new(());
            search.revision = Arc::new(());
            search.pins.revision = Arc::new(());
            if self.sample != sample {
                self.select_sample(sample, None);
            }
            for (pages, offset) in self.output_pages.iter_mut().zip(offsets) {
                pages.reveal(offset);
            }
            self.search = Some(search);
        }
    }

    pub(super) fn find_event(&mut self, event: Event, ctx: &ComponentContext<TerminalApp>) {
        let Some((report, _, None | Some(Focus::Finding { .. }))) = self.report_selection() else {
            return;
        };
        let report = report.clone();
        if let Event::Open(owner) = event {
            if owner.ptr_eq(&Arc::downgrade(&report)) && self.search.is_none() {
                self.search = Some(Search {
                    id: log_text::next_view_id(),
                    ..Search::default()
                });
            }
            return;
        }
        if let Event::Inspect(revision, hit) = event {
            self.inspect_match(&revision, hit);
            return;
        }
        if let Event::InspectPin(revision, hit) = event {
            self.inspect_pin(&revision, hit);
            return;
        }
        let Some(state) = self.search.as_mut() else {
            return;
        };
        match event {
            Event::Close(field) if Arc::ptr_eq(&field, &state.field) => {
                self.search = None;
                return;
            }
            Event::TogglePin(query, pins, hit)
                if Arc::ptr_eq(&query, &state.revision) && state.hit() == Some(hit) =>
            {
                state.pins.toggle(&report, &pins, hit);
                return;
            }
            Event::RemovePin(pins, hit) => {
                state.pins.remove(&pins, hit);
                return;
            }
            Event::ExpandPins(pins, show) if Arc::ptr_eq(&pins, &state.pins.revision) => {
                state.pins.expanded = show;
                return;
            }
            Event::CopyPins(pins) if Arc::ptr_eq(&pins, &state.pins.revision) => {
                state.pins.copy(&report);
                return;
            }
            Event::Check(field, sample)
                if Arc::ptr_eq(&field, &state.field)
                    && sample != state.scope.sample
                    && sample.is_none_or(|i| i < report.collection.samples.len()) =>
            {
                state.scope.sample = sample;
                state.restart();
            }
            Event::Stream(field, stream)
                if Arc::ptr_eq(&field, &state.field) && stream != state.scope.stream =>
            {
                state.scope.stream = stream;
                state.restart();
            }
            Event::Query(field, text)
                if Arc::ptr_eq(&field, &state.field) && state.query != text =>
            {
                state.edit(text);
                if state.query.trim().is_empty() {
                    return;
                }
                let sender = ctx.sender();
                let revision = state.revision.clone();
                state.timer = RetryTimer::new(move || {
                    sender.send(send(Event::Start(revision.clone())));
                })
                .ok();
                if state.timer.is_some() {
                    return;
                }
                // If Windows cannot allocate a debounce timer, still search.
            }
            Event::Start(revision)
                if Arc::ptr_eq(&revision, &state.revision) && state.timer.is_some() =>
            {
                state.timer = None;
            }
            Event::Ready(revision, result) => {
                if state.finish(&revision, result) {
                    self.reveal_match();
                }
                return;
            }
            Event::Step(revision, next) => {
                if state.step(&revision, next) {
                    self.reveal_match();
                }
                return;
            }
            _ => return,
        }
        if state.query.trim().is_empty() {
            return;
        }
        let filters = state.scope;
        let query = state.query.clone();
        let revision = Arc::downgrade(&state.revision);
        let rejected = send(Event::Ready(
            state.revision.clone(),
            Err("Search worker unavailable. Edit the query to retry.".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = search_in(&report, &query, filters)
                    .map(|hits| {
                        hits.take_while(|_| !scope.is_cancelled() && revision.strong_count() > 0)
                            .collect()
                    })
                    .map_err(|error| error.to_string());
                revision
                    .upgrade()
                    .map_or(Message::ControlIdle, |id| send(Event::Ready(id, result)))
            },
            rejected,
        );
    }

    fn reveal_match(&mut self) {
        let Some(state) = self.search.take() else {
            return;
        };
        if let Some(&hit) = state.hits.get(state.current) {
            if self.sample != hit.sample() {
                self.select_sample(hit.sample(), None);
            }
            self.source = None;
            self.output_pages[usize::from(hit.stream() == "stderr")].reveal(hit.offset());
        }
        self.search = Some(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspecting_a_pin_uses_its_own_long_line_and_returns_to_the_other_match() {
        let report = Arc::new(crate::app::triage::tests::process_report(
            &format!("{}needle\n", "α".repeat(5000)),
            None,
        ));
        let pinned = w11term::triage_search::search(&report, "needle")
            .unwrap()
            .next()
            .unwrap();
        let other = w11term::triage_search::search(&report, "240")
            .unwrap()
            .next()
            .unwrap();
        let mut panel = Panel {
            open: true,
            ..Default::default()
        };
        panel.load_report(report.clone(), None, None);
        let mut state = Search::default();
        state
            .pins
            .toggle(&report, &state.pins.revision.clone(), pinned);
        state.pins.expanded = true;
        let revision = state.pins.revision.clone();
        state.edit("240".into());
        let query = state.revision.clone();
        panel.search = Some(state);
        panel.inspect_pin(&revision, pinned);
        assert!(panel.source.is_none(), "do not strand a pending search");
        assert!(
            panel
                .search
                .as_mut()
                .unwrap()
                .finish(&query, Ok(vec![other]))
        );
        panel.reveal_match();
        panel.inspect_pin(&revision, other);
        assert!(panel.source.is_none(), "an unpinned row has no pin action");
        panel.inspect_pin(&revision, pinned);
        assert_eq!(panel.sample, pinned.sample());
        let target = panel.visible_lines().unwrap();
        assert!(
            panel
                .quote_visible_lines(&target)
                .unwrap()
                .text
                .contains("needle")
        );
        panel.back_to_sample();
        assert_eq!(panel.search_match().unwrap().1, other);
        assert!(panel.search.as_ref().unwrap().pins.expanded);
        assert_eq!(panel.sample, other.sample());
        panel.inspect_pin(&revision, pinned);
        assert!(panel.source.is_none(), "old pin callback survived Back");
        assert!(panel.quote_visible_lines(&target).is_none());
    }

    #[test]
    fn pin_back_restores_both_stream_pages_even_without_an_active_match() {
        let mut report = crate::app::triage::tests::process_report(&"first\n".repeat(500), None);
        report.collection.samples[0].stderr.text = "error\n".repeat(500);
        let report = Arc::new(report);
        let pinned = w11term::triage_search::search(&report, "240")
            .unwrap()
            .next()
            .unwrap();
        let mut panel = Panel {
            open: true,
            ..Default::default()
        };
        panel.load_report(report.clone(), None, None);
        panel.output_pages[0].reveal(2600);
        panel.output_pages[1].reveal(1300);
        let offsets = panel.output_pages.each_ref().map(pages::Pages::offset);
        assert!(offsets[0] > offsets[1] && offsets[1] > 0);
        let mut state = Search::default();
        state
            .pins
            .toggle(&report, &state.pins.revision.clone(), pinned);
        let revision = state.pins.revision.clone();
        panel.search = Some(state);
        panel.inspect_pin(&revision, pinned);
        assert_eq!(panel.sample, 1);
        panel.back_to_sample();
        assert_eq!(panel.sample, 0);
        assert_eq!(
            panel.output_pages.each_ref().map(pages::Pages::offset),
            offsets
        );
        assert_eq!(panel.pinned_matches().unwrap().1, &[pinned]);
        assert!(panel.search_match().is_none());
    }

    #[test]
    fn editing_the_same_query_again_retires_stale_worker_replies() {
        let mut search = Search::default();
        search.edit("pid".into());
        let old = search.revision.clone();
        search.edit("disk".into());
        search.edit("pid".into());
        assert!(!search.finish(&old, Err("old failure".into())));
        assert!(!search.finish(&old, Ok(Vec::new())));
        assert_eq!(search.status, "Searching…");
        let current = search.revision.clone();
        assert!(search.finish(&current, Ok(Vec::new())));
        assert_eq!(search.status, "No matching lines");
        assert!(!search.step(&current, true));
    }

    #[test]
    fn changing_search_scope_keeps_the_literal_but_retires_pending_results() {
        let mut state = Search::default();
        state.edit("pid".into());
        let old = state.revision.clone();
        let field = state.field.clone();
        state.scope.sample = Some(4);
        state.restart();
        let check_only = state.revision.clone();
        state.scope.stream = Some(Stream::Stderr);
        state.restart();
        assert!(Arc::ptr_eq(&field, &state.field));
        assert!(!state.finish(&old, Ok(Vec::new())));
        assert!(!state.finish(&check_only, Err("stale".into())));
        assert_eq!(state.status, "Searching…");
        assert_eq!(state.query, "pid");
        state.edit("counter".into());
        assert_eq!(
            state.scope,
            SearchScope {
                sample: Some(4),
                stream: Some(Stream::Stderr)
            }
        );
    }

    #[test]
    fn leaving_the_report_drops_search_state_and_worker_ownership() {
        let mut panel = Panel {
            open: true,
            search: Some(Search::default()),
            ..Default::default()
        };
        let revision = Arc::downgrade(&panel.search.as_ref().unwrap().revision);
        panel.set_open(false);
        assert!(revision.upgrade().is_none());
        assert!(panel.search.is_none());
        assert!(panel.keyboard_search().is_none());
    }
}
