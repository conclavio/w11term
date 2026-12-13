use super::*;
use std::{
    fmt::Write as _,
    sync::atomic::{AtomicBool, Ordering},
};
use w11term::{
    diagnostic_text::approval_text_preview,
    openrouter::{self, Model, ModelCatalog, Preferences, Reply, Review, Task},
    search::query::Query,
    ssh::TriageReport,
    terminal::{Snapshot, export_viewport},
};
use zeroize::Zeroizing;

mod redaction;

pub(super) const LABEL: &str = "OpenRouter assistance";
pub(super) const EXPLAIN: &str = "Explain selected text with OpenRouter";
pub(super) const EXPLAIN_VIEWPORT: &str = "Explain visible pane with OpenRouter";
pub(super) const DRAFT: &str = "Draft a Bash command with OpenRouter";

pub enum Action {
    Show(Task),
    ExplainViewport(clipboard_paste::Origin),
    Key(TabId, String),
    SaveKey(TabId),
    RemoveKey(TabId),
    Model(TabId, String),
    FilterModels(TabId, String),
    PickModel(TabId, Arc<[String]>, usize),
    Zdr(TabId, bool),
    SaveSettings(TabId),
    Catalog(TabId),
    Edit(TabId, String),
    Redact(TabId, redaction::Edit),
    Review(TabId),
    Send(TabId),
    Cancel(TabId),
    Copy(TabId),
    BackToSource(TabId),
    Ready(TabId, Arc<()>, Result<Outcome, String>),
}

pub enum Outcome {
    Prepared {
        preferences: Option<Result<Preferences, String>>,
        saved_key: Option<Result<bool, String>>,
        evidence: Result<String, &'static str>,
    },
    Key(bool),
    SettingsSaved,
    Models(ModelCatalog),
    Reply(Reply),
}

struct Pending {
    ticket: Arc<()>,
    cancel: Option<Arc<AtomicBool>>,
}

struct ModelPicker {
    catalog: Vec<Model>,
    filter: String,
    control: ComboBox,
    ids: Arc<[String]>,
}

impl ModelPicker {
    fn new(mut catalog: Vec<Model>) -> Self {
        for model in &mut catalog {
            model.name = approval_text_preview(&model.name, 120);
        }
        let mut picker = Self {
            catalog,
            filter: String::new(),
            control: ComboBox::new(),
            ids: Arc::default(),
        };
        picker.filter(String::new());
        picker
    }

    fn filter(&mut self, filter: String) {
        let query = Query::names_and_details(&filter);
        let mut results: Vec<_> = self
            .catalog
            .iter()
            .filter_map(|model| {
                let fields = [(model.name.as_str(), true), (model.id.as_str(), true)];
                let rank = query.rank_text_fields(fields.into_iter())?;
                Some((rank, model))
            })
            .collect();
        // Catalog order breaks ties, including when the filter is empty.
        results.sort_by_key(|(rank, _)| *rank);
        let mut labels = Vec::with_capacity(results.len());
        let mut ids = Vec::with_capacity(results.len());
        for (_, Model { id, name }) in results {
            labels.push(if name.is_empty() {
                id.clone()
            } else {
                format!("{name} · {id}")
            });
            ids.push(id.clone());
        }
        self.control = ComboBox::new()
            .automation_name("OpenRouter model catalog")
            .items_source(labels);
        // Each filtered list gets a new identity so callbacks from a previous
        // list can never select the new model at that position.
        self.ids = ids.into();
        self.filter = filter;
    }

    fn index_of(&self, model: &str) -> Option<usize> {
        self.ids.iter().position(|id| id == model)
    }

    fn choice(&self, ids: &Arc<[String]>, index: usize) -> Option<String> {
        if Arc::ptr_eq(&self.ids, ids) {
            self.ids.get(index).cloned()
        } else {
            None
        }
    }
}

