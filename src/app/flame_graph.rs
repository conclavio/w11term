use super::*;
use plot::Plot;
use std::path::PathBuf;
use w11term::cpu_profile::flame_graph::{Differential, ProfileSide, ROW_HEIGHT, Range};
use w11term::cpu_profile::{FilteredComparison, Profile, Search, SymbolComparison, sample_share};
use w11term::diagnostic_history::Kind as ArtifactKind;
use w11term::options::CaptureFiles;
use w11term::ssh::{CaptureStop, CpuProfileCaptureReport, CpuProfileSummary, PerfUnavailable};

mod capture;
mod compare;
mod hotspots;
mod plot;
mod report;
pub(super) use capture::Connection;

pub(super) const LABEL: &str = "CPU flame graph";

pub enum Action {
    Open,
    Close,
    OpenFile(Option<ProfileInput>),
    CompareFile,
    CompareRepeat,
    Compare(compare::Action),
    Differential,
    DifferentialWidth(ProfileSide, Arc<()>),
    ReturnToComparison,
    Export(Arc<()>),
    Report(report::Action),
    Capture(capture::Action),
    Stop(Arc<()>),
    Graph(Arc<()>, GraphAction),
    Resize(u64, sidebar_resize::Motion),
    ReviewProfile(Arc<()>, usize),
    Hotspots(Arc<()>, hotspots::Action),
    Finished(Arc<()>, Result<Option<Outcome>, String>),
}

#[derive(Clone)]
pub enum GraphAction {
    Query(String),
    Match(bool),
    Zoom(usize),
    Up,
    Depth(usize),
    Hover(Option<usize>),
    PerfOutput(bool),
}

pub enum Outcome {
    Opened(ProfileSource),
    Compared {
        view: Box<compare::ViewState>,
        install_baseline: bool,
    },
    ComparisonFiltered(FilteredComparison),
    ComparisonSwapped(Box<compare::ViewState>),
    ComparisonSymbols(Arc<SymbolComparison>),
    ComparisonCallPaths(compare::call_paths::Results),
    ComparisonReport(ProfileSide, report::Verified),
    Processes(capture_process::Picker),
    Reviewed(Box<capture::Review>),
    PerfUnavailable(Connection, PerfUnavailable),
    Destination(Box<capture::Recording>),
    Captured(ProfileSource, Box<CapturedProfile>),
    Exported,
    Report(report::Outcome),
    Settings(capture::settings::Outcome),
    Hotspots(Arc<()>, hotspots::Results),
    HotspotPaths(Arc<()>, hotspots::paths::ViewState),
}

pub struct CapturedProfile {
    summary: CpuProfileSummary,
    repeat: capture::Repeat,
    original: Option<ProfileSource>,
}

#[derive(Clone)]
pub struct ProfileInput {
    files: CaptureFiles,
    require_report: bool,
}

impl ProfileInput {
    pub(super) fn remembered(path: PathBuf, report: Option<PathBuf>) -> Self {
        Self {
            files: CaptureFiles { path, report },
            require_report: false,
        }
    }
}

impl From<CaptureFiles> for ProfileInput {
    fn from(files: CaptureFiles) -> Self {
        Self {
            files,
            require_report: true,
        }
    }
}

impl From<PathBuf> for ProfileInput {
    fn from(path: PathBuf) -> Self {
        Self::remembered(path, None)
    }
}

#[derive(Clone)]
pub struct ProfileSource {
    profile: Arc<Profile>,
    path: PathBuf,
    report: Option<report::Source>,
}

impl ProfileSource {
    fn open(input: ProfileInput) -> anyhow::Result<Self> {
        let CaptureFiles { path, report } = input.files;
        let profile = Arc::new(Profile::open(&path)?);
        let report = report
            .map(
                |report| match report::Verified::open(&profile, &path, report) {
                    Ok(mut verified) => {
                        verified.remember_on_open = input.require_report;
                        Ok(report::Source::Verified(verified))
                    }
                    Err(error) if !input.require_report => Ok(report::Source::Unavailable(
                        format!("Saved capture report could not be verified · {error:#}"),
                    )),
                    Err(error) => Err(error),
                },
            )
            .transpose()?;
        Ok(Self {
            profile,
            path,
            report,
        })
    }

    fn open_for_comparison(input: ProfileInput) -> anyhow::Result<Self> {
        let label = format!("Opening CPU profile {}", input.files.path.display());
        Self::open(input).context(label)
    }
}

struct Loaded {
    profile: Arc<Profile>,
    path: PathBuf,
    plot: Plot,
    capture: Option<Box<CapturedProfile>>,
    report: Option<report::Source>,
    differential: Option<Differential>,
    ticket: Arc<()>,
    zoom: usize,
    hovered: Option<usize>,
    first_depth: usize,
    query: String,
    search: Arc<Search>,
    current_match: Option<usize>,
    hotspots: hotspots::ViewState,
    perf_expanded: bool,
}

struct Inspection {
    side: ProfileSide,
    source: Loaded,
    alternate: Option<Loaded>,
}

#[derive(Default)]
pub(super) struct Panel {
    pub open: bool,
    pub(super) divider: sidebar_resize::Divider,
    height: Option<u16>,
    pub(super) activity: Option<diagnostics::Activity>,
    loaded: Option<Loaded>,
    comparison: Option<compare::ViewState>,
    inspection: Option<Inspection>,
    pub(super) pending: Option<Arc<()>>,
    stop: Option<CaptureStop>,
    status: Option<String>,
    capture: Option<capture::Form>,
}

fn message(action: Action) -> Message {
    Message::FlameGraph(action)
}

impl Panel {
    fn height_limits(window: f64) -> (f64, f64) {
        // Leave the tab bar and a strip of terminal visible even on a short desktop.
        let usable = (window - 48.0 - sidebar_resize::THICKNESS).max(0.0);
        let max = usable - (usable * 0.30).min(140.0);
        (max.min(250.0), max)
    }

    fn dock_height(&self, window: f64) -> f64 {
        let (min, max) = Self::height_limits(window);
        self.divider
            .preview()
            .or(self.height.map(f64::from))
            .unwrap_or_else(|| (window * 0.5).clamp(320.0, 600.0))
            .clamp(min, max)
    }

