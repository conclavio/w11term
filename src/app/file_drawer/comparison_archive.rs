use super::*;
use crate::app::command_history::{OutputCapture, ReferenceFile};
use crate::app::pane_text::Refresh;
use comparison_view::Differences;
use w11term::sftp::{ComparisonArchive, PaneTextSide as Side};
use wezterm_term::CompletedCommand;

#[derive(Clone)]
pub enum Action {
    Open,
    Loaded(Arc<()>, Result<Option<Arc<Review>>, String>),
    Inspect(Arc<()>, comparison_view::Action),
    Analyze(Arc<()>, ReviewChoice),
    Resume(Arc<()>),
    Refresh(Arc<()>),
    Refreshed(Arc<()>, Result<Arc<Review>, String>),
    Pin(Arc<()>, Side),
    Export(Arc<()>, comparison_export::Format),
    Exported(Arc<()>, Result<Option<PathBuf>, String>),
    Close(Arc<()>),
}

pub struct Review {
    pub(super) archive: ComparisonArchive,
    pub(super) difference: Differences,
    saved_run: Option<SavedRun>,
}

// Switching sides reuses the exact file and command that were reviewed,
// even if the file changes or the command rotates out of pane history.
#[derive(Clone)]
struct SavedRun {
    pair: Arc<ComparisonArchive>,
    side: Side,
    selected: OutputCapture,
    command: Arc<CompletedCommand>,
}

impl SavedRun {
    fn review(self) -> Result<Arc<Review>> {
        let archive = self.pair.compare_with_command(
            self.side,
            (
                self.selected.pane,
                self.selected.link.generation,
                &self.command,
            ),
        )?;
        Ok(Review::build(archive, Some(self)))
    }

    fn other(&self) -> Self {
        let side = match self.side {
            Side::Before => Side::After,
            Side::After => Side::Before,
        };
        Self {
            side,
            ..self.clone()
        }
    }
}

impl Review {
    fn open(path: &Path) -> Result<Arc<Self>> {
        ComparisonArchive::open(path).map(Self::new)
    }

    pub(super) fn new(archive: ComparisonArchive) -> Arc<Self> {
        Self::build(archive, None)
    }

    fn build(archive: ComparisonArchive, saved_run: Option<SavedRun>) -> Arc<Self> {
        let difference = Differences::new(archive.before().1, archive.after().1);
        Arc::new(Self {
            archive,
            difference,
            saved_run,
        })
    }

    pub(super) fn inspect(
        &self,
        state: &mut comparison_view::State,
        action: comparison_view::Action,
    ) -> bool {
        state.update(
            action,
            &self.difference,
            self.archive.before().1,
            self.archive.after().1,
        )
    }