enum Evidence {
    Text(String),
    FromTab { source: TabId, text: String },
    MissingSelection,
    Selection(tokio::sync::oneshot::Receiver<Result<String, &'static str>>),
    Viewport(Arc<Snapshot>),
}

impl Evidence {
    fn read(self) -> Result<String, &'static str> {
        match self {
            Self::Text(text) | Self::FromTab { text, .. } => Ok(text),
            Self::MissingSelection => {
                Err("Select terminal text or paste an excerpt into the preview.")
            }
            Self::Selection(reply) => reply
                .blocking_recv()
                .map_err(|_| "The pane closed before reading the selection.")?,
            Self::Viewport(frame) => {
                let text = export_viewport(&frame)
                    .map_err(|_| "The visible pane exceeds the text capture limit. Select an excerpt to explain.")?;
                if text.is_empty() {
                    return Err("The visible pane contains no text.");
                }
                Ok(text)
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PageState {
    loaded: bool,
    task: Option<Task>,
    source_tab: Option<TabId>,
    prefs: Preferences,
    model_picker: Option<ModelPicker>,
    key: Zeroizing<String>,
    saved_key: bool,
    evidence: String,
    redaction: Option<redaction::Editor>,
    review: Option<Review>,
    reply: Option<Reply>,
    pending: Option<Pending>,
    status: Option<String>,
}

impl Drop for PageState {
    fn drop(&mut self) {
        if let Some(cancel) = self
            .pending
            .as_ref()
            .and_then(|pending| pending.cancel.as_ref())
        {
            cancel.store(true, Ordering::Release);
        }
    }
}

fn message(action: Action) -> Message {
    Message::OpenRouter(action)
}

impl TerminalApp {
    pub(super) fn review_triage_with_openrouter(
        &mut self,
        report: &TriageReport,
        preview_sample: Option<usize>,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::Triage,
            Evidence::Text(triage_preview(report, preview_sample)),
            ctx,
        );
    }

    pub(super) fn review_triage_comparison_with_openrouter(
        &mut self,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::TriageComparison, Evidence::Text(evidence), ctx);
    }

    pub(super) fn review_command_output(
        &mut self,
        source: TabId,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::CommandOutput, Evidence::FromTab { source, text }, ctx);
    }

    pub(super) fn review_command_comparison(
        &mut self,
        source: TabId,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::CommandComparison,
            Evidence::FromTab { source, text },
            ctx,
        );
    }

