use super::*;
use crate::app::log_text;
use chrono::{DateTime, Local, Utc};
use std::{io::BufWriter, num::NonZeroUsize, path::PathBuf};
use w11term::{
    diagnostic_history::Kind,
    ssh::health::log_snapshot::{
        bookmarks,
        context::excerpt_text,
        timeline_report::{Hit, MAX_CONTEXT_LINES, Report, bundle},
    },
};

mod export;
mod filter;
mod gaps;
mod related;
mod review;
mod search;
mod sources;
mod timing;

pub(super) use related::Comparison;
pub(super) use review::Jump;

pub(super) const TITLE: &str = "Saved SSH log timeline";
const PAGE_SIZE: usize = 12;

pub enum Action {
    Loaded(Arc<()>, Result<Option<Box<Browser>>, String>),
    Filter(Arc<()>, String),
    FilterFinished {
        job: Arc<filter::Job>,
        rejected: bool,
    },
    Page(Arc<()>, bool),
    Select(Arc<()>, usize),
    Timing(timing::Action),
    Gap(gaps::Target),
    Review(review::Page),
    Reveal(Arc<()>),
    OpenSource(Arc<()>, usize),
    OpenSourceAtTime(Arc<()>, usize, usize),
    Save(Arc<()>),
    SaveMarkdown(Arc<()>),
    SaveMatchingMarkdown(Arc<()>),
    SaveBundle(Arc<()>),
    Continue(Arc<()>),
    ReturnSaved(Arc<()>),
    Search(search::Action),
    Sources(sources::Action),
    Related(related::Action),
}

pub(super) enum State {
    Loading(Arc<()>),
    Ready(Box<Browser>),
    Search(Box<search::Form>),
    Comparison(Box<Comparison>),
    Failed(String),
}

#[derive(Clone)]
pub struct Browser {
    visit: Arc<()>,
    report: Arc<Report>,
    gaps: Arc<crate::app::log_results::Gaps>,
    origin: Origin,
    first: usize,
    selected: Option<usize>,
    reference: Option<timing::Reference>,
    filter: filter::Filter,
    sources: sources::Sources,
}

#[derive(Clone)]
enum Origin {
    Saved(PathBuf),
    Search(search::Batch),
}

pub(super) struct SourceLink {
    pub(super) path: PathBuf,
    pub(super) endpoint: String,
    pub(super) source: String,
    pub(super) line: NonZeroUsize,
    pub(super) instant: Option<DateTime<Utc>>,
    pub(super) snapshot_digest: Option<bookmarks::Digest>,
}

pub(super) struct TimeLink {
    pub(super) report: Arc<Report>,
    pub(super) source: usize,
    pub(super) instant: DateTime<Utc>,
}

fn entry_instant(hit: &Hit) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(hit.timestamp.as_deref()?)
        .ok()
        .map(|stamp| stamp.to_utc())
}

fn message(action: Action) -> Message {
    Message::Health(super::Action::LogTimeline(action))
}

impl State {
    pub(super) fn pending(&self) -> Option<Arc<()>> {
        match self {
            Self::Loading(ticket) => Some(ticket.clone()),
            _ => None,
        }
    }

    pub(super) fn view(
        &self,
        export_idle: bool,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let body = match self {
            Self::Loading(_) => caption("Opening SSH log timeline…").into(),
            Self::Failed(error) => caption(&diagnostics::safe_text(error)).into(),
            Self::Ready(browser) => browser.view(app, ctx),
            Self::Search(form) => form.view(ctx),
            Self::Comparison(comparison) => comparison.view(ctx),
        };
        let save = match self {
            Self::Ready(browser) => Some(browser.save_actions(export_idle, ctx)),
            Self::Comparison(comparison) => comparison.save_action(export_idle, ctx),
            _ => None,
        };
        let back = match self {
            Self::Ready(browser) => browser.back(ctx),
            Self::Search(form) => form.back(ctx),
            Self::Comparison(comparison) => Some(comparison.back(ctx)),
            _ => None,
        };
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                Border::new()
                    .margin(10.0)
                    .content(diagnostics::header_with_action(
                        if matches!(self, Self::Comparison(_)) {
                            related::TITLE
                        } else {
                            TITLE
                        },
                        "Close SSH log timeline",
                        ctx.callback(|_| Message::Health(super::Action::Close)),
                        save,
                        back,
                        ctx,
                    )),
                Border::new()
                    .grid_row(1)
                    .padding(Thickness::new(10.0, 0.0, 10.0, 10.0))
                    .content(ScrollViewer::new().content(body)),
            ))
    }
}