    // The source labels may identify accounts, commands or paths. Use
    // neutral side names for the displayed lines and the editable copy.
    fn snapshots<'a>(&'a self, state: &comparison_view::State) -> comparison_view::Snapshots<'a> {
        comparison_view::Snapshots {
            before: self.archive.before().1,
            after: self.archive.after().1,
            labels: ("Removed", "Added"),
            difference: self.difference.selected(state),
            wrap: true,
        }
    }

    fn exit_change(&self) -> Option<String> {
        let [before, after] = self.archive.command_exit_codes()?;
        let status =
            |code: Option<i32>| code.map_or_else(|| "unknown".to_string(), |c| c.to_string());
        (before != after).then(|| {
            format!(
                "Exit code changed from {} to {}.",
                status(before),
                status(after)
            )
        })
    }

    fn has_command_change(&self) -> bool {
        self.archive
            .command_exit_codes()
            .is_some_and(|[before, after]| before != after)
            || self
                .archive
                .command_durations_ms()
                .and_then(w11term::command_timing::delta_ms)
                .is_some_and(|delta| delta != 0)
    }

    pub(super) fn can_analyze(&self, state: &comparison_view::State) -> bool {
        let snapshots = self.snapshots(state);
        snapshots.can_analyze(state)
            || (snapshots.difference.is_empty() && self.has_command_change())
    }

    pub(super) fn analysis_text(&self, state: &comparison_view::State) -> Option<String> {
        let snapshots = self.snapshots(state);
        let times = self
            .archive
            .command_durations_ms()
            .filter(|pair| pair.iter().any(Option::is_some));
        let title = if self.archive.command_exit_codes().is_some()
            || self.saved_run.is_some()
            || times.is_some()
        {
            "Command output comparison"
        } else if self.archive.is_pane_text() {
            "Pane text comparison"
        } else {
            "File comparison"
        };
        let mut evidence = Vec::new();
        if snapshots.difference.is_empty() {
            if !self.has_command_change() {
                return None;
            }
            evidence.push(title.to_owned());
        }
        evidence.extend(self.exit_change());
        if let Some(times) = times {
            evidence.push("Client-observed shell time (reference → selected)".into());
            evidence.push(crate::app::command_history::comparison_timing(times));
            if snapshots.difference.is_empty() {
                let note = if snapshots.before == snapshots.after {
                    "No output changes."
                } else {
                    "No output changes under the selected comparison settings."
                };
                evidence.push(note.into());
            }
        }
        if !snapshots.difference.is_empty() {
            // A filter miss or stale page must never turn into a metadata-only review.
            evidence.push(snapshots.analysis_with_heading(state, title)?);
        }
        Some(evidence.join("\n"))
    }

    pub(super) fn keyboard_field(&self, state: &comparison_view::State) -> Option<SearchField> {
        state.keyboard_field(&self.difference)
    }

    pub(super) fn contents(
        &self,
        identical: &str,
        state: &comparison_view::State,
        panel: Option<&Panel>,
        inspect: impl Fn(comparison_view::Action) -> Message + Clone + 'static,
        context: &ViewContext<TerminalApp>,
    ) -> View {
        let label = |text: &str| {
            TextBlock::new()
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
        };
        let source = |name: &str, side: Side| -> View {
            let caption = if self.archive.is_pane_text() {
                label(&w11term::diagnostic_text::path_preview(name, 192))
            } else {
                label(name)
            };
            let text = caption
                .max_lines(3)
                .text_trimming(TextTrimming::CharacterEllipsis);
            let Some(panel) = panel.filter(|_| self.archive.is_pane_text()) else {
                return text.into();
            };
            let pinned = panel.pinned == Some(side);
            let description = match (side, pinned) {
                (Side::Before, false) => "Use first capture as pane text reference",
                (Side::After, false) => "Use second capture as pane text reference",
                (Side::Before, true) => "First capture is the pane text reference",
                (Side::After, true) => "Second capture is the pane text reference",
            };
            let ticket = panel.ticket.clone();
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(6.0)
                .children((
                    Button::new()
                        .automation_name(description)
                        .style(ButtonStyle::Subtle)
                        .min_width(84.0)
                        .padding(6.0)
                        .is_enabled(!panel.busy && !pinned)
                        .on_click(context.callback(move |_| {
                            Message::SavedFileComparison(Action::Pin(ticket.clone(), side))
                        }))
                        .content(
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(5.0)
                                .children((
                                    FontIcon::new().glyph(if pinned {
                                        "\u{e73e}"
                                    } else {
                                        "\u{e718}"
                                    }),
                                    TextBlock::new().text(if pinned { "Pinned" } else { "Pin" }),
                                )),
                        ),
                    text.grid_column(1)
                        .vertical_alignment(VerticalAlignment::Center),
                ))
        };
        let sources = StackPanel::new().spacing(6.0).children((
            source(self.archive.before().0, Side::Before),
            source(self.archive.after().0, Side::After),
            self.archive
                .command_durations_ms()
                .map_or_else(View::empty, |times| {
                    label(&crate::app::command_history::comparison_timing(times)).into()
                }),
            match self.exit_change() {
                Some(change) => label(&change).into(),
                None if self.saved_run.is_some() && self.archive.command_exit_codes().is_none() => {
                    label("Comparing text only. The saved file has no recorded exit codes.").into()
                }
                _ => View::empty(),
            },
        ));
        let snapshots = self.snapshots(state);
        if snapshots.difference.is_empty() {
            let identical = crate::app::text_diff::match_message(state.options, identical);
            return StackPanel::new()
                .spacing(6.0)
                .children((sources, label(identical)));
        }
        let changes = snapshots.changes(state, inspect, View::empty(), context);
        StackPanel::new().spacing(6.0).children((sources, changes))
    }

    fn view(&self, panel: &Panel, can_pin: bool, context: &ViewContext<TerminalApp>) -> View {
        let ticket = panel.ticket.clone();
        let view_ticket = ticket.clone();
        let export = |label: &'static str, format| {
            let ticket = ticket.clone();
            Button::new()
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(!panel.busy)
                .on_click(context.callback(move |_| {
                    Message::SavedFileComparison(Action::Export(ticket.clone(), format))
                }))
                .content(label)
        };
        let mode_ticket = ticket.clone();
        let mode = self.difference.toggle(
            &panel.state,
            !panel.busy,
            move |action| {
                Message::SavedFileComparison(Action::Inspect(mode_ticket.clone(), action))
            },
            context,
        );
        let refresh_action = match (&panel.source, &self.saved_run) {
            (SourceKind::Command, Some(saved)) => Some(match saved.side {
                Side::After => ("Use first saved capture", "Use first capture", "\u{e8ab}"),
                Side::Before => ("Use second saved capture", "Use second capture", "\u{e8ab}"),
            }),
            (SourceKind::Pane(Some(Refresh::Both(_))), _) => {
                Some(("Refresh both panes", "Refresh both", "\u{e72c}"))
            }
            (SourceKind::Pane(Some(Refresh::Current(..))), _) => {
                Some(("Refresh current pane", "Refresh current", "\u{e72c}"))
            }
            _ => None,
        };
        let tools = if let Some((name, label, glyph)) = refresh_action {
            let refresh = ticket.clone();
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    Button::new()
                        .automation_name(name)
                        .style(ButtonStyle::Subtle)
                        .padding(6.0)
                        .is_enabled(!panel.busy)
                        .on_click(context.callback(move |_| {
                            Message::SavedFileComparison(Action::Refresh(refresh.clone()))
                        }))
                        .content(
                            StackPanel::new()
                                .orientation(Orientation::Horizontal)
                                .spacing(5.0)
                                .children((
                                    FontIcon::new().glyph(glyph),
                                    TextBlock::new().text(label),
                                )),
                        ),
                    mode,
                ))
        } else {
            mode
        };
        let choose = |label: &'static str, choice| {
            let revision = panel.revision.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .padding(8.0)
                .is_enabled(!panel.busy)
                .on_click(context.callback(move |_| {
                    Message::SavedFileComparison(Action::Analyze(revision.clone(), choice))
                }))
                .content(label)
        };
        let actions = if let Some(target) = panel.question {
            analysis::choices(target, choose)
        } else {
            let analyze = if self.can_analyze(&panel.state) {
                choose("Analyze…", ReviewChoice::Ask)
            } else {
                View::empty()
            };
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    export(
                        "Save full differences…",
                        comparison_export::Format::TextReport,
                    ),
                    analyze,
                ))
        };
        StackPanel::new().spacing(6.0).children((
            tools,
            self.contents(
                if self.archive.is_pane_text() {
                    "The captured text is identical."
                } else {
                    "The captured files are identical."
                },
                &panel.state,
                can_pin.then_some(panel),
                move |action| {
                    Message::SavedFileComparison(Action::Inspect(view_ticket.clone(), action))
                },
                context,
            ),
            actions,
            if !matches!(panel.source, SourceKind::Archive(_)) {
                export(
                    "Save reopenable comparison…",
                    comparison_export::Format::Archive,
                )
            } else {
                View::empty()
            },
            panel.status.as_ref().map_or_else(View::empty, |status| {
                TextBlock::new()
                    .text(status)
                    .text_wrapping(TextWrapping::Wrap)
                    .into()
            }),
        ))
    }
}