    pub(super) fn review_syscall_comparison_with_openrouter(
        &mut self,
        source: TabId,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::SyscallComparison,
            Evidence::FromTab { source, text },
            ctx,
        );
    }

    pub(super) fn review_cpu_comparison_with_openrouter(
        &mut self,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::CpuComparison, Evidence::Text(evidence), ctx);
    }

    pub(super) fn review_packet_comparison_with_openrouter(
        &mut self,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::PacketComparison, Evidence::Text(evidence), ctx);
    }

    pub(super) fn review_log_comparison_with_openrouter(
        &mut self,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::LogComparison, Evidence::Text(evidence), ctx);
    }

    pub(super) fn review_watch_comparison_with_openrouter(
        &mut self,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::WatchComparison, Evidence::Text(evidence), ctx);
    }

    fn show_openrouter(&mut self, task: Task, evidence: Evidence, ctx: &ComponentContext<Self>) {
        self.set_diagnostics_drawer(match task {
            Task::Triage | Task::TriageComparison => Some(diagnostics::Drawer::Triage),
            Task::CpuComparison => Some(diagnostics::Drawer::FlameGraph),
            Task::PacketComparison => Some(diagnostics::Drawer::PacketCapture),
            _ => None,
        });
        self.command_reference.close();
        let current = self
            .tabs
            .entries()
            .iter()
            .find(|tab| matches!(tab.value.page, Page::OpenRouter(_)))
            .map(|tab| tab.id);
        let id = if let Some(id) = current {
            self.tabs.select(id);
            id
        } else {
            self.tabs.insert(AppTab {
                label: LABEL.into(),
                page: Page::OpenRouter(Box::default()),
            })
        };
        self.sync_selection(ctx);
        self.activate(ctx);
        let Some(page) = self
            .openrouter_page(id)
            .filter(|page| page.pending.is_none())
        else {
            return;
        };
        page.review = None;
        page.reply = None;
        page.task = Some(task);
        page.source_tab = match &evidence {
            Evidence::FromTab { source, .. } => Some(*source),
            _ => None,
        };
        page.evidence.clear();
        page.redaction = None;
        let capture = matches!(evidence, Evidence::Viewport(_) | Evidence::Selection(_));
        let load_settings = !page.loaded;
        if !capture && !load_settings {
            page.set_evidence(evidence.read());
            return;
        }
        let status = if capture {
            "Preparing visible terminal text…"
        } else {
            "Loading local OpenRouter settings…"
        };
        let (ticket, _) = page.begin(status, false);
        run(ctx, id, ticket, move |_| {
            Ok(Outcome::Prepared {
                preferences: load_settings
                    .then(|| Preferences::load().map_err(|error| format!("{error:#}"))),
                saved_key: load_settings
                    .then(|| openrouter::has_key().map_err(|error| format!("{error:#}"))),
                evidence: evidence.read(),
            })
        });
    }

    fn openrouter_selection(&self, origin: clipboard_paste::Origin) -> Option<Evidence> {
        let tab = self.pane_paste_target(self.tabs.active_id()?, origin)?;
        let frame = tab.session.frames.load();
        // Use the visible-only export path, including its checks for changed history rows.
        let target = self
            .terminal_selection(tab, &frame)?
            .comparison_target(&frame, true)?
            .for_text_file();
        let (reply, result) = tokio::sync::oneshot::channel();
        tab.session
            .input
            .send(Command::CompareSelection(Box::new(target), reply))
            .ok()?;
        Some(Evidence::Selection(result))
    }

    pub(super) fn openrouter_viewport(&self) -> Option<(clipboard_paste::Origin, Arc<Snapshot>)> {
        let Page::Terminal(tab) = &self.tabs.active()?.page else {
            return None;
        };
        let frame = tab.session.frames.load();
        if tab.browsing_sessions() || tab.device_busy || frame.prompt.is_some() {
            return None;
        }
        let origin = clipboard_paste::Origin {
            pane: tab.session.pane_id,
            group: self.tabs.active_group_id()?,
            connection: frame.connection_generation,
        };
        Some((origin, frame))
    }

    fn openrouter_page(&mut self, id: TabId) -> Option<&mut PageState> {
        match &mut self.tabs.get_mut(id)?.page {
            Page::OpenRouter(page) => Some(page),
            _ => None,
        }
    }

    pub(super) fn openrouter_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let id = match &action {
            Action::Show(task) => {
                let evidence = if *task == Task::Explain {
                    self.paste_origin()
                        .and_then(|origin| self.openrouter_selection(origin))
                        .unwrap_or(Evidence::MissingSelection)
                } else {
                    Evidence::Text(String::new())
                };
                self.show_openrouter(*task, evidence, ctx);
                return;
            }
            Action::ExplainViewport(target) => {
                if let Some((_, frame)) = self
                    .openrouter_viewport()
                    .filter(|(origin, _)| origin == target)
                {
                    self.show_openrouter(Task::Explain, Evidence::Viewport(frame), ctx);
                } else {
                    self.window_error = Some("The focused pane changed. Choose the pane again to review its visible text.".into());
                }
                return;
            }
            Action::BackToSource(id) => {
                if self.tabs.active_id() == Some(*id)
                    && let Some(source) = self.openrouter_page(*id).and_then(|page| page.source_tab)
                {
                    if self.tabs.get(source).is_some() {
                        self.tabs.select(source);
                        self.sync_selection(ctx);
                        self.activate(ctx);
                    } else if let Some(page) = self.openrouter_page(*id) {
                        page.status = Some("The source tab is no longer open.".into());
                    }
                }
                return;
            }
            Action::Ready(id, ..)
            | Action::Key(id, _)
            | Action::SaveKey(id)
            | Action::RemoveKey(id)
            | Action::Model(id, _)
            | Action::FilterModels(id, _)
            | Action::PickModel(id, ..)
            | Action::Zdr(id, _)
            | Action::SaveSettings(id)
            | Action::Catalog(id)
            | Action::Edit(id, _)
            | Action::Redact(id, _)
            | Action::Review(id)
            | Action::Send(id)
            | Action::Cancel(id)
            | Action::Copy(id) => *id,
        };
        if matches!(action, Action::Send(_)) && self.tabs.active_id() != Some(id) {
            return;
        }
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        match action {
            Action::Ready(_, ticket, result) => page.finish(ticket, result),
            Action::Cancel(_) => {
                if let Some(cancel) = page
                    .pending
                    .as_ref()
                    .and_then(|pending| pending.cancel.as_ref())
                {
                    cancel.store(true, Ordering::Release);
                    page.pending = None;
                    page.status = Some("Stopped waiting for OpenRouter.".into());
                }
            }
            action if page.pending.is_none() => page.apply(id, action, ctx),
            _ => (),
        }
    }
}