impl Browser {
    fn revisit(
        &self,
        reference: Option<timing::Reference>,
        ctx: &ComponentContext<TerminalApp>,
    ) -> Box<Self> {
        let mut browser = Box::new(Self {
            visit: Arc::new(()),
            reference,
            ..self.clone()
        });
        browser.refresh_filter(ctx);
        browser
    }

    fn back(&self, ctx: &ViewContext<TerminalApp>) -> Option<(&'static str, Callback<()>)> {
        let Origin::Search(batch) = &self.origin else {
            return None;
        };
        batch.saved.as_ref()?;
        let visit = self.visit.clone();
        Some((
            "Return to saved SSH log timeline",
            ctx.callback(move |_| message(Action::ReturnSaved(visit.clone()))),
        ))
    }

    fn can_save(&self) -> bool {
        !self.sources.busy() && (matches!(self.origin, Origin::Search(_)) || self.sources.changed())
    }

    fn save_actions(&self, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        export::button(
            &self.visit,
            idle && !self.sources.busy(),
            self.save_label(),
            bundle::can_pack(&self.report),
            self.filter.export_selection(&self.report).is_some(),
            ctx,
        )
    }

    fn save_label(&self) -> Option<String> {
        Some(match &self.origin {
            Origin::Saved(_) if self.sources.changed() => "Save relinked copy…".into(),
            Origin::Saved(_) => return None,
            Origin::Search(batch) => {
                let count = self.report.timeline.len();
                let offset = self.report.entry_offset;
                if count > 0 && (offset > 0 || batch.next.is_some()) {
                    format!(
                        "Save entries {}–{}…",
                        offset.saturating_add(1),
                        offset.saturating_add(count)
                    )
                } else {
                    "Save timeline…".into()
                }
            }
        })
    }

    fn entry_count(&self) -> usize {
        self.filter
            .matches()
            .map_or(self.report.timeline.len(), <[_]>::len)
    }

    fn next_index(&self) -> usize {
        (self.first + PAGE_SIZE).min(self.entry_count())
    }