enum SourceKind {
    // Only an explicit Diagnostics open participates in Diagnostics history.
    Archive(Option<PathBuf>),
    Command,
    CommandFile,
    HostGroup,
    Pane(Option<Refresh>),
    Search(Box<pane_picker::TextReturn>),
}

pub(in crate::app) struct Panel {
    source: SourceKind,
    ticket: Arc<()>,
    revision: Arc<()>,
    question: Option<openrouter_assistance::QuoteTarget>,
    review: Option<Result<Arc<Review>, String>>,
    state: comparison_view::State,
    pinned: Option<Side>,
    busy: bool,
    status: Option<String>,
}

impl Panel {
    pub(in crate::app) fn ticket(&self) -> Arc<()> {
        self.ticket.clone()
    }

    pub(in crate::app) fn title(&self) -> &'static str {
        match self.source {
            SourceKind::Archive(_) if matches!(&self.review, Some(Ok(r)) if r.archive.command_exit_codes().is_some()) => {
                "Saved command comparison"
            }
            SourceKind::Archive(_) if matches!(&self.review, Some(Ok(r)) if r.archive.is_pane_text()) => {
                "Saved pane text comparison"
            }
            SourceKind::Archive(_) => "Saved file comparison",
            SourceKind::Command => "Compare with saved command",
            SourceKind::CommandFile => "Compare command with text file",
            SourceKind::HostGroup => "SSH file comparison",
            SourceKind::Pane(_) | SourceKind::Search(_) => "Pane text comparison",
        }
    }

    fn reset_review_choice(&mut self) {
        self.revision = Arc::new(());
        self.question = None;
    }

    pub(super) fn resume_message(&self) -> Message {
        Message::SavedFileComparison(Action::Resume(self.ticket()))
    }

    fn prepare_return(&mut self) {
        // A comparison over Analysis is a snapshot. Leave live capture and
        // picker actions in their original pane, even if that pane survives.
        if matches!(self.source, SourceKind::Pane(_) | SourceKind::Search(_)) {
            self.source = SourceKind::Pane(None);
        }
        self.pinned = None;
        self.status = None;
        self.reset_review_choice();
        self.state.renew_controls();
        self.ticket = Arc::new(());
    }

    fn choose_analysis(
        &mut self,
        revision: &Arc<()>,
        choice: ReviewChoice,
        available: bool,
        current: Option<openrouter_assistance::QuoteTarget>,
    ) -> Option<(Option<openrouter_assistance::QuoteTarget>, String)> {
        if self.busy || !Arc::ptr_eq(revision, &self.revision) {
            return None;
        }
        let text = self
            .review
            .as_ref()?
            .as_ref()
            .ok()?
            .analysis_text(&self.state)?;
        match choice.resolve(self.question, current, available) {
            analysis::Decision::Review(target) => Some((target, text)),
            analysis::Decision::Stay { offer, notice } => {
                self.reset_review_choice();
                self.question = offer;
                self.status = notice.map(str::to_owned);
                None
            }
        }
    }

    fn refreshed(&mut self, result: Result<Arc<Review>, String>) {
        self.busy = false;
        self.reset_review_choice();
        match result {
            Ok(review) => {
                self.state.refreshed(
                    &review.difference,
                    review.archive.before().1,
                    review.archive.after().1,
                );
                let current_only =
                    matches!(self.source, SourceKind::Pane(Some(Refresh::Current(..))));
                // A pin stays on the original capture, never on its replacement.
                if !current_only || self.pinned == Some(Side::After) {
                    self.pinned = None;
                }
                self.review = Some(Ok(review));
                if matches!(self.source, SourceKind::Command) {
                    self.status = None;
                    return;
                }
                self.status = Some(
                    if current_only {
                        "Current pane refreshed"
                    } else {
                        "Both panes refreshed"
                    }
                    .into(),
                );
            }
            Err(reason) => {
                self.status = Some(format!("Kept the previous comparison. {reason}"));
            }
        }
    }

    pub(in crate::app) fn keyboard_field(&self) -> Option<SearchField> {
        self.review
            .as_ref()?
            .as_ref()
            .ok()?
            .keyboard_field(&self.state)
    }

    pub(in crate::app) fn dialog(
        &self,
        can_pin: bool,
        context: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let body = match self.review.as_ref()? {
            Ok(review) => review.view(self, can_pin, context),
            Err(error) => TextBlock::new()
                .text(format!("Could not open the comparison. {error}"))
                .text_wrapping(TextWrapping::Wrap)
                .into(),
        };
        let ticket = self.ticket.clone();
        Some(
            ContentDialog::new()
                .title(self.title())
                .close_button_text("Close comparison")
                .is_open(true)
                .on_closed(
                    context.callback(move |_| {
                        Message::SavedFileComparison(Action::Close(ticket.clone()))
                    }),
                )
                .content(StackPanel::new().min_width(280.0).children((body,))),
        )
    }
}