impl PageState {
    fn set_evidence(&mut self, evidence: Result<String, &'static str>) {
        match evidence {
            Ok(text) => {
                // CRLF pairs can halve the byte count. Leave enough input to
                // fill the limit, including one UTF-8 character at the boundary.
                let prefix = clip(&text, 2 * openrouter::MAX_INPUT + 4);
                let clipped = prefix.len() < text.len();
                let text = display_safe(prefix)
                    .replace("\r\n", "\r")
                    .replace('\n', "\r");
                self.status = (clipped || text.len() > openrouter::MAX_INPUT).then(|| {
                    "The preview includes the first 16 KiB of the selected evidence.".into()
                });
                self.evidence = clip(&text, openrouter::MAX_INPUT).to_owned();
            }
            Err(error) => self.status = Some(error.into()),
        }
    }

    fn begin(&mut self, status: &str, cancellable: bool) -> (Arc<()>, Option<Arc<AtomicBool>>) {
        let ticket = Arc::new(());
        let cancel = cancellable.then(|| Arc::new(AtomicBool::new(false)));
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
        });
        self.status = Some(status.into());
        (ticket, cancel)
    }

    fn finish(&mut self, ticket: Arc<()>, result: Result<Outcome, String>) {
        if self
            .pending
            .take_if(|pending| Arc::ptr_eq(&ticket, &pending.ticket))
            .is_none()
        {
            return;
        }
        self.status = None;
        match result {
            Ok(Outcome::Prepared {
                preferences,
                saved_key,
                evidence,
            }) => {
                self.loaded = true;
                self.set_evidence(evidence);
                if let Some(preferences) = preferences {
                    match preferences {
                        Ok(prefs) => self.prefs = prefs,
                        Err(error) => self.status = Some(error),
                    }
                }
                if let Some(saved_key) = saved_key {
                    match saved_key {
                        Ok(saved) => self.saved_key = saved,
                        Err(error) => self.status = Some(error),
                    }
                }
            }
            Ok(Outcome::Key(saved)) => {
                self.saved_key = saved;
                self.status = Some(
                    if saved {
                        "OpenRouter API key saved"
                    } else {
                        "Saved OpenRouter API key removed"
                    }
                    .into(),
                );
            }
            Ok(Outcome::SettingsSaved) => self.status = Some("OpenRouter settings saved".into()),
            Ok(Outcome::Models(catalog)) => {
                let count = catalog.models.len();
                self.status = Some(if catalog.shortened {
                    format!("Showing {count} OpenRouter models. Enter any other model ID manually.")
                } else {
                    format!("Loaded {count} OpenRouter models")
                });
                self.model_picker = Some(ModelPicker::new(catalog.models));
            }
            Ok(Outcome::Reply(reply)) => self.reply = Some(reply),
            Err(error) => self.status = Some(error),
        }
    }

    fn apply(&mut self, id: TabId, action: Action, ctx: &ComponentContext<TerminalApp>) {
        match action {
            Action::Key(_, value) => self.key = Zeroizing::new(value),
            Action::SaveKey(_) => {
                let key = std::mem::take(&mut self.key);
                self.review = None;
                let (ticket, _) = self.begin("Protecting the OpenRouter key with Windows…", false);
                run(ctx, id, ticket, move |_| {
                    openrouter::save_key(&key)?;
                    Ok(Outcome::Key(true))
                });
            }
            Action::RemoveKey(_) => {
                self.review = None;
                let (ticket, _) = self.begin("Removing the saved OpenRouter key…", false);
                run(ctx, id, ticket, |_| {
                    openrouter::remove_key()?;
                    Ok(Outcome::Key(false))
                });
            }
            Action::Model(_, model) => self.set_model(model),
            Action::FilterModels(_, filter) => {
                if let Some(picker) = self.model_picker.as_mut().filter(|p| p.filter != filter) {
                    picker.filter(filter);
                }
            }
            Action::PickModel(_, ids, index) => {
                if let Some(model) = self
                    .model_picker
                    .as_ref()
                    .and_then(|picker| picker.choice(&ids, index))
                {
                    self.set_model(model);
                }
            }
            Action::Zdr(_, require) if self.prefs.require_zdr != require => {
                self.review = None;
                self.prefs.require_zdr = require;
            }
            Action::SaveSettings(_) => {
                let prefs = self.prefs.clone();
                let (ticket, _) = self.begin("Saving OpenRouter settings…", false);
                run(ctx, id, ticket, move |_| {
                    prefs.save()?;
                    Ok(Outcome::SettingsSaved)
                });
            }
            Action::Catalog(_) => {
                let preferred = self.prefs.model.clone();
                let (ticket, cancel) = self.begin("Fetching the OpenRouter model catalog…", true);
                let cancel = cancel.unwrap();
                run(ctx, id, ticket, move |stopped| {
                    openrouter::models(&preferred, || stopped() || cancel.load(Ordering::Acquire))
                        .map(Outcome::Models)
                });
            }
            Action::Edit(_, evidence) if self.evidence != evidence => {
                self.review = None;
                if let Some(editor) = &mut self.redaction {
                    editor.clear_undo();
                }
                self.evidence = evidence;
            }
            Action::Redact(_, edit) => self.redact(edit),
            Action::Review(_) if !self.redaction_pending() => {
                self.redaction = None;
                self.status = None;
                self.review = None;
                let result = Review::prepare(
                    self.task.unwrap_or(Task::Draft),
                    self.prefs.clone(),
                    self.evidence.replace("\r\n", "\n").replace('\r', "\n"),
                );
                match result {
                    Ok(review) => self.review = Some(review),
                    Err(error) => self.status = Some(format!("{error:#}")),
                }
            }
            Action::Send(_) if self.saved_key => {
                let Some(review) = self.review.take() else {
                    return;
                };
                self.reply = None;
                let (ticket, cancel) = self.begin("Waiting for OpenRouter…", true);
                let cancel = cancel.unwrap();
                run(ctx, id, ticket, move |stopped| {
                    review
                        .submit(|| stopped() || cancel.load(Ordering::Acquire))
                        .map(Outcome::Reply)
                });
            }
            Action::Copy(_) => {
                if let Some(reply) = &self.reply {
                    self.status = Some(
                        match w11term::clipboard::write(&display_safe(&reply.text)) {
                            Ok(()) => "Copied the response".into(),
                            Err(error) => format!("{error:#}"),
                        },
                    );
                }
            }
            _ => (),
        }
    }

    fn set_model(&mut self, model: String) {
        if self.prefs.model != model {
            self.review = None;
            self.prefs.model = model;
        }
    }

    pub(super) fn view(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> View {
        let idle = self.pending.is_none() && self.loaded;
        let button = |label: &str, enabled, action: fn(TabId) -> Action| {
            Button::new()
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| message(action(id))))
                .content(label)
        };
        let mut fields = vec![
            KeyedView::new("heading", TextBlock::new().text(LABEL).font_size(22.0)),
            line(
                "key-state",
                if self.saved_key {
                    "OpenRouter API key is stored with Windows protection"
                } else {
                    "Save an OpenRouter API key to send a request"
                },
            ),
            KeyedView::new(
                "key",
                PasswordBox::new()
                    .automation_name("OpenRouter API key")
                    .password(self.key.as_str())
                    .is_enabled(idle)
                    .password_reveal_mode(PasswordRevealMode::Hidden)
                    .on_password_changed(
                        ctx.callback(move |value| message(Action::Key(id, value))),
                    ),
            ),
            KeyedView::new(
                "key-controls",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button(
                            "Save OpenRouter key",
                            idle && !self.key.is_empty(),
                            Action::SaveKey,
                        ),
                        button(
                            "Remove OpenRouter key",
                            idle && self.saved_key,
                            Action::RemoveKey,
                        ),
                    )),
            ),
            line("model-label", "Model ID"),
            KeyedView::new(
                "model",
                TextBox::new()
                    .automation_name("OpenRouter model ID")
                    .text(&self.prefs.model)
                    .placeholder_text("provider/model")
                    .is_enabled(idle)
                    .on_text_changed(ctx.callback(move |value| message(Action::Model(id, value)))),
            ),
            KeyedView::new(
                "catalog",
                button("Refresh model catalog", idle, Action::Catalog),
            ),
        ];
        if let Some(picker) = &self.model_picker {
            fields.push(KeyedView::new(
                "model-search",
                Grid::new()
                    .column_spacing(8.0)
                    .columns([GridLength::STAR, GridLength::Auto])
                    .children((
                        TextBox::new()
                            .automation_name("Filter OpenRouter models")
                            .placeholder_text("Filter models by name or ID")
                            .text(&picker.filter)
                            .is_enabled(idle)
                            .on_text_changed(
                                ctx.callback(move |query| message(Action::FilterModels(id, query))),
                            ),
                        TextBlock::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(format!(
                                "{} of {} models",
                                picker.ids.len(),
                                picker.catalog.len()
                            )),
                    )),
            ));
            let ids = picker.ids.clone();
            fields.push(KeyedView::new(
                "model-catalog",
                // Cloning the configured control shares the reactor's source strings.
                picker
                    .control
                    .clone()
                    .selected_index(picker.index_of(&self.prefs.model))
                    .is_enabled(idle && !picker.ids.is_empty())
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::PickModel(id, ids.clone(), index))
                        })
                    })),
            ));
        }
        fields.extend([
            KeyedView::new(
                "zdr",
                CheckBox::new()
                    .is_checked(self.prefs.require_zdr)
                    .is_enabled(idle)
                    .on_is_checked_changed(
                        ctx.callback(move |checked| message(Action::Zdr(id, checked))),
                    )
                    .content("Require Zero Data Retention routing"),
            ),
            KeyedView::new(
                "save-settings",
                button(
                    "Save OpenRouter settings",
                    idle && !self.prefs.model.is_empty(),
                    Action::SaveSettings,
                ),
            ),
            line(
                "task",
                match self.task.unwrap_or(Task::Draft) {
                    Task::Explain => "Explain terminal output",
                    Task::CommandOutput => "Explain completed command output",
                    Task::CommandComparison => "Review command output differences",
                    Task::Draft => "Describe the Bash task",
                    Task::Triage => "Review Linux performance evidence",
                    Task::TriageComparison => "Review Linux performance changes",
                    Task::SyscallComparison => "Review syscall comparison evidence",
                    Task::CpuComparison => "Review CPU profile changes",
                    Task::PacketComparison => "Review packet capture changes",
                    Task::LogComparison => "Review SSH log changes",
                    Task::WatchComparison => "Review SSH Health watch changes",
                },
            ),
            KeyedView::new(
                "evidence",
                TextBox::new()
                    .automation_name("OpenRouter request preview")
                    .height(170.0)
                    .accepts_return(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .is_enabled(idle)
                    .text(&self.evidence)
                    .on_text_changed(ctx.callback(move |text| message(Action::Edit(id, text)))),
            ),
        ]);
        if let Some(editor) = &self.redaction {
            fields.push(editor.view(id, ctx, &self.evidence, idle));
        }
        let pending = self.redaction_pending();
        let redact = if pending {
            "Cancel redaction"
        } else if self.redaction.is_some() {
            "Done redacting"
        } else {
            "Redact text…"
        };
        fields.push(KeyedView::new(
            "review",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    button(
                        "Review OpenRouter request",
                        idle && !pending && !self.evidence.trim().is_empty(),
                        Action::Review,
                    ),
                    button(redact, idle, |id| {
                        Action::Redact(id, redaction::Edit::Toggle)
                    }),
                )),
        ));
        if self.source_tab.is_some() {
            let label = match self.task {
                Some(Task::SyscallComparison) => "Back to syscall viewer",
                Some(Task::CommandComparison) => "Back to command differences",
                _ => "Back to command history",
            };
            fields.insert(
                1,
                KeyedView::new(
                    "return-to-source",
                    button(label, true, Action::BackToSource),
                ),
            );
        }
        if let Some(review) = &self.review {
            fields.extend([
                line(
                    "destination",
                    format!("Destination {}", Review::destination()),
                ),
                line("review-model", format!("Model {}", review.model())),
                line(
                    "review-privacy",
                    if review.require_zdr() {
                        "Zero Data Retention required · Provider data collection denied"
                    } else {
                        "Provider data collection denied"
                    },
                ),
                line(
                    "review-bytes",
                    format!("{} bytes of reviewed input", review.bytes()),
                ),
                line("reviewed-input-heading", "Reviewed input"),
                KeyedView::new(
                    "reviewed-input",
                    ScrollViewer::new().max_height(170.0).content(
                        TextBlock::new()
                            .automation_id("openrouter-reviewed-input")
                            .text(review.preview())
                            .text_wrapping(TextWrapping::Wrap)
                            .is_text_selection_enabled(true),
                    ),
                ),
                KeyedView::new(
                    "send",
                    button(
                        "Send reviewed request",
                        idle && self.saved_key,
                        Action::Send,
                    ),
                ),
            ]);
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.cancel.is_some())
        {
            fields.push(KeyedView::new(
                "cancel",
                button("Stop waiting", true, Action::Cancel),
            ));
        }
        if let Some(status) = &self.status {
            fields.push(line("status", status));
        }
        if let Some(reply) = &self.reply {
            fields.push(line(
                "reply-model",
                reply.model.as_deref().map_or_else(
                    || "OpenRouter response".into(),
                    |model| format!("Response from {}", display_safe(model)),
                ),
            ));
            let reply_text = display_safe(&reply.text);
            fields.push(KeyedView::new(
                "reply",
                TextBlock::new()
                    .automation_id("openrouter-response")
                    .text(reply_text)
                    .is_text_selection_enabled(true)
                    .text_wrapping(TextWrapping::Wrap),
            ));
            if let Some(usage) = &reply.usage {
                let mut pieces = Vec::new();
                for (value, label) in [
                    (usage.prompt_tokens, "input"),
                    (usage.completion_tokens, "output"),
                    (usage.total_tokens, "total"),
                ] {
                    if let Some(tokens) = value {
                        pieces.push(format!("{tokens} {label}"));
                    }
                }
                if !pieces.is_empty() {
                    fields.push(line("usage", format!("Tokens {}", pieces.join(" · "))));
                }
            }
            fields.push(KeyedView::new(
                "copy",
                button("Copy response", idle, Action::Copy),
            ));
        }
        ScrollViewer::new().content(
            StackPanel::new()
                .spacing(8.0)
                .margin(12.0)
                .max_width(760.0)
                .keyed_children(fields),
        )
    }
}