    fn page_entries(&self) -> impl Iterator<Item = usize> + '_ {
        let matches = self.filter.matches();
        (self.first..self.next_index()).map(move |index| matches.map_or(index, |rows| rows[index]))
    }

    pub(super) fn refresh_filter(&mut self, ctx: &ComponentContext<TerminalApp>) {
        self.sync_window();
        let (matches_changed, next) = self.filter.advance(&self.report);
        if matches_changed {
            self.first = 0;
            self.selected = None;
        }
        if let Some(job) = next {
            let report = self.report.clone();
            let rejected = message(Action::FilterFinished {
                job: job.clone(),
                rejected: true,
            });
            ctx.spawn_background_with_rejection(
                move |_| {
                    job.compute(&report);
                    message(Action::FilterFinished {
                        job,
                        rejected: false,
                    })
                },
                rejected,
            );
        }
    }

    fn link(&self, index: usize) -> Option<SourceLink> {
        let hit = self.report.timeline.get(index)?;
        let source = &self.report.files[hit.file_index];
        Some(SourceLink {
            path: source.path.clone(),
            endpoint: source.endpoint.clone()?,
            source: source.source.clone()?,
            line: hit.line,
            instant: entry_instant(hit),
            snapshot_digest: source.snapshot_digest(),
        })
    }

    fn time_link(&self, entry: usize, source: usize) -> Option<TimeLink> {
        let hit = self.report.timeline.get(entry)?;
        if hit.file_index == source || !self.report.can_relink(source) {
            return None;
        }
        Some(TimeLink {
            report: self.report.clone(),
            source,
            instant: entry_instant(hit)?,
        })
    }

    fn view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let end = self.next_index();
        let count = self.entry_count();
        let total = self.report.timeline.len();
        let offset = self.report.entry_offset;
        let range = if self.filter.pending(&self.report) {
            "Filtering timeline entries…".to_owned()
        } else if self.filter.failed(&self.report) {
            "Unable to filter timeline entries".to_owned()
        } else if self.filter.matches().is_some() {
            if count == 0 {
                "No matching timeline entries".to_owned()
            } else {
                let first = self.first + 1;
                format!("Matches {first}–{end} of {count} · {total} saved")
            }
        } else if count == 0 {
            "No timeline hits".to_owned()
        } else {
            let first = offset.saturating_add(self.first + 1);
            let last = offset.saturating_add(end);
            match &self.origin {
                Origin::Saved(_) if offset == 0 => {
                    format!("Entries {first}–{last} of {count} saved")
                }
                Origin::Saved(_) => format!("Entries {first}–{last} · {count} saved"),
                Origin::Search(_) => format!("Entries {first}–{last}"),
            }
        };
        let previous = self.visit.clone();
        let next = self.visit.clone();
        let coverage = if self.report.is_bookmark_timeline() {
            let entry_label = if total == 1 { "bookmark" } else { "bookmarks" };
            let source_count = self.report.files.len();
            let source_label = if source_count == 1 {
                "source file"
            } else {
                "source files"
            };
            format!("{total} {entry_label} · {source_count} {source_label}")
        } else {
            format!(
                "{} matching entries · {} source files · {} failed",
                self.report.match_count.saturating_add(offset as u64),
                self.report.files.len(),
                self.report.failed_files,
            )
        };
        let query = visible(&self.report.query, 240);
        let summary = if let Some(settings) = self.report.search_settings() {
            let options = settings.query("");
            let visit = self.visit.clone();
            let edit = "Edit SSH log search";
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    caption(&format!(
                        "{} · {} · {query}",
                        options.mode_label(),
                        options.case_label()
                    ))
                    .text_wrapping(TextWrapping::Wrap),
                    title_tools::button(edit)
                        .grid_column(1)
                        .is_enabled(!self.sources.busy())
                        .on_click(ctx.callback(move |_| {
                            message(Action::Search(search::Action::Edit(visit.clone())))
                        }))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e70f}")
                                .tooltip_with(title_tools::below(edit)),
                        ),
                ))
        } else {
            caption(&query).into()
        };
        let mut rows = vec![
            KeyedView::new("query", summary),
            KeyedView::new("coverage", caption(&coverage)),
        ];
        if let Origin::Saved(path) = &self.origin {
            rows.insert(
                0,
                KeyedView::new(
                    "path",
                    caption(&diagnostics::safe_text(&path.to_string_lossy())),
                ),
            );
        }
        if matches!(self.origin, Origin::Saved(_)) && total > 0 {
            rows.push(KeyedView::new("filter", self.filter.view(&self.visit, ctx)));
        }
        if let Some(reference) = self.reference {
            rows.push(KeyedView::new(
                "time-reference",
                reference.controls(self, ctx),
            ));
        }
        rows.push(KeyedView::new(
            "range",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    caption(&range).vertical_alignment(VerticalAlignment::Center),
                    Grid::new().grid_column(1).children((self.gap_menu(ctx),)),
                    self.review_button(app.can_start_analysis(), ctx),
                )),
        ));
        if matches!(self.origin, Origin::Saved(_)) {
            rows.push(KeyedView::new(
                "timeline-sources",
                self.sources.view(&self.visit, &self.report, ctx),
            ));
        }
        let (has_earlier, has_later) = match &self.origin {
            Origin::Saved(_) => (false, false),
            Origin::Search(batch) => (offset > 0, batch.next.is_some()),
        };
        if count > PAGE_SIZE || has_earlier || has_later {
            rows.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .children((
                        Button::new()
                            .is_enabled(self.first > 0 || has_earlier)
                            .on_click(
                                ctx.callback(move |_| {
                                    message(Action::Page(previous.clone(), false))
                                }),
                            )
                            .content("Previous timeline page"),
                        Button::new()
                            .is_enabled(end < count || has_later)
                            .on_click(
                                ctx.callback(move |_| message(Action::Page(next.clone(), true))),
                            )
                            .content("Next timeline page"),
                    )),
            ));
        }
        if matches!(self.origin, Origin::Saved(_)) && self.report.next_after_entry.is_some() {
            let more = if self.report.continuation().is_some() {
                let visit = self.visit.clone();
                Button::new()
                    .is_enabled(!self.sources.busy())
                    .on_click(ctx.callback(move |_| message(Action::Continue(visit.clone()))))
                    .content("Continue SSH log search")
            } else {
                caption("More hits are available in the CLI search").into()
            };
            rows.push(KeyedView::new("remaining", more));
        }
        for (index, source) in self.report.files.iter().enumerate() {
            if let Some(error) = &source.error {
                rows.push(KeyedView::new(
                    format!("failure-{index}"),
                    caption(&format!(
                        "{} · {}",
                        visible(&source.path.to_string_lossy(), 200),
                        visible(error, 400),
                    )),
                ));
            }
        }
        for index in self.page_entries() {
            let hit = &self.report.timeline[index];
            let source = &self.report.files[hit.file_index];
            let timestamp = hit.timestamp.as_deref().map_or_else(
                || "No timestamp".into(),
                |text| {
                    DateTime::parse_from_rfc3339(text).map_or_else(
                        |_| visible(text, 80),
                        |time| time.with_timezone(&Local).to_rfc3339(),
                    )
                },
            );
            let label = hit
                .bookmark_label
                .as_deref()
                .map_or_else(View::empty, |label| caption(&visible(label, 140)).into());
            let name = source.path.file_name().unwrap_or(source.path.as_os_str());
            let visit = self.visit.clone();
            rows.push(KeyedView::new(
                format!("hit-{index}"),
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(format!(
                        "Inspect timeline entry {}",
                        offset.saturating_add(index + 1)
                    ))
                    .on_click(ctx.callback(move |_| message(Action::Select(visit.clone(), index))))
                    .content(StackPanel::new().spacing(2.0).children((
                        self.time_heading(
                            hit,
                            &format!(
                                "{timestamp} · {} · Line {}",
                                visible(&name.to_string_lossy(), 140),
                                hit.line
                            ),
                        ),
                        label,
                        caption(&visible(&hit.text, 180)),
                    ))),
            ));
            if self.selected == Some(index) {
                rows.push(KeyedView::new(
                    "entry-details",
                    self.jump_target(index, app, ctx)
                        .children((self.selected_view(index, app.can_start_analysis(), ctx),)),
                ));
            }
        }
        StackPanel::new().spacing(6.0).keyed_children(rows)
    }

    fn selected_view(&self, index: usize, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let hit = &self.report.timeline[index];
        let source = &self.report.files[hit.file_index];
        let visit = self.visit.clone();
        let text = source
            .context()
            .iter()
            .find(|block| (block.first_line..=block.last_line).contains(&hit.line.get()))
            .map_or_else(
                || {
                    log_text::view(
                        "Timeline source context",
                        "timeline-source-context",
                        hit.line.get() - 1,
                        [bounded_line(&hit.text)],
                        Some(hit.line.get() - 1),
                    )
                },
                |block| {
                    let line = hit.line.get();
                    let first = block.first_line.max(line.saturating_sub(MAX_CONTEXT_LINES));
                    let last = block.last_line.min(line.saturating_add(MAX_CONTEXT_LINES));
                    let lines = &block.lines[first - block.first_line..=last - block.first_line];
                    log_text::view(
                        "Timeline source context",
                        "timeline-source-context",
                        first - 1,
                        lines.iter().map(|line| bounded_line(&line.text)),
                        Some(hit.line.get() - 1),
                    )
                },
            );
        StackPanel::new().spacing(5.0).children((
            caption(&diagnostics::safe_text(&source.path.to_string_lossy())),
            caption(&format!(
                "Event {} · SSH {} · {}",
                self.report.entry_offset.saturating_add(index + 1),
                visible(source.endpoint.as_deref().unwrap_or_default(), 200),
                visible(source.source.as_deref().unwrap_or_default(), 300),
            )),
            ScrollViewer::new()
                .max_height(210.0)
                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(text),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    Button::new()
                        .is_enabled(!self.sources.busy())
                        .on_click(
                            ctx.callback(move |_| {
                                message(Action::OpenSource(visit.clone(), index))
                            }),
                        )
                        .content("Open original log line"),
                    self.measure_button(index, ctx),
                    self.pair_button(idle, ctx),
                )),
            related::button(self, index, ctx),
        ))
    }
}