impl TerminalApp {
    pub(in crate::app) fn step_file_changes(
        &mut self,
        id: u64,
        forward: bool,
        context: &ComponentContext<Self>,
    ) {
        let expected = Some(SearchField::FileChanges(id));
        if let Some(panel) = &self.saved_file_comparison {
            if panel.keyboard_field() == expected {
                let action = Action::Inspect(
                    panel.ticket.clone(),
                    comparison_view::Action::Step(id, forward),
                );
                self.saved_file_comparison_action(action, context);
            }
            return;
        }
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
            && tab.files.keyboard_search(tab.session.pane_id) == expected
            && let Some(action) = tab
                .files
                .preview_change_key(tab.session.pane_id, id, forward)
                .or_else(|| {
                    tab.files
                        .folder_change_key(tab.session.pane_id, id, forward)
                })
        {
            self.file_action(action, context);
        }
    }

    pub(in crate::app) fn inspect_group_snapshots(
        &mut self,
        [(left, before), (right, after)]: [(String, Arc<str>); 2],
        context: &ComponentContext<Self>,
    ) {
        self.start_file_comparison(
            SourceKind::HostGroup,
            move || {
                let archive =
                    ComparisonArchive::new((left, before.to_string()), (right, after.to_string()))?;
                Ok(Some(Review::new(archive)))
            },
            context,
        );
    }

    pub(in crate::app) fn inspect_pane_text(
        &mut self,
        refresh: Option<Refresh>,
        load: impl FnOnce() -> Result<ComparisonArchive> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.start_file_comparison(
            SourceKind::Pane(refresh),
            move || load().map(Review::new).map(Some),
            context,
        );
    }