fn run(
    ctx: &ComponentContext<TerminalApp>,
    id: TabId,
    ticket: Arc<()>,
    job: impl FnOnce(&dyn Fn() -> bool) -> anyhow::Result<Outcome> + Send + 'static,
) {
    let rejected = message(Action::Ready(
        id,
        ticket.clone(),
        Err("OpenRouter worker unavailable".into()),
    ));
    ctx.spawn_background_with_rejection(
        move |scope| {
            let result = job(&|| scope.is_cancelled()).map_err(|error| format!("{error:#}"));
            message(Action::Ready(id, ticket, result))
        },
        rejected,
    );
}

fn line(key: &str, text: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(text.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

pub(super) fn clip(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes.min(text.len()))]
}

pub(super) fn display_safe(text: &str) -> String {
    text.chars().fold(String::new(), |mut buffer, c| {
        if (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        {
            buffer.extend(c.escape_default());
        } else {
            buffer.push(c);
        }
        buffer
    })
}

fn triage_preview(report: &TriageReport, selected: Option<usize>) -> String {
    let mut text = String::from("Linux performance report\n\nChecks and their outcomes\n");
    for (probe, sample) in report.target.probes.iter().zip(&report.collection.samples) {
        let status = serde_json::to_string(&sample.status).unwrap_or_default();
        let exit = sample
            .exit_status
            .map_or_else(|| "unavailable".into(), |code| code.to_string());
        let _ = writeln!(
            text,
            "{}: {} · {} · Exit {exit}",
            clip(&sample.id, 48),
            clip(&probe.command, 180),
            status.trim_matches('"')
        );
    }
    text.push_str("\nLocally observed findings\n");
    for finding in report.findings.iter().take(40) {
        let reference = finding
            .stdout_line
            .map_or_else(String::new, |line| format!(" line {line}"));
        let _ = writeln!(
            text,
            "{}{reference}: {} · {}",
            clip(&finding.sample_id, 48),
            clip(&finding.label, 100),
            clip(&finding.value, 180)
        );
    }
    if let Some(sample) = selected.and_then(|index| report.collection.samples.get(index)) {
        for (stream, output) in [("stdout", &sample.stdout), ("stderr", &sample.stderr)] {
            if output.text.is_empty() {
                continue;
            }
            let _ = writeln!(text, "\n{} {stream} excerpt", clip(&sample.id, 48));
            for (line, row) in clip(&output.text, 1500).lines().take(20).enumerate() {
                let _ = writeln!(text, "{}: {}", line + 1, clip(row, 200));
            }
        }
    }
    text
}

#[cfg(test)]
mod model_picker_tests {
    use super::*;

    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            name: "Fixture".into(),
        }
    }

    #[test]
    fn model_search_matches_abbreviated_names_and_ids_and_ignores_stale_positions() {
        let mut picker = ModelPicker::new(vec![
            model("alpha/base"),
            Model {
                id: "beta/large".into(),
                name: "Nightly Build".into(),
            },
            Model {
                id: "beta/small".into(),
                name: "Nightly Build".into(),
            },
        ]);
        let unfiltered = picker.ids.clone();
        picker.filter("nght ^BETA !small".into());
        assert_eq!(picker.index_of("beta/large"), Some(0));
        assert_eq!(picker.index_of("alpha/base"), None);
        assert_eq!(picker.choice(&unfiltered, 0), None);
        let filtered = picker.ids.clone();
        picker.filter("missing-model".into());
        assert!(picker.ids.is_empty());
        picker.filter(String::new());
        assert_eq!(picker.ids, unfiltered);
        assert_eq!(picker.choice(&filtered, 0), None);
    }

    #[test]
    fn model_picker_preserves_manual_ids_and_ignores_choices_from_an_old_catalog() {
        let picker = ModelPicker::new(vec![model("alpha/first"), model("beta/second")]);
        let previous = ModelPicker::new(vec![model("older/removed")]);

        assert_eq!(picker.index_of("beta/second"), Some(1));
        assert_eq!(picker.index_of("manual/model"), None);
        assert_eq!(
            picker.choice(&picker.ids, 0).as_deref(),
            Some("alpha/first")
        );
        assert_eq!(picker.choice(&picker.ids, 2), None);
        assert_eq!(picker.choice(&previous.ids, 0), None);
    }
}