    pub(super) fn back_message(&self, parent: Option<Message>) -> Message {
        if self.pending.is_none() {
            if let Some(form) = &self.capture {
                let action = form.back_action();
                if matches!(action, capture::Action::Back)
                    && let Some(parent) = parent
                {
                    return parent;
                }
                return message(Action::Capture(action));
            }
            if let Some(source) = self.visible_graph().filter(|source| source.hotspots.open) {
                return message(Action::Hotspots(
                    source.ticket.clone(),
                    source.hotspots.back_action(),
                ));
            }
            if self.inspection.is_some() {
                return message(Action::ReturnToComparison);
            }
            if let Some(comparison) = &self.comparison {
                return message(Action::Compare(comparison.back_action()));
            }
        }
        parent.unwrap_or(Message::Diagnostics(diagnostics::Action::Open))
    }

    fn begin(&mut self, status: &str) -> Arc<()> {
        let ticket = Arc::new(());
        self.pending = Some(ticket.clone());
        self.status = Some(status.into());
        ticket
    }

    fn load(&mut self, source: ProfileSource, capture: Option<Box<CapturedProfile>>) {
        self.comparison = None;
        self.inspection = None;
        let mut loaded = Loaded::new(source.profile, source.path, capture, 0);
        loaded.report = source.report;
        self.loaded = Some(loaded);
    }

    fn load_saved(&mut self, source: ProfileSource) {
        self.load(source, None);
    }

    fn back_from_comparison(&mut self) {
        if let Some(source) = self
            .comparison
            .take()
            .and_then(|view| view.swapped_baseline())
        {
            if let Some(loaded) = self.loaded.as_mut().filter(|loaded| {
                Arc::ptr_eq(&loaded.profile, &source.profile) && loaded.path == source.path
            }) {
                loaded.report = source.report;
            } else {
                self.activity = None;
                self.load_saved(source);
            }
        }
        self.status = None;
    }

    fn visible_graph(&self) -> Option<&Loaded> {
        if self.capture.is_some() {
            None
        } else if let Some(inspection) = &self.inspection {
            Some(&inspection.source)
        } else if self.comparison.is_none() {
            self.loaded.as_ref()
        } else {
            None
        }
    }

    fn review_graph(&self) -> Option<&Loaded> {
        if !self.open || self.pending.is_some() {
            return None;
        }
        self.visible_graph()
            .filter(|graph| !graph.hotspots.open && graph.differential.is_none())
    }

    pub(super) fn review_profile(&self) -> Option<(&Arc<Profile>, usize)> {
        self.review_graph()
            .map(|graph| (&graph.profile, graph.zoom))
    }

    pub(super) fn inspect_frame(&mut self, id: usize) {
        if let Some(ticket) = self.review_graph().map(|graph| graph.ticket.clone())
            && let Some(graph) = self.graph_input(&ticket)
            && graph.profile.has_frame(id)
        {
            graph.current_match = None;
            graph.zoom(id);
        }
    }

    fn graph_input(&mut self, ticket: &Arc<()>) -> Option<&mut Loaded> {
        if !self.open {
            return None;
        }
        self.graph_source(ticket)
    }

    fn graph_source(&mut self, ticket: &Arc<()>) -> Option<&mut Loaded> {
        if self.capture.is_some() {
            return None;
        }
        if let Some(inspection) = &mut self.inspection {
            Some(&mut inspection.source)
        } else if self.comparison.is_none() {
            self.loaded.as_mut()
        } else {
            None
        }
        .filter(|source| Arc::ptr_eq(ticket, &source.ticket))
    }