    pub(in crate::app) fn inspect_search_context(
        &mut self,
        search: Box<pane_picker::TextReturn>,
        load: impl FnOnce() -> Result<ComparisonArchive> + Send + 'static,
        context: &ComponentContext<Self>,
    ) {
        self.start_file_comparison(
            SourceKind::Search(search),
            move || load().map(Review::new).map(Some),
            context,
        );
    }

    pub(in crate::app) fn compare_with_saved_command(
        &mut self,
        selected: OutputCapture,
        command: Arc<CompletedCommand>,
        source: ReferenceFile,
        context: &ComponentContext<Self>,
    ) {
        let owner = crate::input::window().map(|window| window.0 as usize);
        let (kind, purpose) = match source {
            ReferenceFile::Comparison => (
                SourceKind::Command,
                file_picker::Purpose::FileComparisonArchive { save: false },
            ),
            ReferenceFile::Text => (
                SourceKind::CommandFile,
                file_picker::Purpose::CompareLocalFile,
            ),
        };
        self.start_file_comparison(
            kind,
            move || {
                let owner = owner.context("The window is unavailable")?;
                let Some(file) = file_picker::pick(owner, purpose)? else {
                    return Ok(None);
                };
                if source == ReferenceFile::Text {
                    let text = w11term::sftp::local_preview_text(
                        &file.path,
                        &w11term::sftp::TransferCancel::default(),
                    )?;
                    let archive = ComparisonArchive::command_with_file(
                        text,
                        None,
                        (selected.pane, selected.link.generation, &command),
                    )?;
                    return Ok(Some(Review::new(archive)));
                }
                let saved = SavedRun {
                    pair: Arc::new(ComparisonArchive::open(&file.path)?),
                    side: Side::After,
                    selected,
                    command,
                };
                saved.review().map(Some)
            },
            context,
        );
    }

    pub(in crate::app) fn open_saved_file_comparison(
        &mut self,
        path: PathBuf,
        context: &ComponentContext<Self>,
    ) -> bool {
        self.start_file_comparison(
            SourceKind::Archive(Some(path.clone())),
            move || Review::open(&path).map(Some),
            context,
        )
    }

    fn start_file_comparison(
        &mut self,
        source: SourceKind,
        load: impl FnOnce() -> Result<Option<Arc<Review>>> + Send + 'static,
        context: &ComponentContext<Self>,
    ) -> bool {
        if !self.can_open_window_dialog() {
            return false;
        }
        let ticket = Arc::new(());
        self.saved_file_comparison = Some(Panel {
            source,
            ticket: ticket.clone(),
            revision: Arc::new(()),
            question: None,
            review: None,
            state: comparison_view::State::default(),
            pinned: None,
            busy: false,
            status: None,
        });
        self.keyboard.set_modal(true);
        let ready =
            move |result| Message::SavedFileComparison(Action::Loaded(ticket.clone(), result));
        let rejected = ready(Err("The comparison reader is unavailable.".into()));
        context.spawn_background_with_rejection(
            move |_| ready(load().map_err(|error| format!("{error:#}"))),
            rejected,
        );
        true
    }