fn visible(text: &str, maximum: usize) -> String {
    let end = text.floor_char_boundary(text.len().min(maximum));
    let mut label = diagnostics::safe_text(&text[..end]);
    if end < text.len() {
        label.push('…');
    }
    label
}

fn bounded_line(text: &str) -> String {
    excerpt_text(&visible(text, 2048), false).0
}

impl TerminalApp {
    pub(in crate::app) fn open_saved_log_timeline(
        &mut self,
        path: PathBuf,
        ctx: &ComponentContext<Self>,
    ) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        let ticket = Arc::new(());
        self.health.saved = Some(saved::ViewState::LogTimeline(State::Loading(
            ticket.clone(),
        )));
        let rejected = message(Action::Loaded(
            ticket.clone(),
            Err("SSH log timeline worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |cancel| {
                let result = if cancel.is_cancelled() {
                    Ok(None)
                } else {
                    Report::open(&path)
                        .map(|report| {
                            let sources = sources::Sources::saved(&report, &path);
                            Some(Box::new(Browser {
                                visit: Arc::new(()),
                                origin: Origin::Saved(path),
                                gaps: gaps::rank(&report, 0..report.timeline.len()),
                                report: Arc::new(report),
                                first: 0,
                                selected: None,
                                reference: None,
                                filter: filter::Filter::default(),
                                sources,
                            }))
                        })
                        .map_err(|error| format!("{error:#}"))
                };
                message(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn health_log_timeline_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::FilterFinished { job, rejected } = action {
            if rejected {
                job.finish(Err(()));
            }
            if let Some(saved::ViewState::LogTimeline(State::Ready(browser))) =
                &mut self.health.saved
                && browser.filter.is_running(&job)
            {
                browser.refresh_filter(ctx);
            }
            return;
        }
        if let Action::Loaded(ticket, result) = action {
            self.diagnostic_control.finish(&ticket, &result);
            let Some(saved::ViewState::LogTimeline(state)) = &mut self.health.saved else {
                return;
            };
            if !matches!(state, State::Loading(current) if Arc::ptr_eq(current, &ticket)) {
                return;
            }
            match result {
                Ok(Some(browser)) => {
                    let Origin::Saved(path) = &browser.origin else {
                        return;
                    };
                    let path = path.clone();
                    *state = State::Ready(browser);
                    self.remember_diagnostic(Kind::HealthLogTimeline, [path], ctx);
                }
                Ok(None) => {
                    *state = State::Failed("Opening the SSH log timeline was canceled".into())
                }
                Err(error) => *state = State::Failed(error),
            }
            return;
        }
        if let Action::Search(action) = action {
            self.health_timeline_search_action(action, ctx);
            return;
        }
        if let Action::Sources(action) = action {
            self.health_timeline_source_action(action, ctx);
            return;
        }
        if let Action::Related(action) = action {
            self.health_timeline_related_action(action, ctx);
            return;
        }
        let Some(saved::ViewState::LogTimeline(state)) = &mut self.health.saved else {
            return;
        };
        let State::Ready(browser) = state else { return };
        match action {
            Action::Gap(target) if self.health.open => {
                if let Some(number) = target.destination(browser) {
                    let report = Arc::downgrade(&browser.report);
                    self.select_timeline_event(&report, number);
                }
            }
            Action::Timing(action) if self.health.open => {
                if let Some(number) = browser.apply_timing(action) {
                    let report = Arc::downgrade(&browser.report);
                    self.select_timeline_event(&report, number);
                } else {
                    browser.refresh_filter(ctx);
                }
            }
            Action::Review(page)
                if self.health.open
                    && let Some(evidence) = page.draft(browser) =>
            {
                let report = browser.report.clone();
                self.review_log_timeline(&report, evidence, ctx);
            }
            Action::Reveal(ticket) => {
                if self.health.open
                    && let Some(jump) = &self.health.timeline_jump
                {
                    jump.reveal(&ticket, browser);
                }
            }
            Action::Continue(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && matches!(browser.origin, Origin::Saved(_))
                    && !browser.sources.busy() =>
            {
                if let Some(batch) = search::Batch::resume(browser) {
                    self.start_log_timeline_search(batch, false, ctx);
                }
            }
            Action::ReturnSaved(visit) if Arc::ptr_eq(&visit, &browser.visit) => {
                if let Origin::Search(batch) = &browser.origin
                    && let Some(saved) = &batch.saved
                {
                    *state =
                        State::Ready(saved.revisit(batch.return_reference(browser.reference), ctx));
                }
            }
            Action::Filter(visit, query)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && matches!(browser.origin, Origin::Saved(_)) =>
            {
                if browser.filter.set_query(query) {
                    browser.refresh_filter(ctx);
                }
            }
            Action::Page(visit, forward) if Arc::ptr_eq(&visit, &browser.visit) => {
                if forward && browser.next_index() < browser.entry_count() {
                    browser.first = browser.next_index();
                } else if !forward && browser.first > 0 {
                    browser.first = browser.first.saturating_sub(PAGE_SIZE);
                } else {
                    if let Origin::Search(batch) = &browser.origin {
                        if let Some(adjacent) = batch.adjacent(forward) {
                            self.start_log_timeline_search(adjacent, !forward, ctx);
                        } else if !forward
                            && batch.is_continuation()
                            && let Some(saved) = &batch.saved
                        {
                            *state = State::Ready(saved.revisit(browser.reference, ctx));
                        }
                    }
                    return;
                }
                browser.selected = None;
            }
            Action::Select(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.page_entries().any(|entry| entry == index) =>
            {
                browser.selected = (browser.selected != Some(index)).then_some(index);
            }
            Action::Save(visit) if Arc::ptr_eq(&visit, &browser.visit) && browser.can_save() => {
                let report = browser.report.clone();
                self.begin_text_export(
                    text_export::Subject::SshLogTimeline,
                    move |file| report.write(BufWriter::new(file)),
                    ctx,
                );
            }
            Action::SaveMarkdown(visit)
                if Arc::ptr_eq(&visit, &browser.visit) && !browser.sources.busy() =>
            {
                let report = browser.report.clone();
                self.begin_text_export(
                    text_export::Subject::SshLogTimelineMarkdown,
                    move |file| report.write_markdown(BufWriter::new(file)),
                    ctx,
                );
            }
            Action::SaveMatchingMarkdown(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.sources.busy()
                    && let Some((query, entries)) =
                        browser.filter.export_selection(&browser.report) =>
            {
                let query = browser
                    .filter
                    .window()
                    .map_or_else(|| query.to_owned(), |window| window.label(query));
                let entries = entries.clone();
                let report = browser.report.clone();
                self.begin_text_export(
                    text_export::Subject::SshLogTimelineMarkdown,
                    move |file| {
                        report.write_filtered_markdown(BufWriter::new(file), &query, &entries)
                    },
                    ctx,
                );
            }
            Action::SaveBundle(visit)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && !browser.sources.busy()
                    && bundle::can_pack(&browser.report) =>
            {
                let report = browser.report.clone();
                self.begin_timeline_bundle_export(report, ctx);
            }
            Action::OpenSource(visit, index)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.selected == Some(index)
                    && !browser.sources.busy() =>
            {
                if let Some(link) = browser.link(index)
                    && let Some(saved::ViewState::LogTimeline(State::Ready(browser))) =
                        self.health.saved.take()
                {
                    self.inspect_log_timeline(browser, link, ctx);
                }
            }
            Action::OpenSourceAtTime(visit, index, source)
                if Arc::ptr_eq(&visit, &browser.visit)
                    && browser.selected == Some(index)
                    && !browser.sources.busy() =>
            {
                if let Some(link) = browser.time_link(index, source)
                    && let Some(saved::ViewState::LogTimeline(State::Ready(browser))) =
                        self.health.saved.take()
                {
                    self.inspect_log_timeline_time(browser, link, ctx);
                }
            }
            _ => {}
        }
    }
}