    fn view(
        &self,
        window_height: f64,
        width: f64,
        app: &TerminalApp,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let send = |action: fn() -> Action| ctx.callback(move |_| message(action()));
        let idle = self.pending.is_none();
        let back = if idle && self.capture.is_some() {
            Some((
                "Back to flame graph",
                send(|| Action::Capture(capture::Action::Back)),
            ))
        } else if idle
            && self.inspection.is_some()
            && !self
                .visible_graph()
                .is_some_and(|graph| graph.hotspots.open)
        {
            Some(("Back to comparison", send(|| Action::ReturnToComparison)))
        } else {
            None
        };
        let heading = diagnostics::capture_header(
            LABEL,
            "Close CPU flame graph",
            send(|| Action::Close),
            back,
            ctx,
        );
        let mut bar = Vec::new();
        let mut fields = Vec::new();
        if let Some(status) = &self.status {
            if self.capture.is_some() {
                bar.push(KeyedView::new(
                    "status",
                    ScrollViewer::new().max_height(74.0).content(
                        TextBlock::new()
                            .text(status)
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                ));
            } else {
                fields.push(text("status", status));
            }
        }
        if !idle && self.capture.is_some() {
            bar.push(KeyedView::new(
                "progress",
                diagnostics::capture_progress("CPU capture progress", self.activity.as_ref()),
            ));
        }
        if let Some((stop, ticket)) = self.stop.as_ref().zip(self.pending.as_ref()) {
            let ticket = ticket.clone();
            bar.push(KeyedView::new(
                "stop",
                Button::new()
                    .is_enabled(!stop.is_requested())
                    .on_click(ctx.callback(move |_| message(Action::Stop(ticket.clone()))))
                    .content("Stop and save profile"),
            ));
        }
        if let Some(capture) = &self.capture {
            fields.extend(capture.fields(&mut bar, app, idle, width, ctx));
        } else if let Some(source) = self.visible_graph().filter(|graph| graph.hotspots.open) {
            fields.extend(source.hotspots.fields(source, idle, ctx));
        } else if let Some(inspection) = &self.inspection {
            let source = inspection.source.ticket.clone();
            fields.extend([KeyedView::new(
                "inspection-export",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| message(Action::Export(source.clone()))))
                    .content("Export SVG"),
            )]);
            if inspection.alternate.is_some() {
                let switch = |side: ProfileSide| {
                    let source = inspection.source.ticket.clone();
                    Button::new()
                        .is_enabled(idle && side != inspection.side)
                        .on_click(ctx.callback(move |_| {
                            message(Action::DifferentialWidth(side, source.clone()))
                        }))
                        .content(side.widths())
                };
                fields.extend([
                    text("differential-title", "Differential CPU flame graph"),
                    KeyedView::new("differential-widths", StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((switch(ProfileSide::Before), switch(ProfileSide::After)))),
                    text("differential-legend", "Full profiles · Exact-stack sample share · Red increased · Blue decreased · Gray unchanged"),
                ]);
            }
            fields.push(text("inspection-side", inspection.side.caption()));
            inspection
                .source
                .graph(window_height, idle, ctx, &mut fields);
        } else if let Some(comparison) = &self.comparison {
            fields.extend(comparison.fields(idle, export_idle, ctx));
        } else {
            let source = self.loaded.as_ref().map(|loaded| loaded.ticket.clone());
            let mut actions = Vec::new();
            actions.push(KeyedView::new(
                "files",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle)
                            .on_click(send(|| Action::OpenFile(None)))
                            .content("Open folded stacks"),
                        Button::new()
                            .is_enabled(idle && self.loaded.is_some())
                            .on_click(ctx.callback(move |_| {
                                source.as_ref().map_or(Message::ControlIdle, |source| {
                                    message(Action::Export(source.clone()))
                                })
                            }))
                            .content("Export SVG"),
                    )),
            ));
            actions.push(KeyedView::new(
                "capture",
                Button::new()
                    .is_enabled(idle && app.profile_connection().is_some())
                    .on_click(send(|| Action::Capture(capture::Action::Open)))
                    .content("Capture from SSH"),
            ));
            if let Some(loaded) = &self.loaded {
                if let Some(capture) = &loaded.capture {
                    actions.push(KeyedView::new(
                        "repeat-profile",
                        Button::new()
                            .is_enabled(idle && capture.repeat.available())
                            .on_click(send(|| Action::Capture(capture::Action::Repeat)))
                            .content("Repeat CPU profile…"),
                    ));
                }
                if loaded
                    .capture
                    .as_ref()
                    .is_some_and(|capture| capture.original.is_some())
                {
                    actions.push(KeyedView::new(
                        "compare-repeat",
                        Button::new()
                            .is_enabled(idle)
                            .on_click(send(|| Action::CompareRepeat))
                            .content("Compare with original profile"),
                    ));
                }
                actions.push(KeyedView::new(
                    "compare",
                    Button::new()
                        .is_enabled(idle)
                        .on_click(send(|| Action::CompareFile))
                        .content("Compare profiles"),
                ));
            }
            let min_width = if self
                .loaded
                .as_ref()
                .is_some_and(|source| source.capture.is_some())
            {
                980.0
            } else {
                600.0
            };
            fields.push(KeyedView::new(
                "profile-actions",
                StackPanel::new()
                    .orientation(if width >= min_width {
                        Orientation::Horizontal
                    } else {
                        Orientation::Vertical
                    })
                    .spacing(6.0)
                    .keyed_children(actions),
            ));
            if let Some(loaded) = &self.loaded {
                loaded.graph(window_height, idle, ctx, &mut fields);
                report::fields(loaded, idle, ctx, &mut fields);
            } else if self.status.is_none() {
                fields.push(text(
                    "empty",
                    "Open a folded stacks file or capture from a connected Linux SSH pane.",
                ));
            }
        }
        let stage = self.capture.as_ref().map_or_else(
            || "graph-body".to_owned(),
            |form| format!("capture-body-{}", form.scroll_revision),
        );
        Grid::new()
            .rows([GridLength::Auto, GridLength::STAR])
            .keyed_children([
                KeyedView::new(
                    "heading",
                    Border::new()
                        .margin(Thickness::new(12., 8., 12., 0.))
                        .content(StackPanel::new().spacing(5.0).children((
                            heading,
                            StackPanel::new().spacing(5.0).keyed_children(bar),
                        ))),
                ),
                KeyedView::new(
                    stage,
                    ScrollViewer::new().grid_row(1).content(
                        Border::new()
                            .padding(12.0)
                            .content(StackPanel::new().spacing(8.0).keyed_children(fields)),
                    ),
                ),
            ])
    }
}