    pub(in crate::app) fn saved_file_comparison_action(
        &mut self,
        action: Action,
        context: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open => {
                let owner = crate::input::window().map(|window| window.0 as usize);
                self.start_file_comparison(
                    SourceKind::Archive(None),
                    move || {
                        let owner = owner.context("The window is unavailable")?;
                        file_picker::pick(
                            owner,
                            file_picker::Purpose::FileComparisonArchive { save: false },
                        )?
                        .map(|file| Review::open(&file.path))
                        .transpose()
                    },
                    context,
                );
            }
            Action::Loaded(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                {
                    self.diagnostic_control.finish(&ticket, &result);
                    panel.review = result.transpose();
                    self.keyboard.watch_search_field(panel.keyboard_field());
                    if panel.review.is_none() {
                        self.close_saved_file_comparison(context);
                    } else if let (SourceKind::Archive(Some(path)), Some(Ok(_))) =
                        (&panel.source, &panel.review)
                    {
                        let path = path.clone();
                        self.remember_diagnostic(
                            w11term::diagnostic_history::Kind::FileComparison,
                            [path],
                            context,
                        );
                    }
                }
            }
            Action::Inspect(ticket, action) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                    && !panel.busy
                    && let Some(Ok(review)) = &panel.review
                    && review.inspect(&mut panel.state, action)
                {
                    panel.reset_review_choice();
                    self.keyboard.watch_search_field(panel.keyboard_field());
                }
            }
            Action::Analyze(revision, choice) => {
                // Check other dialogs without counting this one. The last
                // standalone window must stay alive until the tab takes over.
                let Some(mut panel) = self.saved_file_comparison.take() else {
                    return;
                };
                let Some((target, text)) = panel.choose_analysis(
                    &revision,
                    choice,
                    self.can_start_analysis(),
                    self.file_question(None),
                ) else {
                    self.saved_file_comparison = Some(panel);
                    return;
                };
                self.release_comparison(&panel);
                if self.review_file_text(None, target, text, context)
                    && let Some(id) = self.tabs.active_id()
                    && let Some(Page::OpenRouter(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    panel.prepare_return();
                    page.file_return = Some(analysis::Return::Comparison(Box::new(panel)));
                } else {
                    self.restore_comparison(panel);
                }
            }
            Action::Resume(ticket) => {
                if !matches!(self.toolbar_back(), Some(Message::SavedFileComparison(Action::Resume(current))) if Arc::ptr_eq(&ticket, &current))
                {
                    return;
                }
                if let Some(id) = self.tabs.active_id()
                    && let Some(Page::OpenRouter(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    && let Some(analysis::Return::Comparison(panel)) = page.file_return.take()
                {
                    self.restore_comparison(*panel);
                }
            }
            Action::Refresh(ticket) => {
                let Some(panel) = self
                    .saved_file_comparison
                    .as_ref()
                    .filter(|p| Arc::ptr_eq(&p.ticket, &ticket) && !p.busy)
                else {
                    return;
                };
                type Reader = Box<dyn FnOnce() -> Result<Arc<Review>> + Send>;
                let read: Option<Reader> = match &panel.source {
                    SourceKind::Command => {
                        let Some(saved) = panel
                            .review
                            .as_ref()
                            .and_then(|r| r.as_ref().ok())
                            .and_then(|review| review.saved_run.as_ref())
                        else {
                            return;
                        };
                        let next = saved.other();
                        Some(Box::new(move || next.review()))
                    }
                    SourceKind::Pane(Some(target)) => target
                        .recapture(self)
                        .map(|read| Box::new(move || read().map(Review::new)) as Reader),
                    _ => return,
                };
                let panel = self.saved_file_comparison.as_mut().unwrap();
                let Some(read) = read else {
                    panel.refreshed(Err("A pane has changed sessions or is unavailable.".into()));
                    return;
                };
                panel.busy = true;
                panel.status = Some(
                    if matches!(panel.source, SourceKind::Command) {
                        "Comparing…"
                    } else {
                        "Refreshing…"
                    }
                    .into(),
                );
                let done = move |result| {
                    Message::SavedFileComparison(Action::Refreshed(ticket.clone(), result))
                };
                let rejected = done(Err("The comparison reader is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| done(read().map_err(|error| format!("{error:#}"))),
                    rejected,
                );
            }
            Action::Refreshed(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                    && panel.busy
                {
                    panel.refreshed(result);
                    self.keyboard.watch_search_field(panel.keyboard_field());
                }
            }
            Action::Pin(ticket, side) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                    && !panel.busy
                    && panel.pinned != Some(side)
                    && let Some(Ok(review)) = &panel.review
                {
                    let saved = matches!(panel.source, SourceKind::Archive(_));
                    panel.status = Some(
                        match self.pane_text.pin_snapshot(&review.archive, side, saved) {
                            Ok(message) => {
                                panel.pinned = Some(side);
                                self.export.status = Some(message.clone());
                                message
                            }
                            Err(reason) => reason.into(),
                        },
                    );
                }
            }
            Action::Export(ticket, format) => {
                let Some(panel) = self
                    .saved_file_comparison
                    .as_mut()
                    .filter(|panel| Arc::ptr_eq(&panel.ticket, &ticket) && !panel.busy)
                else {
                    return;
                };
                let Some(Ok(review)) = panel.review.clone() else {
                    return;
                };
                panel.reset_review_choice();
                panel.busy = true;
                let options = panel.state.options;
                panel.status = Some("Saving the comparison…".into());
                let owner = crate::input::window().map(|window| window.0 as usize);
                let ready = move |result| {
                    Message::SavedFileComparison(Action::Exported(ticket.clone(), result))
                };
                let rejected = ready(Err("The comparison writer is unavailable.".into()));
                context.spawn_background_with_rejection(
                    move |_| {
                        let result = owner
                            .context("The window is unavailable")
                            .and_then(|owner| {
                                comparison_export::save_review(
                                    owner,
                                    format,
                                    &review.archive,
                                    options,
                                )
                            });
                        ready(result.map_err(|error| format!("{error:#}")))
                    },
                    rejected,
                );
            }
            Action::Exported(ticket, result) => {
                if let Some(panel) = self.saved_file_comparison.as_mut()
                    && Arc::ptr_eq(&panel.ticket, &ticket)
                {
                    panel.busy = false;
                    panel.status = match result {
                        Ok(Some(path)) => Some(format!("Saved comparison to {}", path.display())),
                        Ok(None) => None,
                        Err(error) => Some(format!("Could not save the comparison. {error}")),
                    };
                }
            }
            Action::Close(ticket)
                if self
                    .saved_file_comparison
                    .as_ref()
                    .is_some_and(|panel| Arc::ptr_eq(&panel.ticket, &ticket)) =>
            {
                self.close_saved_file_comparison(context);
            }
            _ => {}
        }
    }

    fn restore_comparison(&mut self, panel: Panel) {
        self.keyboard.set_modal(true);
        self.keyboard.watch_search_field(panel.keyboard_field());
        self.saved_file_comparison = Some(panel);
    }

    fn release_comparison(&mut self, panel: &Panel) {
        self.diagnostic_control.cancel(&panel.ticket);
        self.keyboard.watch_search_field(None);
        self.keyboard.set_modal(false);
    }

    fn close_saved_file_comparison(&mut self, context: &ComponentContext<Self>) {
        let panel = self.saved_file_comparison.take();
        if let Some(panel) = &panel {
            self.release_comparison(panel);
        }
        if let Some(id) = self.tabs.active_id() {
            self.connection_ui(id);
            if let Some(SourceKind::Search(prior)) = panel.map(|p| p.source) {
                self.resume_text_picker(*prior, context);
            }
        } else if self.diagnostics_title().is_none() {
            self.close_empty_diagnostics_window(context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(after: &str) -> Arc<Review> {
        Review::new(
            ComparisonArchive::pane_text(
                ("Reference · Pane 2".into(), "first\r\nold".into()),
                ("Current · Pane 3".into(), after.into()),
            )
            .unwrap(),
        )
    }

    #[test]
    fn exit_only_comparison_uses_recorded_codes_without_command_labels() {
        let review = Review::new(
            serde_json::from_value(serde_json::json!({
                "format":"w11term-pane-comparison","version":1,
                "before":{"label":"private command 1","text":""},
                "after":{"label":"private command 2","text":""},
                "command_exit_codes":[null, 2]
            }))
            .unwrap(),
        );
        assert_eq!(
            review
                .analysis_text(&comparison_view::State::default())
                .as_deref(),
            Some("Command output comparison\nExit code changed from unknown to 2.")
        );
        assert!(
            capture("first\r\nold")
                .analysis_text(&comparison_view::State::default())
                .is_none()
        );
    }

    #[test]
    fn saved_comparison_requires_a_real_change_for_timing_only_analysis() {
        let state = comparison_view::State::default();
        let pair = |times: [Option<u64>; 2], codes: [i32; 2]| {
            Review::new(
                serde_json::from_value(serde_json::json!({
                    "format":"w11term-pane-comparison","version":1,
                    "before":{"label":"private --argument 12:56:30","text":"shared secret"},
                    "after":{"label":"user@private-host","text":"shared secret"},
                    "command_exit_codes":codes, "command_durations_ms":times
                }))
                .unwrap(),
            )
        };
        let review = pair([Some(1300), Some(0)], [0, 0]);
        assert!(review.can_analyze(&state));
        assert_eq!(
            review.analysis_text(&state).as_deref(),
            Some(concat!(
                "Command output comparison\nClient-observed shell time (reference → selected)\n",
                "Elapsed · 1.300 s → <1 ms · 1.300 s faster\nNo output changes."
            ))
        );
        for times in [
            [None, None],
            [None, Some(7)],
            [Some(0), None],
            [Some(15); 2],
        ] {
            let review = pair(times, [0, 0]);
            assert!(!review.can_analyze(&state));
            assert!(review.analysis_text(&state).is_none());
        }
        let review = pair([None, Some(17)], [0, 1]);
        assert!(review.can_analyze(&state));
        let text = review.analysis_text(&state).unwrap();
        assert!(text.contains("Exit code changed from 0 to 1."));
        assert!(text.contains("Elapsed · unavailable → 17 ms · Change unavailable"));
        assert_eq!(
            pair([None, None], [0, 1]).analysis_text(&state).as_deref(),
            Some("Command output comparison\nExit code changed from 0 to 1.")
        );
    }

    #[test]
    fn saved_comparison_keeps_timing_with_only_the_selected_output_rows() {
        let review = Review::new(
            serde_json::from_value(serde_json::json!({
                "format":"w11term-pane-comparison","version":1,
                "before":{"label":"private --arg","text":"old value\nshared"},
                "after":{"label":"private host","text":"new value\nshared"},
                "command_durations_ms":[0,25]
            }))
            .unwrap(),
        );
        let mut state = comparison_view::State::default();
        assert!(review.inspect(&mut state, comparison_view::Action::Filter("new".into())));
        assert!(review.can_analyze(&state));
        let text = review.analysis_text(&state).unwrap();
        assert!(text.contains("Command output comparison"));
        let (metadata, _) = text.split_once("new value").unwrap();
        assert!(metadata.contains("Elapsed · <1 ms → 25 ms · 25 ms slower"));
        for hidden in ["private", "--arg", "old value", "shared"] {
            assert!(!text.contains(hidden));
        }
        assert!(review.inspect(&mut state, comparison_view::Action::Filter("absent".into())));
        assert!(!review.can_analyze(&state));
        assert!(review.analysis_text(&state).is_none());
    }

    #[test]
    fn saved_comparison_evidence_requires_a_current_selection_and_omits_labels() {
        let mut panel = Panel {
            source: SourceKind::Archive(None),
            ticket: Arc::new(()),
            revision: Arc::new(()),
            question: None,
            review: Some(Ok(capture("first\r\nnew"))),
            state: comparison_view::State::default(),
            pinned: None,
            busy: true,
            status: None,
        };
        let old = panel.revision.clone();
        assert!(
            panel
                .choose_analysis(&old, ReviewChoice::Ask, true, None)
                .is_none()
        );
        let next = capture("first\r\nchanged");
        panel.refreshed(Ok(next.clone()));
        assert!(
            panel
                .choose_analysis(&old, ReviewChoice::Ask, true, None)
                .is_none()
        );
        assert!(next.inspect(
            &mut panel.state,
            comparison_view::Action::Filter("CHANGED".into())
        ));
        let current = panel.revision.clone();
        let (target, text) = panel
            .choose_analysis(&current, ReviewChoice::Ask, true, None)
            .unwrap();
        assert!(target.is_none());
        assert!(text.starts_with("Pane text comparison"));
        assert!(text.contains("Added line 2") && text.contains("changed"));
        let ticket = panel.ticket();
        let field = panel.keyboard_field().unwrap();
        panel.prepare_return();
        assert!(!Arc::ptr_eq(&ticket, &panel.ticket()));
        assert_ne!(panel.keyboard_field().unwrap(), field);
        assert!(
            panel
                .choose_analysis(&current, ReviewChoice::Ask, true, None)
                .is_none()
        );
        let restored = panel.revision.clone();
        assert_eq!(
            panel
                .choose_analysis(&restored, ReviewChoice::Ask, true, None)
                .unwrap()
                .1,
            text
        );
        for omitted in [
            "CHANGED",
            "old",
            "first",
            "Reference",
            "Pane 2",
            "Pane 3",
            "Current",
        ] {
            assert!(!text.contains(omitted));
        }
        assert!(next.inspect(
            &mut panel.state,
            comparison_view::Action::Filter("absent".into())
        ));
        assert!(next.analysis_text(&panel.state).is_none());
    }

    #[test]
    fn failed_refresh_keeps_the_last_review_and_retry_reindexes_the_filter() {
        let prior = capture("first\nsecond");
        let mut panel = Panel {
            source: SourceKind::Pane(None),
            ticket: Arc::new(()),
            revision: Arc::new(()),
            question: None,
            review: Some(Ok(prior.clone())),
            state: comparison_view::State::default(),
            pinned: Some(Side::Before),
            busy: true,
            status: None,
        };
        let filter = comparison_view::Action::Filter("second".into());
        panel.state.options.ignore_line_endings = true;
        prior.inspect(&mut panel.state, filter.clone());
        let field = panel.keyboard_field().unwrap();
        panel.refreshed(Err("No visible text.".into()));
        assert!(!panel.busy && panel.pinned == Some(Side::Before));
        assert!(panel.state.options.ignore_line_endings);
        assert_eq!(panel.keyboard_field(), Some(field));
        assert!(Arc::ptr_eq(
            panel.review.as_ref().unwrap().as_ref().unwrap(),
            &prior
        ));
        assert!(
            panel
                .status
                .as_deref()
                .unwrap()
                .contains("No visible text.")
        );

        let next = capture("first\r\nsecond version");
        panel.busy = true;
        panel.refreshed(Ok(next.clone()));
        assert!(!panel.busy && panel.pinned.is_none());
        assert!(!panel.state.options.ignore_line_endings);
        assert_ne!(panel.keyboard_field().unwrap(), field);
        assert!(Arc::ptr_eq(
            panel.review.as_ref().unwrap().as_ref().unwrap(),
            &next
        ));
        // Reapplying the same filter is a no-op only if it survived the refresh.
        assert!(!panel.state.update(
            filter,
            &next.difference,
            next.archive.before().1,
            next.archive.after().1,
        ));
    }
}