impl Loaded {
    fn file_name(&self) -> std::borrow::Cow<'_, str> {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
    }

    fn source(&self) -> ProfileSource {
        // A failed companion export must not hide live sampling metadata
        // when this capture is used as a comparison baseline.
        let report = match &self.report {
            Some(report::Source::Verified(_)) => self.report.clone(),
            _ => report::capture_report(self)
                .filter(|report| report.matches_profile(&self.profile))
                .map(|report| report::Source::Captured(report.clone()))
                .or_else(|| self.report.clone()),
        };
        ProfileSource {
            profile: self.profile.clone(),
            path: self.path.clone(),
            report,
        }
    }

    fn verified_report(&self) -> Option<&report::Verified> {
        match &self.report {
            Some(report::Source::Verified(verified)) => Some(verified),
            _ => None,
        }
    }

    fn new(
        profile: Arc<Profile>,
        path: PathBuf,
        capture: Option<Box<CapturedProfile>>,
        zoom: usize,
    ) -> Self {
        Self::with_mode(profile, path, capture, zoom, None)
    }

    fn differential(comparison: Arc<w11term::cpu_profile::Comparison>, side: ProfileSide) -> Self {
        let index = side.index();
        Self::with_mode(
            comparison.profiles()[index].clone(),
            comparison.paths()[index].clone(),
            None,
            0,
            Some(Differential { comparison, side }),
        )
    }

    fn with_mode(
        profile: Arc<Profile>,
        path: PathBuf,
        capture: Option<Box<CapturedProfile>>,
        zoom: usize,
        differential: Option<Differential>,
    ) -> Self {
        let search = Arc::<Search>::default();
        Self {
            plot: Plot::new(profile.clone(), search.clone(), differential.clone()),
            profile,
            path,
            capture,
            report: None,
            differential,
            ticket: Arc::new(()),
            zoom,
            hovered: None,
            first_depth: 0,
            query: String::new(),
            search,
            current_match: None,
            hotspots: hotspots::ViewState::default(),
            perf_expanded: false,
        }
    }

    fn events(&self) -> impl Fn(GraphAction) -> Message + Clone + use<> {
        let ticket = self.ticket.clone();
        move |action| message(Action::Graph(ticket.clone(), action))
    }

    fn visible_rows(window_height: f64) -> usize {
        (((window_height - 185.0) / f64::from(ROW_HEIGHT)).floor() as usize).clamp(8, 50)
    }

    fn range(&self, window_height: f64) -> (Range, usize) {
        let root = self.profile.frame(self.zoom);
        let depth = root.last_depth - root.depth + 1;
        let rows = (depth - self.first_depth).min(Self::visible_rows(window_height));
        (
            Range {
                zoom: self.zoom,
                first_depth: self.first_depth,
                rows,
            },
            depth,
        )
    }

    fn zoom(&mut self, id: usize) {
        self.zoom = id;
        self.first_depth = 0;
        self.hovered = None;
    }

    fn graph(
        &self,
        window_height: f64,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let event = self.events();
        let command = |action: GraphAction| {
            let event = event.clone();
            ctx.callback(move |_| event(action.clone()))
        };
        let profile = &self.profile;
        let total = profile.frame(0).samples;
        let (range, depth) = self.range(window_height);
        let root = profile.frame(self.zoom);
        let focus = profile.frame(self.hovered.unwrap_or(self.zoom));
        let review = if self.differential.is_none() {
            let ticket = self.ticket.clone();
            let zoom = self.zoom;
            let hint = if zoom == 0 {
                "Review the full CPU profile with OpenRouter…"
            } else {
                "Review the zoomed call path with OpenRouter…"
            };
            title_tools::button("Review flame graph with OpenRouter…")
                .grid_column(1)
                .is_enabled(idle)
                .on_click(
                    ctx.callback(move |_| message(Action::ReviewProfile(ticket.clone(), zoom))),
                )
                .content(
                    FontIcon::new()
                        .glyph("\u{e8f2}")
                        .tooltip_with(title_tools::below(hint)),
                )
        } else {
            View::empty()
        };
        fields.push(KeyedView::new(
            "source",
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBlock::new()
                        .text(self.file_name())
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_trimming(TextTrimming::CharacterEllipsis),
                    review,
                )),
        ));
        fields.push(text("total", sample_count(total)));
        let click_event = self.events();
        let sender = ctx.sender();
        let hover = self.plot.pointer();
        let exit = self.plot.pointer();
        let click = self.plot.pointer();
        let hover_sender = sender.clone();
        let hover_event = event.clone();
        let exit_event = event.clone();
        fields.push(KeyedView::new(
            "plot",
            Border::new()
                .height(f64::from(range.height()))
                .background(Color::rgb(26, 26, 28))
                .automation_name("CPU flame graph chart")
                .on_pointer_moved(move |pointer: PointerEventInfo| {
                    if let Some(target) = hover(pointer.x, pointer.y, true) {
                        hover_sender.send(hover_event(GraphAction::Hover(target)));
                    }
                })
                .on_pointer_exited(move |_| {
                    if let Some(target) = exit(-1.0, -1.0, true) {
                        sender.send(exit_event(GraphAction::Hover(target)));
                    }
                })
                .on_pointer_pressed(ctx.callback(move |pointer: PointerEventInfo| {
                    if pointer.is_left_button_pressed
                        && let Some(Some(frame)) = click(pointer.x, pointer.y, false)
                    {
                        return click_event(GraphAction::Zoom(frame));
                    }
                    Message::ControlIdle
                }))
                .content(self.plot.canvas(range, &self.search)),
        ));
        let match_button = |next, label, column| {
            Button::new()
                .grid_column(column)
                .automation_name(if next {
                    "Next symbol match"
                } else {
                    "Previous symbol match"
                })
                .is_enabled(!self.search.matches.is_empty())
                .on_click(command(GraphAction::Match(next)))
                .content(label)
        };
        fields.push(KeyedView::new(
            "search",
            Grid::new()
                .columns([GridLength::Star(1.0), GridLength::Auto, GridLength::Auto])
                .column_spacing(6.0)
                .children((
                    TextBox::new()
                        .automation_name("Search flame graph symbols")
                        .placeholder_text("Search symbols")
                        .text(&self.query)
                        .on_text_changed({
                            let event = event.clone();
                            ctx.callback(move |query| event(GraphAction::Query(query)))
                        }),
                    match_button(false, "Previous", 1),
                    match_button(true, "Next", 2),
                )),
        ));
        if !self.query.trim().is_empty() {
            let hits = self.search.matches.len();
            let unit = if hits == 1 { "frame" } else { "frames" };
            let cursor = self
                .current_match
                .map_or(String::new(), |index| format!(" · Match {}", index + 1));
            fields.push(text(
                "matches",
                format!(
                    "{hits} matching {unit} · {:.1}% of samples{cursor}",
                    sample_share(self.search.samples, total),
                ),
            ));
        }
        let page_at = range.first_depth.saturating_add(range.rows);
        let shallow_at = range
            .first_depth
            .saturating_sub(Self::visible_rows(window_height));
        let hotspot_source = self.ticket.clone();
        fields.push(KeyedView::new(
            "navigation",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .automation_name("Zoom to caller")
                        .is_enabled(self.zoom != 0)
                        .on_click(command(GraphAction::Up))
                        .content("Up"),
                    Button::new()
                        .is_enabled(self.zoom != 0 || range.first_depth != 0)
                        .on_click(command(GraphAction::Zoom(0)))
                        .content("Reset zoom"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            message(Action::Hotspots(
                                hotspot_source.clone(),
                                hotspots::Action::Open,
                            ))
                        }))
                        .content("Hotspots"),
                )),
        ));
        if range.rows != depth {
            fields.push(KeyedView::new(
                "depth",
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text(format!(
                        "Showing levels {}–{page_at} of {depth}",
                        range.first_depth + 1
                    )),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            Button::new()
                                .is_enabled(range.first_depth > 0)
                                .on_click(command(GraphAction::Depth(shallow_at)))
                                .content("Shallower"),
                            Button::new()
                                .is_enabled(page_at < depth)
                                .on_click(command(GraphAction::Depth(page_at)))
                                .content("Deeper"),
                        )),
                )),
            ));
        }

        if self.zoom != 0 {
            fields.push(text("zoom", format!("Zoomed to {}", root.name)));
        }
        fields.push(text(
            "frame",
            format!(
                "{} · {} · {:.1}% of capture",
                focus.name,
                sample_count(focus.samples),
                sample_share(focus.samples, total)
            ),
        ));
        if let Some(differential) = &self.differential {
            fields.push(text(
                "stack-delta",
                differential.detail(self.hovered.unwrap_or(self.zoom)),
            ));
        }
        if focus.parent != 0 {
            fields.push(text(
                "caller",
                format!("Caller {}", profile.frame(focus.parent).name),
            ));
        }
        if let Some(capture) = &self.capture {
            let capture = &capture.summary;
            if let Some(raw) = &capture.perf_data {
                fields.push(text(
                    "raw-recording",
                    format!("Raw perf recording saved to {}", raw.path.display()),
                ));
            }
            if let Some(warning) = &capture.perf_data_warning {
                fields.push(text("raw-recording-warning", warning));
            }
            if let Some(outcome) = profile_outcome(capture) {
                fields.push(text("workload-outcome", outcome));
            }
            fields.push(text(
                "stack-resolution",
                format!("{} unresolved frames", capture.unresolved_frames),
            ));
            if !capture.diagnostics.is_empty() {
                fields.push(KeyedView::new(
                    "perf-output",
                    Expander::new()
                        .automation_name("Perf output")
                        .is_expanded(self.perf_expanded)
                        .on_is_expanded_changed(ctx.callback({
                            let toggle = self.events();
                            move |value| toggle(GraphAction::PerfOutput(value))
                        }))
                        .slots([
                            SlotView::new(
                                ExpanderSlot::Header,
                                TextBlock::new().text("Perf output"),
                            ),
                            SlotView::new(
                                ExpanderSlot::Content,
                                TextBlock::new()
                                    .text(capture.diagnostics.join("\n"))
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                            ),
                        ]),
                ));
            }
        }
    }

    fn apply(&mut self, action: GraphAction) {
        match action {
            GraphAction::Query(query) if query != self.query => {
                self.search = Arc::new(self.profile.search(&query));
                self.query = query;
                self.current_match = None;
            }
            GraphAction::Match(next) => {
                let count = self.search.matches.len();
                if count == 0 {
                    return;
                }
                let index = match (next, self.current_match) {
                    (true, None) => 0,
                    (false, None) => count - 1,
                    (true, Some(index)) => (index + 1) % count,
                    (false, Some(index)) => (index + count - 1) % count,
                };
                self.current_match = Some(index);
                self.zoom(self.search.matches[index]);
            }
            GraphAction::Zoom(id) if self.profile.has_frame(id) => self.zoom(id),
            GraphAction::Up => self.zoom(self.profile.frame(self.zoom).parent),
            GraphAction::Depth(depth) => {
                let root = self.profile.frame(self.zoom);
                self.first_depth = depth.min(root.last_depth - root.depth);
                self.hovered = None;
            }
            GraphAction::PerfOutput(expanded) => self.perf_expanded = expanded,
            GraphAction::Hover(id) => {
                self.hovered = id.filter(|&id| self.profile.has_frame(id));
            }
            _ => (),
        }
    }
}

fn text(key: &str, value: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(value.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

fn sample_count(samples: u64) -> String {
    let unit = if samples == 1 { "sample" } else { "samples" };
    format!("{samples} {unit}")
}

fn profile_outcome(summary: &CpuProfileSummary) -> Option<String> {
    summary
        .workload
        .as_ref()
        .map(ToString::to_string)
        .or_else(|| summary.stopped_by_user.then(|| "Stopped by request".into()))
}

impl TerminalApp {
    pub(super) fn compare_saved_profiles(
        &mut self,
        before: ProfileInput,
        after: ProfileInput,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.flame_graph.pending.is_some() {
            return false;
        }
        self.set_diagnostics_drawer(Some(diagnostics::Drawer::FlameGraph));
        let ticket = self.flame_graph.begin("Comparing saved CPU profiles…");
        let rejected = message(Action::Finished(
            ticket.clone(),
            Err("CPU comparison worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let before = ProfileSource::open_for_comparison(before)
                        .context("Reading Before profile")?;
                    let after = ProfileSource::open_for_comparison(after)
                        .context("Reading After profile")?;
                    Ok(Some(Outcome::Compared {
                        view: Box::new(compare::ViewState::new(before, after)),
                        install_baseline: true,
                    }))
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::Finished(ticket, result))
            },
            rejected,
        );
        true
    }

    pub(super) fn with_flame_graph(&self, content: View, ctx: &ViewContext<Self>) -> View {
        let review_visible = self.flame_graph.comparison.is_some()
            && self
                .tabs
                .active()
                .is_some_and(|tab| matches!(tab.page, Page::OpenRouter(_)));
        let full = self.diagnostics_window_is_empty();
        let height = if full || review_visible {
            self.window_height
        } else {
            self.flame_graph.dock_height(self.window_height)
        };
        let width = if review_visible {
            (self.workspace_width() * 0.5).clamp(275.0, 1100.0)
        } else {
            self.workspace_width()
        };
        let panel = self
            .flame_graph
            .view(height, width, self, self.export.pending.is_none(), ctx);
        if full || review_visible {
            return self.diagnostics_layout(content, "flame-graph", panel, width);
        }
        let divider = self
            .flame_graph
            .divider
            .bottom_view(ctx, |epoch, motion| message(Action::Resize(epoch, motion)));
        Grid::new()
            .rows([
                GridLength::STAR,
                GridLength::Pixel(sidebar_resize::THICKNESS),
                GridLength::Pixel(height),
            ])
            .keyed_children([
                KeyedView::new("terminal", Border::new().content(content)),
                KeyedView::new("graph-divider", Border::new().grid_row(1).content(divider)),
                KeyedView::new(
                    "flame-graph",
                    Border::new()
                        .grid_row(2)
                        .automation_id(self.sidebar_focus_id("flame-graph"))
                        .background(Color::rgb(35, 35, 35))
                        .content(panel),
                ),
            ])
    }

    pub(super) fn flame_graph_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let panel = &mut self.flame_graph;
        match action {
            Action::Resize(epoch, motion) => {
                if panel.open
                    && let Some(height) = panel.divider.update(
                        epoch,
                        motion,
                        sidebar_resize::Side::Bottom,
                        panel.dock_height(self.window_height),
                        Panel::height_limits(self.window_height),
                    )
                {
                    panel.height = Some(height);
                }
            }
            Action::ReviewProfile(ticket, zoom) => {
                if let Some(graph) = self.flame_graph.review_graph()
                    && Arc::ptr_eq(&ticket, &graph.ticket)
                    && zoom == graph.zoom
                {
                    if self.openrouter_busy() {
                        self.flame_graph.status =
                            Some("Wait for the current analysis to finish.".into());
                    } else {
                        self.review_cpu_profile_with_openrouter(graph.profile.clone(), zoom, ctx);
                    }
                }
            }
            Action::Open => {
                self.command_reference.close();
                self.set_diagnostics_drawer(Some(diagnostics::Drawer::FlameGraph));
            }
            Action::Close => {
                panel.divider.cancel();
                panel.open = false;
                panel.inspection = None;
                if let Some(loaded) = &mut panel.loaded {
                    loaded.hovered = None;
                }
                self.close_empty_diagnostics_window(ctx);
            }
            Action::ReturnToComparison if panel.pending.is_none() && panel.capture.is_none() => {
                if panel.inspection.take().is_some() {
                    panel.status = None;
                }
            }
            Action::ReturnToComparison => (),
            Action::Differential
                if panel.open
                    && panel.pending.is_none()
                    && panel.capture.is_none()
                    && panel.inspection.is_none() =>
            {
                if let Some(view) = panel.comparison.as_ref().filter(|view| !view.symbols.open) {
                    let comparison = view.results.comparison().clone();
                    panel.status = None;
                    panel.inspection = Some(Inspection {
                        side: ProfileSide::After,
                        source: Loaded::differential(comparison.clone(), ProfileSide::After),
                        alternate: Some(Loaded::differential(comparison, ProfileSide::Before)),
                    });
                }
            }
            Action::DifferentialWidth(side, ticket)
                if panel.open && panel.pending.is_none() && panel.capture.is_none() =>
            {
                if let Some(inspection) = &mut panel.inspection
                    && inspection.side != side
                    && Arc::ptr_eq(&inspection.source.ticket, &ticket)
                    && let Some(alternate) = &mut inspection.alternate
                {
                    std::mem::swap(&mut inspection.source, alternate);
                    inspection.side = side;
                    inspection.source.hovered = None;
                    panel.status = None;
                }
            }
            Action::Differential | Action::DifferentialWidth(..) => (),
            Action::Stop(ticket) => {
                if panel
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &ticket))
                    && let Some(stop) = &panel.stop
                {
                    stop.request();
                    if let Some(activity) = &mut panel.activity {
                        activity.stopping();
                    }
                    panel.status = Some("Stop requested. Saving collected CPU samples…".into());
                }
            }
            Action::CompareRepeat => {
                if !panel.open || panel.pending.is_some() {
                    return;
                }
                let Some(after) = panel.visible_graph() else {
                    return;
                };
                let Some(before) = after
                    .capture
                    .as_ref()
                    .and_then(|capture| capture.original.clone())
                else {
                    return;
                };
                let after = after.source();
                let ticket = panel.begin("Comparing the original and repeated CPU profiles…");
                let rejected = message(Action::Finished(
                    ticket.clone(),
                    Err("CPU comparison worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let outcome = (!scope.is_cancelled()).then(|| Outcome::Compared {
                            view: Box::new(compare::ViewState::new(before, after)),
                            install_baseline: false,
                        });
                        message(Action::Finished(ticket, Ok(outcome)))
                    },
                    rejected,
                );
            }
            Action::Report(action) => self.cpu_report_action(action, ctx),
            Action::OpenFile(_) | Action::CompareFile | Action::Export(_) => {
                let export = matches!(action, Action::Export(_));
                let inspecting = export && panel.inspection.is_some();
                let recent = match &action {
                    Action::OpenFile(input) => input.clone(),
                    _ => None,
                };
                if panel.pending.is_some()
                    || (panel.comparison.is_some() && recent.is_none() && !inspecting)
                {
                    return;
                }
                let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
                    return;
                };
                let loaded = if export {
                    panel.visible_graph()
                } else {
                    panel.loaded.as_ref()
                };
                if let Action::Export(source) = &action
                    && !loaded.is_some_and(|loaded| Arc::ptr_eq(source, &loaded.ticket))
                {
                    return;
                }
                let path =
                    loaded.map_or_else(|| self.store.path().into(), |loaded| loaded.path.clone());
                let compare = matches!(action, Action::CompareFile);
                let before = loaded.filter(|_| compare).map(Loaded::source);
                let profile = loaded.map(|loaded| loaded.profile.clone());
                let zoom = loaded.map_or(0, |loaded| loaded.zoom);
                let differential = loaded.and_then(|loaded| loaded.differential.clone());
                let ticket = panel.begin(if recent.is_some() {
                    "Opening folded stacks…"
                } else if export {
                    "Choose an SVG destination…"
                } else if compare {
                    "Choose the after profile…"
                } else {
                    "Choose a folded stacks file…"
                });
                let rejected = message(Action::Finished(
                    ticket.clone(),
                    Err("File worker unavailable".into()),
                ));
                ctx.spawn_background_with_rejection(
                    move |scope| {
                        let result = (|| -> anyhow::Result<_> {
                            let input = if let Some(input) = recent {
                                input
                            } else {
                                let Some(file) = file_picker::pick(
                                    owner,
                                    file_picker::Purpose::FlameGraph { path, export },
                                )?
                                else {
                                    return Ok(None);
                                };
                                file.path.into()
                            };
                            if scope.is_cancelled() {
                                return Ok(None);
                            }
                            if export {
                                let profile =
                                    profile.context("Open folded stacks before exporting")?;
                                plot::export(
                                    &profile,
                                    zoom,
                                    &input.files.path,
                                    differential.as_ref(),
                                )?;
                                Ok(Some(Outcome::Exported))
                            } else if compare {
                                let before = before.context("Open a before profile to compare")?;
                                let after = ProfileSource::open_for_comparison(input)?;
                                Ok(Some(Outcome::Compared {
                                    view: Box::new(compare::ViewState::new(before, after)),
                                    install_baseline: false,
                                }))
                            } else {
                                Ok(Some(Outcome::Opened(ProfileSource::open(input)?)))
                            }
                        })()
                        .map_err(|error| format!("{error:#}"));
                        message(Action::Finished(ticket, result))
                    },
                    rejected,
                );
            }
            Action::Compare(action) => {
                let Some(view) = panel.comparison.as_mut().filter(|_| {
                    panel.pending.is_none() && panel.inspection.is_none() && panel.capture.is_none()
                }) else {
                    return;
                };
                match action {
                    compare::Action::Back => panel.back_from_comparison(),
                    compare::Action::Swap(revision) => {
                        if !panel.open || !Arc::ptr_eq(view.results.comparison(), &revision) {
                            return;
                        }
                        let snapshot = view.clone();
                        let ticket = panel.begin("Swapping CPU profiles…");
                        let rejected = message(Action::Finished(
                            ticket.clone(),
                            Err("CPU comparison worker unavailable".into()),
                        ));
                        ctx.spawn_background_with_rejection(
                            move |scope| {
                                let outcome = (!scope.is_cancelled()).then(|| {
                                    Outcome::ComparisonSwapped(Box::new(snapshot.swapped()))
                                });
                                message(Action::Finished(ticket, Ok(outcome)))
                            },
                            rejected,
                        );
                    }
                    compare::Action::Query(query) => view.query = query,
                    compare::Action::Page(forward) => view.page(forward),
                    compare::Action::Select(comparison, id) => view.select(&comparison, id),
                    compare::Action::CaptureSettingsExpanded(expanded) => {
                        view.capture_settings_expanded(expanded);
                    }
                    compare::Action::VerifyReport(side) => {
                        self.choose_cpu_comparison_report(side, ctx)
                    }
                    compare::Action::Inspect(side) => {
                        if panel.open
                            && let Some((profile, path, frame)) = view.selected_source(side)
                        {
                            panel.status = None;
                            panel.inspection = Some(Inspection {
                                side,
                                source: Loaded::new(profile, path, None, frame),
                                alternate: None,
                            });
                        }
                    }
                    compare::Action::OpenRouter => {
                        if panel.open
                            && let Some((evidence, source)) = view.openrouter_preview()
                        {
                            self.review_cpu_comparison_with_openrouter(evidence, source, ctx);
                        }
                    }
                    compare::Action::Export => {
                        if let Some(write) = view.export_writer() {
                            self.begin_text_export(text_export::Subject::CpuComparison, write, ctx);
                        }
                    }
                    compare::Action::Filter => {
                        if view.symbols.open || view.results.matches_query(&view.query) {
                            return;
                        }
                        let query = view.query.clone();
                        let comparison = view.results.comparison().clone();
                        let ticket = panel.begin("Filtering changed call stacks…");
                        let rejected = message(Action::Finished(
                            ticket.clone(),
                            Err("Filter worker unavailable".into()),
                        ));
                        ctx.spawn_background_with_rejection(
                            move |scope| {
                                let outcome = (!scope.is_cancelled()).then(|| {
                                    Outcome::ComparisonFiltered(comparison.filter(&query))
                                });
                                message(Action::Finished(ticket, Ok(outcome)))
                            },
                            rejected,
                        );
                    }
                    compare::Action::Symbols(action) => {
                        if !panel.open {
                            return;
                        }
                        let Some((query, sort)) = view.apply_symbols(action) else {
                            return;
                        };
                        let profiles = view.results.comparison().profiles().clone();
                        let ticket = panel.begin("Comparing CPU symbols…");
                        let rejected = message(Action::Finished(
                            ticket.clone(),
                            Err("CPU symbol comparison worker unavailable".into()),
                        ));
                        ctx.spawn_background_with_rejection(
                            move |scope| {
                                let outcome = (!scope.is_cancelled()).then(|| {
                                    Outcome::ComparisonSymbols(Arc::new(SymbolComparison::new(
                                        profiles, &query, sort,
                                    )))
                                });
                                message(Action::Finished(ticket, Ok(outcome)))
                            },
                            rejected,
                        );
                    }
                    compare::Action::CallerPaths(action) => {
                        if !panel.open {
                            return;
                        }
                        let Some((symbol, sort)) = view.apply_caller_paths(action) else {
                            return;
                        };
                        let profiles = view.results.comparison().profiles().clone();
                        let ticket = panel.begin("Comparing CPU caller paths…");
                        let rejected = message(Action::Finished(
                            ticket.clone(),
                            Err("CPU caller-path comparison worker unavailable".into()),
                        ));
                        ctx.spawn_background_with_rejection(
                            move |scope| {
                                let outcome = (!scope.is_cancelled()).then(|| {
                                    Outcome::ComparisonCallPaths(
                                        compare::call_paths::Results::compare(
                                            profiles, symbol, sort,
                                        ),
                                    )
                                });
                                message(Action::Finished(ticket, Ok(outcome)))
                            },
                            rejected,
                        );
                    }
                }
            }
            Action::Finished(ticket, result) => {
                if panel
                    .pending
                    .take_if(|pending| Arc::ptr_eq(pending, &ticket))
                    .is_none()
                {
                    return;
                }
                panel.status = None;
                panel.stop = None;
                self.diagnostic_control.finish(&ticket, &result);
                if let Some(activity) = &mut panel.activity {
                    activity.finish(&ticket, &result, |outcome| match outcome {
                        Outcome::Captured(source, capture) => {
                            let outcome = profile_outcome(&capture.summary)
                                .map_or_else(String::new, |outcome| format!("\n{outcome}"));
                            let report = match &source.report {
                                Some(report::Source::Verified(verified)) => {
                                    format!("\nVerified report · {}", verified.path.display())
                                }
                                Some(report::Source::Unavailable(warning)) => {
                                    format!("\n{warning}")
                                }
                                _ => String::new(),
                            };
                            Some(format!(
                                "Saved CPU profile{outcome}{report}\n{}",
                                source.path.display()
                            ))
                        }
                        _ => None,
                    });
                }
                match result {
                    Ok(Some(Outcome::Opened(mut source))) => {
                        panel.activity = None;
                        panel.capture = None;
                        let path = source.path.clone();
                        let report = source
                            .report
                            .as_mut()
                            .and_then(report::Source::take_history_path);
                        panel.load_saved(source);
                        self.remember_diagnostic_file(ArtifactKind::CpuProfile, path, report, ctx);
                    }
                    Ok(Some(Outcome::Compared {
                        mut view,
                        install_baseline,
                    })) => {
                        let [before_report, after_report] = view.take_history_report_paths();
                        let sides = view
                            .results
                            .comparison()
                            .paths()
                            .clone()
                            .map(|path| vec![path]);
                        let before = if install_baseline {
                            let source = view.source(ProfileSide::Before);
                            let path = source.path.clone();
                            panel.activity = None;
                            panel.capture = None;
                            panel.load_saved(source);
                            Some(path)
                        } else {
                            None
                        };
                        let path = view.after_path().to_owned();
                        panel.comparison = Some(*view);
                        panel.inspection = None;
                        if let Some(loaded) = &mut panel.loaded {
                            loaded.hovered = None;
                        }
                        if let Some(before) = before {
                            self.remember_diagnostic_file(
                                ArtifactKind::CpuProfile,
                                before,
                                before_report,
                                ctx,
                            );
                        }
                        self.remember_diagnostic_file(
                            ArtifactKind::CpuProfile,
                            path,
                            after_report,
                            ctx,
                        );
                        self.remember_diagnostic_comparison(ArtifactKind::CpuProfile, sides, ctx);
                    }
                    Ok(Some(Outcome::ComparisonFiltered(results))) => {
                        if let Some(comparison) = &mut panel.comparison {
                            comparison.filtered(results);
                        }
                    }
                    Ok(Some(Outcome::ComparisonSwapped(view))) => {
                        panel.comparison = Some(*view);
                    }
                    Ok(Some(Outcome::ComparisonSymbols(results))) => {
                        if let Some(comparison) = &mut panel.comparison {
                            comparison.symbols.set_results(results);
                        }
                    }
                    Ok(Some(Outcome::ComparisonCallPaths(results))) => {
                        if let Some(comparison) = &mut panel.comparison {
                            comparison.set_caller_paths(results);
                        }
                    }
                    Ok(Some(Outcome::ComparisonReport(side, report))) => {
                        if let Some(comparison) = &mut panel.comparison {
                            let source = comparison.source(side);
                            let report_path = report.path.clone();
                            if side == ProfileSide::Before
                                && let Some(loaded) = &mut panel.loaded
                                && Arc::ptr_eq(&loaded.profile, &source.profile)
                            {
                                loaded.report = Some(report::Source::Verified(report.clone()));
                            }
                            panel.status = Some(comparison.attach_report(side, report).into());
                            self.remember_diagnostic_file(
                                ArtifactKind::CpuProfile,
                                source.path,
                                Some(report_path),
                                ctx,
                            );
                        }
                    }
                    Ok(Some(Outcome::Processes(picker))) => {
                        if let Some(form) = &mut panel.capture {
                            form.picker = Some(picker);
                        }
                    }
                    Ok(Some(Outcome::Reviewed(review))) => {
                        if let Some(form) = &mut panel.capture {
                            form.reviewed(*review);
                        }
                    }
                    Ok(Some(Outcome::PerfUnavailable(connection, help))) => {
                        if let Some(form) = &mut panel.capture {
                            form.perf_unavailable(connection, help);
                        }
                    }
                    Ok(Some(Outcome::Captured(source, capture))) => {
                        let path = source.path.clone();
                        let verified = match &source.report {
                            Some(report::Source::Verified(verified)) => Some(verified.path.clone()),
                            _ => None,
                        };
                        panel.status = Some(
                            if matches!(source.report, Some(report::Source::Unavailable(_))) {
                                "Captured CPU profile · Check the report warning"
                            } else {
                                "Captured CPU profile"
                            }
                            .into(),
                        );
                        panel.load(source, Some(capture));
                        panel.capture = None;
                        self.remember_diagnostic_capture(
                            ArtifactKind::CpuProfile,
                            path,
                            verified,
                            ctx,
                        );
                    }
                    Ok(Some(Outcome::Destination(recording))) => {
                        self.start_cpu_capture(*recording, ctx);
                    }
                    Ok(Some(Outcome::Exported)) => {
                        panel.status = Some("Saved flame graph SVG".into())
                    }
                    Ok(Some(Outcome::Report(result))) => {
                        if let Some((profile, report)) = report::finish(panel, result) {
                            self.remember_diagnostic_file(
                                ArtifactKind::CpuProfile,
                                profile,
                                Some(report),
                                ctx,
                            );
                        }
                    }
                    Ok(Some(Outcome::Settings(result))) => capture::settings::finish(panel, result),
                    Ok(Some(Outcome::Hotspots(source, results))) => {
                        if let Some(graph) = panel.graph_source(&source) {
                            graph.hotspots.set_results(results);
                        }
                    }
                    Ok(Some(Outcome::HotspotPaths(source, paths))) => {
                        if let Some(graph) = panel.graph_source(&source) {
                            graph.hotspots.set_paths(paths);
                        }
                    }
                    Ok(None) => (),
                    Err(error) => panel.status = Some(error),
                }
            }
            Action::Graph(ticket, action) => {
                if let Some(graph) = panel
                    .graph_input(&ticket)
                    .filter(|graph| !graph.hotspots.open)
                {
                    graph.apply(action);
                }
            }
            Action::Hotspots(ticket, action) => hotspots::update(panel, ticket, action, ctx),
            Action::Capture(action) => self.cpu_capture_action(action, ctx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_uses_half_the_window_and_restores_a_preference_after_a_short_window() {
        let mut panel = Panel::default();
        assert_eq!(panel.dock_height(900.0), 450.0);
        panel.height = Some(510);
        assert!((200.0..230.0).contains(&panel.dock_height(360.0)));
        assert_eq!(panel.dock_height(0.0), 0.0);
        assert_eq!(panel.dock_height(900.0), 510.0);
    }
}
