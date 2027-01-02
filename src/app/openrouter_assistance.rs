use super::*;
use file_drawer::markdown::{selectable_heading as question_text, selectable_text};
use std::{
    fmt::Write as _,
    sync::atomic::{AtomicBool, Ordering},
};
use w11term::{
    diagnostic_text::approval_text_preview,
    openrouter::{
        self, Attachment, Model, ModelCatalog, Preferences, Reply, Review, SavedPart, Task,
    },
    search::query::Query,
    ssh::TriageReport,
    terminal::{Snapshot, export_viewport},
};
use zeroize::Zeroizing;

mod billing;
mod citations;
mod command;
mod context;
mod cpu;
pub(super) mod cpu_comparison;
mod difference;
mod direct;
mod find;
mod health_interval;
mod library;
mod line_search;
mod link;
pub(super) mod log_comparison;
mod log_timeline;
mod logs;
mod matches;
mod memory;
mod models;
mod opinion;
mod outline;
mod output;
pub(super) mod packets;
mod passage;
mod performance;
mod processes;
mod provider;
pub(super) mod reader;
mod recent;
mod redaction;
mod reply_export;
mod scratchpad;
mod source;
mod startup;
mod storage;
mod streaming;
mod suggestion;
mod terminal_output;
mod tracked;
pub(crate) use suggestion::ExampleReview;
pub(super) mod syscalls;
mod timings;
pub(super) mod triage_changes;
pub(super) mod watch;
mod webui;

pub(super) const LABEL: &str = "OpenRouter assistance";
pub(super) const SAVED: &str = "Saved OpenRouter analyses";
pub(super) const EXPLAIN: &str = "Explain selected text with OpenRouter";
pub(super) const EXPLAIN_VIEWPORT: &str = "Explain visible pane with OpenRouter";
pub(super) const EXPLAIN_LAST: &str = "Explain last command output with OpenRouter";
pub(super) const ATTACH_LAST: &str = "Attach last command output to OpenRouter follow-up";
pub(super) const ATTACH_REVIEWED: &str = "Attach reviewed command result to OpenRouter follow-up";
pub(super) const ATTACH_SELECTED: &str = "Attach selected text to OpenRouter follow-up";
pub type CommandTarget = (clipboard_paste::Origin, u64);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FollowUpTarget {
    conversation: ConversationTarget,
    command: u64,
}

impl FollowUpTarget {
    pub(super) fn limit(&self) -> usize {
        self.conversation.limit.bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationTarget {
    origin: clipboard_paste::Origin,
    analysis: TabId,
    sequence: u64,
    turns: usize,
    limit: openrouter::InputLimit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuoteTarget {
    id: TabId,
    sequence: u64,
    turns: usize,
}

impl QuoteTarget {
    pub(super) fn file_action(self) -> &'static str {
        if self.turns == 0 {
            "Add to first question…"
        } else {
            "Add to follow-up…"
        }
    }
}

pub(super) const DRAFT: &str = "Draft a Bash command with OpenRouter";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Citations,
    ProcessKey,
    SyscallAliases,
    Input,
    Earlier,
    Attachment(usize),
    Instructions,
}

pub enum Action {
    ReaderEntry(reader::Request),
    ReturnReader(TabId, u64, u64),
    Jump(TabId, Arc<()>, String),
    RevealEarlier(TabId, Arc<()>, Arc<()>),
    ShowReport(TabId, u64, usize),
    ShowTriageTable(TabId, u64, usize),
    InspectCitation(citations::Target),
    ReviewTriageLines(triage::VisibleLines),
    AttachSample(performance::SampleTarget, Option<triage::VisibleLines>),
    TriageMatch(performance::MatchTarget),
    AttachInterval(health_interval::Target),
    RestoreInterval(health_interval::Target),
    InspectInterval(health_interval::Citation),
    InspectMemory(memory::Citation),
    InspectStorage(storage::Citation),
    AttachMemory(memory::Citation),
    InspectProcess(health_interval::ProcessCitation),
    AttachLog(logs::Target),
    AttachFromHealthLog(logs::Target),
    RelativeLogTime(logs::RelativeTime),
    TrimLog(TabId, logs::Trim),
    InspectLog(logs::Citation),
    InspectCpu(cpu::Citation),
    AttachCpu(cpu::Target),
    InspectOutput(output::Target),
    InspectCpuChange(cpu_comparison::Citation),
    InspectTriageChange(triage_changes::Citation),
    InspectWatch(watch::Citation),
    InspectPacket(packets::Citation),
    InspectComparedLog(log_comparison::Citation),
    InspectTimelineEvent(log_timeline::Citation),
    AttachLogChange(log_comparison::Target),
    AttachTimelineEvent(log_timeline::Target),
    AttachCpuChange(cpu_comparison::Target),
    AttachTriageChange(triage_changes::Target),
    AttachPacketRange(packets::Citation),
    AttachWatchPoint(watch::Target),
    InspectSyscall(syscalls::Citation),
    InspectTiming(timings::Citation),
    AttachSyscall(syscalls::Target),
    AttachSlowCalls(timings::Target),
    Opinion(TabId, opinion::Action),
    Context(TabId, context::Action),
    Find(TabId, find::Action),
    Suggestion(TabId, suggestion::Action),
    OpenSaved,
    Library(TabId, library::Action),
    Link(TabId, link::Action),
    WebUi(TabId, webui::Action),
    Show(Task),
    ExplainViewport(clipboard_paste::Origin),
    ExplainLast(CommandTarget),
    Source(TabId, u64, source::Request),
    AttachLast(FollowUpTarget),
    AttachInView(FollowUpTarget),
    AttachReviewed(FollowUpTarget),
    AttachReviewedHere(FollowUpTarget),
    Tracking(TabId, tracked::Action),
    DismissReviewed(TabId, u64, w11term::events::PromptToken),
    AttachSelected(ConversationTarget),
    GoToPane(ConversationTarget),
    SetupHistory(ConversationTarget),
    ChooseOutput(TabId, u64, u64),
    CommandLine(TabId, u64, bool),
    Attach(TabId, u64, u64),
    AttachViewport(TabId, u64, u64, u64, usize),
    Detach(TabId, u64),
    SwitchExcerpt(TabId, u64),
    Question(TabId, u64, String),
    Restart(TabId),
    History(TabId),
    Recent(TabId, Arc<()>, recent::Change),
    Branch(TabId, u64, usize),
    Expand(TabId, u64, Section, bool),
    Settings(TabId),
    Key(TabId, Zeroizing<String>),
    SaveKey(TabId),
    RemoveKey(TabId),
    Model(TabId, String),
    WebModel(TabId, openrouter::webui::Server, String),
    Direct(TabId, direct::Action),
    Startup(TabId, startup::Edit),
    Scratchpad(TabId, scratchpad::Edit),
    Billing(TabId, billing::Action),
    Budget(TabId, billing::Notice),
    InputLimit(TabId, u64, Option<usize>),
    FitInput(TabId, u64, openrouter::InputLimit),
    ReplyLimit(TabId, u64, bool, Option<usize>),
    IdleTimeout(TabId, Arc<()>, Option<usize>),
    ShowTerminalOutput(TabId, u64),
    OpenDiagnosticText(TabId, terminal_output::Pick),
    TerminalOutput(TabId, Arc<()>, terminal_output::Edit),
    UseRouter(TabId),
    Zdr(TabId, bool),
    SaveSettings(TabId),
    Catalog(
        TabId,
        Option<Arc<()>>,
        Option<openrouter::webui::Server>,
        models::Change,
    ),
    Edit(TabId, u64, String),
    Redact(TabId, u64, redaction::Edit),
    Review(TabId),
    ReviewSuggested(TabId, u64, usize, context::SuggestedQuestion),
    MaskDraft(TabId, Arc<()>),
    MaskConversation(TabId, Arc<()>),
    Send(TabId, Arc<()>),
    Cancel(TabId),
    Copy(TabId),
    CopyCode(TabId, Arc<str>),
    BackToSource(TabId),
    ShowProcesses(TabId, u64, Option<usize>),
    Preview(TabId, Arc<()>),
    ScrollPreview(TabId, Arc<()>, bool),
    ReadPreview(TabId, Arc<()>, streaming::Read),
    StopReply(TabId, Arc<()>, streaming::Stop),
    PartialReply(TabId, Arc<()>, streaming::PartialAction),
    SaveReply(TabId, reply_export::Target),
    RecoverReply(TabId, Arc<()>, streaming::Recovery),
    Ready(TabId, Arc<()>, Result<Outcome, String>),
}

pub enum Outcome {
    Usage(
        openrouter::ledger::Ledger,
        Option<openrouter::ledger::budget::Setting>,
    ),
    Unrecorded(Reply),
    Check(scratchpad::Completed),
    Group(Vec<Result<scratchpad::Completed, String>>),
    Startup(startup::Saved),
    Direct(direct::Outcome),
    TerminalOutput(terminal_output::Change),
    DiagnosticText(terminal_output::Pick, Option<String>),
    Inserted(suggestion::Target, bool),
    WebUi(webui::Change),
    Library(library::Change),
    Prepared {
        startup: Option<Box<startup::Loaded>>,
        preferences: Option<Result<Preferences, String>>,
        saved_key: Option<Result<bool, String>>,
        evidence: Result<(String, Option<usize>), &'static str>,
    },
    Key(bool),
    SettingsSaved,
    Models(ModelCatalog),
    Reply(Reply),
    Captured(Result<Attachment, &'static str>),
    SourceViewport(Result<String, &'static str>),
}

struct Pending {
    ticket: Arc<()>,
    cancel: Option<Arc<AtomicBool>>,
    preview: Option<streaming::Preview>,
    preview_timer: Option<crate::ui_timer::RetryTimer>,
}

struct ModelPicker {
    catalog: Arc<[Model]>,
    order: models::Order,
    minimum_context: u64,
    filter: String,
    control: ComboBox,
    ids: Arc<[String]>,
}

impl ModelPicker {
    fn from_catalog(catalog: impl Into<Arc<[Model]>>) -> Self {
        let mut picker = Self {
            catalog: catalog.into(),
            order: models::Order::Best,
            minimum_context: 0,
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
                if model.facts.context_tokens.unwrap_or(0) < self.minimum_context {
                    return None;
                }
                let fields = [(model.name.as_str(), true), (model.id.as_str(), true)];
                let rank = query.rank_text_fields(fields.into_iter())?;
                Some((rank, model))
            })
            .collect();
        // Preserve fuzzy ranking and then catalog order within each value.
        results.sort_by_key(|(rank, model)| (self.order.key(model), *rank));
        let mut labels = Vec::with_capacity(results.len());
        let mut ids = Vec::with_capacity(results.len());
        for (_, model) in results {
            labels.push(self.order.row(model));
            ids.push(model.id.clone());
        }
        self.control = ComboBox::new().items_source(labels);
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

pub(super) enum CommandStart<'a> {
    History(TabId),
    Terminal(&'a Snapshot),
}

enum Evidence {
    Saved,
    Scratchpad((u64, u64)),
    Report {
        report: Arc<TriageReport>,
        origin: Option<(u64, u64)>,
        selected: Option<usize>,
        lines: Option<triage::Excerpt>,
    },
    Interval(std::sync::Weak<()>, health::IntervalReview, String),
    HealthSection(std::sync::Weak<()>, String),
    Memory(std::sync::Weak<()>, usize, String),
    Storage(std::sync::Weak<()>, String),
    CpuProfile(Arc<w11term::cpu_profile::Profile>, usize),
    LogEntry {
        view: u64,
        pane: Option<(u64, u64)>,
        text: String,
    },
    CpuComparison(cpu_comparison::Source, String),
    TriageComparison(triage_changes::Source, String),
    Watch(watch::Source, String),
    GroupDifference(TabId, host_groups::GroupDifference, String),
    Packets(packets::Source, String),
    LogComparison(log_comparison::Source, String),
    LogTimeline(log_timeline::Source, String),
    ProcessPage {
        text: String,
        local_key: Option<Arc<health::ReviewedProcesses>>,
    },
    Text(String),
    Command {
        pane: (u64, u64),
        source: Option<TabId>,
        scrollback: Option<source::Scrollback>,
        capture: output::Source,
        text: String,
        command: Option<command::Line>,
    },
    Comparison {
        source: TabId,
        capture: Arc<output::Comparison>,
        text: String,
    },
    Syscalls {
        source: TabId,
        capture: syscalls::Source,
        text: String,
    },
    SyscallSummary {
        source: TabId,
        capture: timings::Source,
        text: String,
    },
    MissingSelection,
    Scrollback {
        pane: (u64, u64),
        text: String,
    },
    Selection(tokio::sync::oneshot::Receiver<Result<String, &'static str>>),
    Viewport(Arc<Snapshot>),
}

impl Evidence {
    fn read(self) -> Result<String, &'static str> {
        self.prepare().map(|(text, _)| text)
    }

    // Save the full formatted size while building the draft. Never infer
    // omissions by looking for marker strings in untrusted command output.
    fn prepare(self) -> Result<(String, Option<usize>), &'static str> {
        let text = match self {
            Self::Saved => Ok(String::new()),
            Self::Scratchpad(_) => Ok("SSH scratchpad".into()),
            Self::Report {
                lines: Some(excerpt),
                ..
            } => Ok(excerpt.text),
            Self::Report {
                report, selected, ..
            } => {
                let (text, bytes) = performance::report::build(
                    &report,
                    selected,
                    openrouter::InputLimit::default(),
                );
                return Ok((text, Some(bytes)));
            }
            Self::CpuProfile(profile, zoom) => profile
                .review_excerpt(zoom)
                .ok_or("That CPU profile frame is unavailable."),
            Self::Text(text)
            | Self::Scrollback { text, .. }
            | Self::ProcessPage { text, .. }
            | Self::LogEntry { text, .. }
            | Self::CpuComparison(_, text)
            | Self::TriageComparison(_, text)
            | Self::Watch(_, text)
            | Self::GroupDifference(_, _, text)
            | Self::Packets(_, text)
            | Self::LogComparison(_, text)
            | Self::LogTimeline(_, text)
            | Self::Interval(_, _, text)
            | Self::HealthSection(_, text)
            | Self::Memory(_, _, text)
            | Self::Storage(_, text)
            | Self::Command { text, .. }
            | Self::Comparison { text, .. }
            | Self::SyscallSummary { text, .. }
            | Self::Syscalls { text, .. } => Ok(text),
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
        }?;
        Ok((text, None))
    }
}

// Local navigation for a reviewed attachment follows the turn when branching
// or resuming. This metadata stays out of the serialized transcript.
#[derive(Clone)]
enum CapturedOutput {
    Command(output::Source),
    Interval(health_interval::Source),
    MemorySample(usize),
    HealthLog(logs::HealthLog),
    ReaderLine(Arc<reader::Line>),
    Cpu(cpu::Rows),
    Syscall(syscalls::Source),
    LogChange(log_comparison::Source),
    TimelineEvent(log_timeline::Source),
    CpuChange(cpu_comparison::Extra),
    TriageChange(triage_changes::Extra),
    TriageTable(citations::ReviewedTable),
    PacketRange(packets::Reading),
    WatchPoint(watch::Extra),
}

struct Turn {
    output: Option<CapturedOutput>,
    attachment: Option<Attachment>,
    question: String,
    reply: Reply,
    formatted: std::cell::OnceCell<Formatted>,
}

struct Formatted {
    view: View,
    outline: outline::Outline,
    snippets: Vec<Arc<str>>,
    checks: Vec<Arc<str>>,
    commands: Vec<Arc<str>>,
}

fn history_heading(reply: &Reply, number: usize) -> View {
    StackPanel::new().spacing(4.0).children((
        TextBlock::new()
            .text(format!(
                "Reply {number} · {}",
                opinion::response_label(reply)
            ))
            .font_weight(FontWeight::SEMI_BOLD)
            .text_wrapping(TextWrapping::Wrap),
        if reply.truncated {
            TextBlock::new()
                .text("Reply limit reached. Commands in this answer may be incomplete.")
                .text_wrapping(TextWrapping::Wrap)
                .foreground(Color::rgb(245, 196, 115))
                .into()
        } else {
            View::empty()
        },
    ))
}

impl Turn {
    fn parts(&self) -> (&str, Option<&Attachment>, &str) {
        (&self.question, self.attachment.as_ref(), &self.reply.text)
    }

    fn attachment_view(&self, expander: Expander) -> View {
        let Some(output) = &self.attachment else {
            return View::empty();
        };
        expander
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .slots([
                SlotView::new(ExpanderSlot::Header, TextBlock::new().text(output.label())),
                SlotView::new(
                    ExpanderSlot::Content,
                    ScrollViewer::new()
                        .max_height(200.0)
                        .content(selectable_text(
                            &w11term::diagnostic_text::approval_multiline_text(output),
                            "",
                        )),
                ),
            ])
    }

    fn answer(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        ssh: bool,
        checks_enabled: bool,
        jump: Option<&find::ReplyJump>,
    ) -> &Formatted {
        self.formatted.get_or_init(|| {
            let mut checks = Vec::new();
            let mut snippets = Vec::new();
            let mut commands = Vec::new();
            let mut outline = outline::Outline::default();
            let view = file_drawer::markdown::Document::response_at(
                &self.reply.text,
                &mut |code, lang| {
                    let snippet = Arc::<str>::from(code);
                    snippets.push(snippet.clone());
                    let label = format!("Copy code block {}", snippets.len());
                    // A Markdown parser can close an unfinished fence at EOF.
                    // Never offer a potentially partial line for insertion.
                    let review = if ssh && !self.reply.truncated && suggestion::eligible(lang, code)
                    {
                        commands.push(snippet.clone());
                        suggestion::button(id, ctx, snippet.clone())
                    } else {
                        View::empty()
                    };
                    Some(
                        StackPanel::new()
                            .orientation(Orientation::Horizontal)
                            .spacing(4.0)
                            .children((
                                review,
                                if checks_enabled
                                    && !self.reply.truncated
                                    && scratchpad::eligible(lang, code)
                                {
                                    checks.push(snippet.clone());
                                    scratchpad::run_button(id, ctx, snippet.clone())
                                } else {
                                    View::empty()
                                },
                                if !self.reply.truncated {
                                    suggestion::manual_button(id, ctx, lang, snippet.clone(), None)
                                } else {
                                    View::empty()
                                },
                                title_tools::button(&label)
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::CopyCode(id, snippet.clone()))
                                    }))
                                    .content(
                                        FontIcon::new()
                                            .glyph("\u{e8c8}")
                                            .tooltip_with(title_tools::below("Copy code")),
                                    ),
                            )),
                    )
                },
                &mut |text, block| outline.mark(text, block),
                jump.map(|target| target.position()),
            )
            .unwrap_or_else(|| match jump {
                Some(target) => target.plain(&self.reply.text),
                None => selectable_text(&self.reply.text, ""),
            });
            Formatted {
                view,
                outline,
                snippets,
                checks,
                commands,
            }
        })
    }
}

#[derive(Default)]
pub(super) struct PageState {
    // Window-local navigation only. Never serialize the source or copy it into Recent.
    pub(super) file_return: Option<file_drawer::analysis::Return>,
    billing: billing::Panel,
    reminder: Option<billing::Notice>,
    input_limit: openrouter::InputLimit,
    reply_limit: openrouter::ReplyLimit,
    scratchpad: scratchpad::State,
    find: Option<Box<find::Panel>>,
    opinion: Option<Box<opinion::Panel>>,
    picker: Option<context::Picker>,
    suggestion: Option<suggestion::Draft>,
    web: Option<Box<webui::Panel>>,
    expanded: std::collections::BTreeSet<Section>,
    library: library::Panel,
    created_chat: Option<webui::Snapshot>,
    saved_origin: Option<openrouter::saved::Origin>,
    report: std::sync::Weak<TriageReport>,
    report_selection: Option<usize>,
    report_table: Option<citations::ReviewedTable>,
    // Only a draft built from the whole report can be regenerated when
    // the input budget changes. A quote always keeps its original scope.
    report_bytes: Option<usize>,
    // The open Health history or snapshot owns this visit. Only in-memory
    // conversations can use it, and only for their original task.
    health_history: std::sync::Weak<()>,
    interval_source: Option<health_interval::Source>,
    memory_source: Option<memory::Source>,
    storage_source: Option<storage::Source>,
    storage_focus: Option<storage::Citation>,
    process_key: Option<Arc<health::ReviewedProcesses>>,
    syscall_source: Option<syscalls::Source>,
    timing_source: Option<timings::Source>,
    compared_logs: Option<log_comparison::Source>,
    log_timeline: Option<log_timeline::Source>,
    cpu_comparison: Option<cpu_comparison::Source>,
    triage_changes: Option<triage_changes::Source>,
    watch_source: Option<watch::Source>,
    packet_source: Option<packets::Source>,
    cpu_source: Option<cpu::Source>,
    log_source: Option<u64>,
    reader_slot: reader::Slot,
    output_source: Option<output::Source>,
    alternates: Vec<source::Draft>,
    scrollback: Option<source::Scrollback>,
    comparison: Option<Arc<output::Comparison>>,
    group_difference: Option<host_groups::GroupDifference>,
    last_result: u32,
    staged_output: Option<CapturedOutput>,
    output_focus: Option<output::Target>,
    process_focus: Option<health_interval::ProcessCitation>,
    log_trim_menu: RefCell<Option<logs::TrimMenu>>,
    refresh_menu: RefCell<Option<(TabId, u64, Menu)>>,
    pane: Option<(u64, u64)>,
    reviewed_prompt: Option<w11term::events::PromptToken>,
    tracked: Option<tracked::State>,
    // A chosen follow-up pane is never the source of historical evidence.
    linked: Option<link::Destination>,
    // Only the current conversation may offer insertion on a manual link.
    link_commands: bool,
    link_picker: Option<link::Picker>,
    // One insertion only. Never archived in Recent or reused after a new review.
    prepare_result: bool,
    staged_review: bool,
    attachment: Option<Attachment>,
    // A first question can have two separately editable sources.
    edit_primary: bool,
    loaded: bool,
    task: Option<Task>,
    source_tab: Option<TabId>,
    inspection_review: Option<health::snapshot::Source>,
    // The locally displayed pair can be newer than the one the provider
    // actually answered. Staging, cancelling or removing a draft cannot
    // authorize a log attachment to an earlier comparison.
    reviewed_comparison: Option<health::snapshot::Source>,
    prefs: Preferences,
    web_model: Option<Box<provider::WebModel>>,
    default_provider: Arc<Option<openrouter::webui::Startup>>,
    needs_provider: bool,
    direct: direct::State,
    terminal_output: Option<Box<terminal_output::Panel>>,
    model_picker: Option<ModelPicker>,
    key: Zeroizing<String>,
    saved_key: bool,
    evidence: String,
    redaction: Option<redaction::Editor>,
    review: Option<Review>,
    addresses: redaction::Notice,
    command: Option<command::Line>,
    question: String,
    turns: Vec<Turn>,
    input_edited: bool,
    recent: Vec<recent::Analysis>,
    sequence: u64,
    recent_panel: Option<Box<recent::Panel>>,
    show_settings: bool,
    pending: Option<Pending>,
    paused_reply: Option<(Arc<()>, streaming::Preview)>,
    interrupted_reply: Option<streaming::InterruptedReply>,
    reply_notice: Option<streaming::ReplyNotice>,
    anchors: outline::Anchors,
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
        report: &Arc<TriageReport>,
        preview_sample: Option<usize>,
        lines: Option<triage::Excerpt>,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::Triage,
            Evidence::Report {
                report: report.clone(),
                origin: self.triage.scratchpad_source(report),
                selected: preview_sample,
                lines,
            },
            ctx,
        );
    }

    pub(super) fn review_triage_comparison_with_openrouter(
        &mut self,
        evidence: String,
        source: triage_changes::Source,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::TriageComparison,
            Evidence::TriageComparison(source, evidence),
            ctx,
        );
    }

    pub(super) fn last_command_target(&self) -> Option<CommandTarget> {
        let (origin, frame) = self.openrouter_viewport()?;
        let last = frame.command_history.back()?;
        command_history::can_analyze(last).then_some((origin, last.id))
    }

    pub(super) fn follow_up_target(
        &self,
        command: Option<CommandTarget>,
    ) -> Option<FollowUpTarget> {
        let command = command?;
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            page.follow_up_target(tab.id, command)
        })
    }

    pub(super) fn scrollback_follow_up(&self) -> Option<FollowUpTarget> {
        let (origin, frame) = self.openrouter_viewport()?;
        let link = source::Scrollback::older(&frame, None)?.link;
        self.follow_up_target(Some((origin, link.id)))
    }

    pub(super) fn reviewed_follow_up(&self) -> Option<FollowUpTarget> {
        self.reviewed_capture().map(|(target, _)| target)
    }

    fn reviewed_capture(&self) -> Option<(FollowUpTarget, Arc<wezterm_term::CompletedCommand>)> {
        let pane = self.tabs.active()?.pane_id()?;
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            page.terminal().filter(|(source, _)| *source == pane)?;
            self.reviewed_for_analysis(tab.id, page).ok()
        })
    }

    fn reviewed_for_analysis(
        &self,
        id: TabId,
        page: &PageState,
    ) -> Result<(FollowUpTarget, Arc<wezterm_term::CompletedCommand>), &'static str> {
        use w11term::events::ReviewedCommand;
        let unavailable = "Original SSH connection unavailable";
        let prompt = page.reviewed_prompt.ok_or(unavailable)?;
        let (pane, generation) = page.terminal().ok_or(unavailable)?;
        let (_, live) = self
            .suggestion_source(Some((pane, generation)))
            .ok_or(unavailable)?;
        let (origin, frame) = self
            .analysis_source(pane, generation)
            .ok_or("Original SSH pane busy")?;
        let conversation = page
            .conversation_target(id, origin)
            .ok_or("Finish the current draft first")?;
        let link = match live.session.events.reviewed_command(prompt) {
            ReviewedCommand::AwaitingStart => {
                return Err("Inserted without Enter · Waiting for the shell to start a command");
            }
            ReviewedCommand::AwaitingCompletion => {
                return Err("Waiting for the shell to report completion");
            }
            ReviewedCommand::Unmatched => {
                return Err("No exact result for the reviewed line · Check command history");
            }
            ReviewedCommand::Completed(link) => link,
        };
        let entry = frame
            .command_for_link(link)
            .ok_or("Reviewed result unavailable · Check command history")?;
        if !command_history::can_analyze(entry) {
            return Err("Reviewed command has no usable capture");
        }
        Ok((
            FollowUpTarget {
                conversation,
                command: link.id,
            },
            entry.clone(),
        ))
    }

    pub(super) fn selection_follow_up(&self) -> Option<ConversationTarget> {
        if !self.active_selection() {
            return None;
        }
        self.terminal_text_follow_up()
    }

    pub(super) fn terminal_text_follow_up(&self) -> Option<ConversationTarget> {
        let (origin, _) = self.openrouter_viewport()?;
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            page.conversation_target(tab.id, origin)
        })
    }

    fn attach_selected(&mut self, target: ConversationTarget, ctx: &ComponentContext<Self>) {
        // Read the selection while its original terminal is still focused.
        // CompareSelection checks committed rows again on the terminal worker.
        if self.selection_follow_up() != Some(target) {
            self.window_error =
                Some("The selection, pane or conversation changed. Select the text again.".into());
            return;
        }
        let Some(selection) = self.openrouter_selection(target.origin) else {
            self.window_error =
                Some("The selection is no longer available. Select the text again.".into());
            return;
        };
        let Some(page) = self.openrouter_page(target.analysis) else {
            return;
        };
        page.review = None;
        let (ticket, _) = page.begin("Preparing selected terminal text…", false);
        run(ctx, target.analysis, ticket, move |_| {
            Ok(Outcome::Captured(
                selection
                    .read()
                    .map(|selection| Attachment::Selection { selection }),
            ))
        });
        self.show_follow_up(target.analysis, ctx);
    }

    fn go_to_analysis_pane(&mut self, target: ConversationTarget, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(target.analysis)
            || !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
        {
            return;
        }
        let origin = target.origin;
        let source = self
            .analysis_source(origin.pane, origin.connection)
            .filter(|(current, _)| *current == origin)
            .and_then(|_| self.tab_for_pane(origin.pane));
        let Some(page) = self
            .openrouter_page(target.analysis)
            .filter(|p| p.source_target(target.analysis, origin) == Some(target))
        else {
            return;
        };
        let Some(tab) = source else {
            page.status = Some(
                "The original terminal changed or is unavailable. Your draft is unchanged.".into(),
            );
            return;
        };
        self.tabs.select(tab);
        self.sync_selection(ctx);
        self.activate(ctx);
    }

    fn attach_from_terminal(
        &mut self,
        target: FollowUpTarget,
        in_view: bool,
        ctx: &ComponentContext<Self>,
    ) {
        // Recheck both ends against the menu invocation. Never substitute a
        // newer command or replace a draft in another conversation.
        let staged = self
            .openrouter_viewport()
            .filter(|(origin, _)| *origin == target.conversation.origin)
            .is_some_and(|(_, frame)| {
                let entry = if in_view {
                    frame
                        .command_in_view()
                        .and_then(|link| frame.command_for_link(link))
                } else {
                    frame.command_history.back()
                };
                entry
                    .filter(|e| e.id == target.command)
                    .is_some_and(|entry| {
                        self.attach_to_follow_up(
                            target,
                            entry,
                            command_history::analysis_excerpt_with_budget(
                                entry,
                                None,
                                target.limit(),
                            ),
                            ctx,
                        )
                    })
            });
        if !staged {
            self.window_error = Some("The command or conversation changed. Check the output and choose the follow-up again.".into());
        }
    }

    pub(super) fn attach_to_follow_up(
        &mut self,
        target: FollowUpTarget,
        entry: &wezterm_term::CompletedCommand,
        text: Option<command_history::Excerpt>,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let conversation = target.conversation;
        if entry.id != target.command
            || !self
                .openrouter_page(conversation.analysis)
                .filter(|page| {
                    page.conversation_target(conversation.analysis, conversation.origin)
                        == Some(conversation)
                })
                .is_some_and(|page| page.attach_output(entry, text))
        {
            return false;
        }
        self.show_follow_up(conversation.analysis, ctx);
        true
    }

    fn show_follow_up(&mut self, analysis: TabId, ctx: &ComponentContext<Self>) {
        self.set_diagnostics_drawer(None);
        self.command_reference.close();
        self.tabs.select(analysis);
        self.sync_selection(ctx);
        self.activate(ctx);
    }

    pub(super) fn review_command_output(
        &mut self,
        start: CommandStart<'_>,
        pane: (u64, u64),
        excerpt: command_history::Excerpt,
        entry: &wezterm_term::CompletedCommand,
        ctx: &ComponentContext<Self>,
    ) {
        // The command and its alternate preview must come from the same frame.
        let (source, scrollback) = match start {
            CommandStart::History(tab) => (Some(tab), None),
            CommandStart::Terminal(frame) => {
                (None, source::Scrollback::older(frame, Some(entry.id)))
            }
        };
        let command = command::Line::from_capture(entry);
        self.show_openrouter(
            Task::CommandOutput,
            Evidence::Command {
                pane,
                source,
                scrollback,
                capture: output::Source::new(entry.id, excerpt.offsets, excerpt.focus),
                text: excerpt.text,
                command,
            },
            ctx,
        );
    }

    pub(super) fn review_group_difference(
        &mut self,
        source: TabId,
        pair: host_groups::GroupDifference,
        ctx: &ComponentContext<Self>,
    ) {
        if self.tabs.active_id() != Some(source) || !self.can_start_analysis() {
            return;
        }
        let Some(text) = pair.excerpt(self, source, openrouter::InputLimit::default()) else {
            return;
        };
        self.show_openrouter(
            match pair.scope {
                host_groups::DifferenceScope::Hosts => Task::SshGroupComparison,
                host_groups::DifferenceScope::Runs => Task::SshRunComparison,
            },
            Evidence::GroupDifference(source, pair, text),
            ctx,
        );
    }

    pub(super) fn review_command_comparison(
        &mut self,
        source: TabId,
        request: Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some((text, capture)) =
            self.comparison_preview(source, request, openrouter::InputLimit::default())
        else {
            return;
        };
        self.show_openrouter(
            Task::CommandComparison,
            Evidence::Comparison {
                source,
                capture,
                text,
            },
            ctx,
        );
    }

    pub(super) fn review_syscall_summary(
        &mut self,
        source: TabId,
        text: String,
        summary: std::sync::Weak<w11term::syscall_trace::Summary>,
        sort: w11term::syscall_trace::SummarySort,
        ctx: &ComponentContext<Self>,
    ) {
        let capture = timings::Source::new(summary, sort, &text);
        self.show_openrouter(
            Task::SyscallSummary,
            Evidence::SyscallSummary {
                source,
                capture,
                text,
            },
            ctx,
        );
    }

    pub(super) fn review_syscall_comparison_with_openrouter(
        &mut self,
        source: TabId,
        text: String,
        capture: syscalls::Source,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::SyscallComparison,
            Evidence::Syscalls {
                source,
                text,
                capture,
            },
            ctx,
        );
    }

    pub(super) fn review_cpu_comparison_with_openrouter(
        &mut self,
        evidence: String,
        source: cpu_comparison::Source,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::CpuComparison,
            Evidence::CpuComparison(source, evidence),
            ctx,
        );
    }

    pub(super) fn review_packets_with_openrouter(
        &mut self,
        (source, evidence): (packets::Source, String),
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(source.task(), Evidence::Packets(source, evidence), ctx);
    }

    pub(super) fn review_cpu_profile_with_openrouter(
        &mut self,
        profile: Arc<w11term::cpu_profile::Profile>,
        zoom: usize,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(Task::CpuProfile, Evidence::CpuProfile(profile, zoom), ctx);
    }

    pub(super) fn openrouter_busy(&self) -> bool {
        self.tabs
            .entries()
            .iter()
            .any(|tab| matches!(&tab.value.page, Page::OpenRouter(page) if page.pending.is_some()))
    }

    pub(super) fn manual_example_target(&self) -> Option<QuoteTarget> {
        let id = self.tabs.active_id()?;
        let Page::OpenRouter(page) = &self.tabs.get(id)?.page else {
            return None;
        };
        page.quote_id(id)
    }

    pub(super) fn file_question(&self, origin: Option<(u64, u64)>) -> Option<QuoteTarget> {
        self.tabs.entries().iter().find_map(|tab| {
            let Page::OpenRouter(page) = &tab.value.page else {
                return None;
            };
            page.file_question(tab.id, origin)
        })
    }

    pub(super) fn review_file_text(
        &mut self,
        origin: Option<(u64, u64)>,
        target: Option<QuoteTarget>,
        text: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let Some(target) = target else {
            return self.review_detached_text(Task::LocalText, text, ctx);
        };
        if self.can_start_analysis()
            && self.file_question(origin) == Some(target)
            && let Some(page) = self.openrouter_page(target.id)
        {
            let text = page.prepare_text(&text);
            page.preview_diagnostic_text(text);
            self.show_follow_up(target.id, ctx);
            return true;
        }
        false
    }

    pub(super) fn attach_manual_example(&mut self, target: QuoteTarget, text: String) {
        if self.manual_example_target() != Some(target)
            || !self.can_open_window_dialog()
            || self.picker.is_some()
            || self.switcher.is_some()
        {
            return;
        }
        if let Some(page) = self.openrouter_page(target.id) {
            page.stage_excerpt(Attachment::ManualExample {
                manual_example: text,
            });
            self.command_reference.close();
        }
    }

    pub(super) fn snapshot_route(
        &self,
        source: &health::snapshot::Source,
    ) -> health::snapshot::Route {
        self.tabs
            .entries()
            .iter()
            .find_map(|tab| {
                let Page::OpenRouter(page) = &tab.value.page else {
                    return None;
                };
                page.snapshot_route(tab.id, source)
            })
            .unwrap_or(health::snapshot::Route::New)
    }

    pub(super) fn review_health_snapshot(
        &mut self,
        source: &health::snapshot::Source,
        route: health::snapshot::Route,
        text: &str,
        ctx: &ComponentContext<Self>,
    ) {
        use health::snapshot::Route;
        let id = match route {
            Route::New => {
                if !self.review_detached_text(source.task(), text.to_owned(), ctx) {
                    return;
                }
                let Some(id) = self.tabs.active_id() else {
                    return;
                };
                id
            }
            Route::Resume(id, _) => {
                self.show_follow_up(id, ctx);
                id
            }
            Route::FollowUp(id, ..) => {
                let Some(page) = self.openrouter_page(id) else {
                    return;
                };
                page.stage_excerpt(match source.task() {
                    Task::ServiceComparison | Task::ContainerComparison => {
                        Attachment::InspectionComparison {
                            inspection_comparison: text.to_owned(),
                        }
                    }
                    _ => Attachment::Inspection {
                        inspection: text.to_owned(),
                    },
                });
                self.show_follow_up(id, ctx);
                id
            }
        };
        if let Some(page) = self.openrouter_page(id) {
            // Only the local Back path sees the target. No shell is attached.
            page.inspection_review = Some(source.clone());
            self.preserve_health_for_capture(health::Capture::Inspection(id));
        }
    }

    pub(super) fn live_inspection_return(&self, id: TabId, pane: u64, generation: u64) -> bool {
        matches!(self.tabs.get(id).map(|t| &t.page),
            Some(Page::OpenRouter(page)) if page.inspection_review.as_ref().is_some_and(|s|
                s.live(pane, generation)))
            && self.history_log_session(pane, generation).is_some()
    }

    pub(super) fn review_detached_text(
        &mut self,
        task: Task,
        text: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if !self.can_start_analysis() {
            return false;
        }
        // No inherited terminal capture, SSH connection or command approval.
        self.show_openrouter(task, Evidence::Text(text), ctx);
        true
    }

    pub(super) fn can_start_analysis(&self) -> bool {
        self.picker.is_none() && self.can_prepare_analysis()
    }

    // Palette offers are computed with the picker still open. Activation
    // checks can_start_analysis again after the picker closes.
    pub(super) fn can_prepare_analysis(&self) -> bool {
        self.can_open_window_dialog() && self.switcher.is_none() && self.analysis_available()
    }

    // Files must check this while its own preview dialog is still open.
    pub(super) fn analysis_available(&self) -> bool {
        !self.tabs.entries().iter().any(|tab| {
                matches!(&tab.value.page, Page::OpenRouter(page)
                    if !page.conversation_visible() || page.redaction_pending() || page.prepare_result)
            })
    }

    pub(super) fn review_manual_example(
        &mut self,
        example: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.review_detached_text(Task::ManualExample, example, ctx)
    }

    pub(super) fn review_bookmarks(&mut self, text: String, ctx: &ComponentContext<Self>) -> bool {
        self.review_bookmark_text(Task::ScrollbackBookmarks, text, ctx)
    }

    pub(super) fn review_bookmark_range(
        &mut self,
        text: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.review_bookmark_text(Task::BookmarkRange, text, ctx)
    }

    fn review_bookmark_text(
        &mut self,
        task: Task,
        text: String,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        // The picker is still open until show_openrouter activates the new page.
        // Even one pane's retained text can span multiple commands or sessions.
        if !self.can_prepare_analysis() {
            return false;
        }
        self.show_openrouter(task, Evidence::Text(text), ctx);
        true
    }

    pub(super) fn attach_scrollback(
        &mut self,
        target: ConversationTarget,
        text: String,
        with_context: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(page) = self.openrouter_page(target.analysis).filter(|page| {
            page.conversation_target(target.analysis, target.origin) == Some(target)
        }) else {
            return;
        };
        page.stage_excerpt(if with_context {
            Attachment::ScrollbackContext {
                scrollback_context: text,
            }
        } else {
            Attachment::Scrollback { scrollback: text }
        });
        self.show_follow_up(target.analysis, ctx);
    }

    pub(super) fn review_scrollback(
        &mut self,
        origin: clipboard_paste::Origin,
        text: String,
        with_context: bool,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            if with_context {
                Task::ScrollbackContext
            } else {
                Task::Scrollback
            },
            Evidence::Scrollback {
                pane: (origin.pane, origin.connection),
                text,
            },
            ctx,
        );
    }

    pub(super) fn review_log_entry_with_openrouter(
        &mut self,
        view: u64,
        pane: Option<(u64, u64)>,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        let pane = pane.filter(|source| self.suggestion_source(Some(*source)).is_some());
        self.show_openrouter(
            Task::LogEntry,
            Evidence::LogEntry {
                view,
                pane,
                text: evidence,
            },
            ctx,
        );
    }

    pub(super) fn review_log_comparison_with_openrouter(
        &mut self,
        model: &Arc<w11term::ssh::health::log_snapshot::comparison::Comparison>,
        sides: [usize; 2],
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        let source = log_comparison::Source::new(model, sides, &evidence);
        self.show_openrouter(
            Task::LogComparison,
            Evidence::LogComparison(source, evidence),
            ctx,
        );
    }

    pub(super) fn review_watch_comparison_with_openrouter(
        &mut self,
        comparison: &Arc<w11term::ssh::health::group::watch::evidence::comparison::Comparison>,
        review: w11term::ssh::health::group::watch::evidence::comparison::WatchReview,
        ctx: &ComponentContext<Self>,
    ) {
        let source = watch::Source::new(comparison, review.links, &review.text);
        self.show_openrouter(
            Task::WatchComparison,
            Evidence::Watch(source, review.text),
            ctx,
        );
    }

    pub(super) fn health_section_follow_up(&self, visit: &Arc<()>) -> Option<(QuoteTarget, bool)> {
        let Page::OpenRouter(page) = &self.tabs.active()?.page else {
            return None;
        };
        page.health_section_target(self.tabs.active_id()?, visit)
    }

    pub(super) fn stage_health_section(
        &mut self,
        visit: &Arc<()>,
        target: Option<QuoteTarget>,
        text: String,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.can_start_analysis() {
            return;
        }
        if let Some(target) = target {
            if self.health_section_follow_up(visit) == Some((target, true))
                && let Some(page) = self.openrouter_page(target.id)
            {
                page.stage_excerpt(Attachment::HealthSection {
                    health_section: text,
                });
            }
        } else {
            self.show_openrouter(
                Task::HealthSection,
                Evidence::HealthSection(Arc::downgrade(visit), text),
                ctx,
            );
        }
    }

    pub(super) fn review_health_interval_with_openrouter(
        &mut self,
        visit: &Arc<()>,
        selection: health::IntervalReview,
        evidence: String,
        ctx: &ComponentContext<Self>,
    ) {
        self.show_openrouter(
            Task::HealthInterval,
            Evidence::Interval(Arc::downgrade(visit), selection, evidence),
            ctx,
        );
    }

    fn show_openrouter(
        &mut self,
        task: Task,
        mut evidence: Evidence,
        ctx: &ComponentContext<Self>,
    ) {
        let scrollback = match &evidence {
            Evidence::Viewport(frame) => source::Scrollback::older(frame, None),
            Evidence::Command { scrollback, .. } => *scrollback,
            _ => None,
        };
        let pane = match &evidence {
            Evidence::LogEntry { pane, .. } => *pane,
            Evidence::Scrollback { pane, .. }
            | Evidence::Command { pane, .. }
            | Evidence::Scratchpad(pane) => Some(*pane),
            Evidence::Viewport(frame) => self
                .paste_origin()
                .map(|o| (o.pane, frame.connection_generation)),
            Evidence::Selection(_) => self.paste_origin().map(|o| (o.pane, o.connection)),
            _ => None,
        };
        self.set_diagnostics_drawer(match task {
            Task::Triage | Task::TriageComparison | Task::TriageHosts => {
                Some(diagnostics::Drawer::Triage)
            }
            Task::CpuProfile | Task::CpuComparison => Some(diagnostics::Drawer::FlameGraph),
            Task::PacketComparison | Task::PacketInterval => {
                Some(diagnostics::Drawer::PacketCapture)
            }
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
            // Opening a different analysis passes through activate() before
            // archiving the old page. Do not capture into the outgoing draft.
            if let Some(page) = self.openrouter_page(id) {
                page.prepare_result = false;
            }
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
        // A request from a diagnostic drawer may reuse an already open tab.
        // Retire its previous Find target until the new view is ready.
        self.keyboard.set_analysis_search(None);
        let Some(page) = self
            .openrouter_page(id)
            .filter(|page| page.pending.is_none())
        else {
            return;
        };
        page.dismiss_analysis_panels();
        if matches!(evidence, Evidence::Saved) {
            if page.loaded {
                page.open_library(id, ctx);
                return;
            }
            page.library = library::Panel::Opening;
        } else {
            page.library = library::Panel::Closed;
        }
        page.switch_away();
        page.pane = pane;
        page.scrollback = scrollback;
        page.command = None;
        page.question.clear();
        page.task = Some(task);
        // A local scratchpad can load preferences with setup hidden. Reusing
        // that tab for a model request skips the normal first-load setup.
        if page.loaded
            && task != Task::Scratchpad
            && (!page.can_submit() || page.selected_model().is_empty())
        {
            page.set_settings_visible(true);
        }
        page.source_tab = match &mut evidence {
            Evidence::ProcessPage { local_key, .. } => {
                // Keep identities on the local page, outside the draft and saved chat.
                page.process_key = local_key.take();
                None
            }
            Evidence::CpuProfile(profile, _) => {
                page.cpu_source = Some(cpu::Source::new(profile));
                None
            }
            Evidence::Packets(source, _) => {
                page.packet_source = Some(source.clone());
                None
            }
            Evidence::Watch(source, _) => {
                page.watch_source = Some(source.clone());
                None
            }
            Evidence::TriageComparison(source, _) => {
                page.triage_changes = Some(source.clone());
                None
            }
            Evidence::CpuComparison(source, _) => {
                page.cpu_comparison = Some(source.clone());
                None
            }
            Evidence::LogComparison(source, _) => {
                page.compared_logs = Some(source.clone());
                None
            }
            Evidence::LogTimeline(source, _) => {
                page.log_timeline = Some(source.clone());
                None
            }
            Evidence::LogEntry { view, .. } => {
                page.log_source = Some(*view);
                None
            }
            Evidence::Storage(visit, text) => {
                page.storage_source = Some(storage::Source::new(std::mem::take(visit), text));
                None
            }
            Evidence::Memory(visit, selected, text) => {
                page.memory_source =
                    Some(memory::Source::new(std::mem::take(visit), *selected, text));
                None
            }
            Evidence::HealthSection(visit, _) => {
                page.health_history = std::mem::take(visit);
                None
            }
            Evidence::Interval(visit, selection, text) => {
                page.health_history = std::mem::take(visit);
                page.interval_source = Some(health_interval::Source::new(*selection, text));
                None
            }
            Evidence::Report {
                report,
                origin,
                selected,
                lines,
            } => {
                page.scratchpad.triage = *origin;
                page.report = Arc::downgrade(report);
                page.report_selection = *selected;
                page.report_table = lines.as_ref().and_then(citations::ReviewedTable::new);
                None
            }
            Evidence::Command {
                source,
                command,
                capture,
                ..
            } => {
                page.command = command.take();
                page.output_source = Some(capture.clone());
                *source
            }
            Evidence::Comparison {
                source, capture, ..
            } => {
                page.comparison = Some(capture.clone());
                Some(*source)
            }
            Evidence::GroupDifference(source, pair, _) => {
                page.group_difference = Some(*pair);
                Some(*source)
            }
            Evidence::Syscalls {
                source, capture, ..
            } => {
                page.syscall_source = Some(capture.clone());
                Some(*source)
            }
            Evidence::SyscallSummary {
                source, capture, ..
            } => {
                page.timing_source = Some(capture.clone());
                Some(*source)
            }
            _ => None,
        };
        page.evidence.clear();
        page.redaction = None;
        let capture = matches!(
            evidence,
            Evidence::Viewport(_)
                | Evidence::Selection(_)
                | Evidence::CpuProfile(..)
                | Evidence::Report { .. }
        );
        let load_settings = !page.loaded;
        if !capture && !load_settings {
            page.set_evidence(evidence.read());
            page.preview_captured_text();
            return;
        }
        let status = if task == Task::Triage {
            "Preparing Linux performance readings…"
        } else if task == Task::CpuProfile {
            "Preparing the selected CPU call path…"
        } else if capture {
            "Preparing visible terminal text…"
        } else {
            "Loading analysis settings…"
        };
        let (ticket, _) = page.begin(status, false);
        run(ctx, id, ticket, move |_| {
            Ok(Outcome::Prepared {
                startup: load_settings.then(|| Box::new(startup::load())),
                preferences: load_settings
                    .then(|| Preferences::load().map_err(|error| format!("{error:#}"))),
                saved_key: load_settings
                    .then(|| openrouter::has_key().map_err(|error| format!("{error:#}"))),
                evidence: evidence.prepare(),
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
        if tab.browsing_sessions()
            || tab.device_busy
            || frame.prompt.is_some()
            || tab.session.prompts.current().is_some()
        {
            return None;
        }
        let origin = clipboard_paste::Origin {
            pane: tab.session.pane_id,
            group: self.tabs.active_group_id()?,
            connection: frame.connection_generation,
        };
        Some((origin, frame))
    }

    pub(super) fn analysis_source(
        &self,
        pane: u64,
        generation: u64,
    ) -> Option<(clipboard_paste::Origin, Arc<Snapshot>)> {
        let tab = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(tab)?.page else {
            return None;
        };
        let frame = live.session.frames.load();
        let group = self.tabs.group_id(tab)?;
        (frame.connection_generation == generation
            && frame.prompt.is_none()
            && live.session.prompts.current().is_none()
            && !live.device_busy
            && !live.browsing_sessions())
        .then_some((
            clipboard_paste::Origin {
                pane,
                group,
                connection: generation,
            },
            frame,
        ))
    }

    fn openrouter_page(&mut self, id: TabId) -> Option<&mut PageState> {
        match &mut self.tabs.get_mut(id)?.page {
            Page::OpenRouter(page) => Some(page),
            _ => None,
        }
    }

    pub(super) fn openrouter_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::Tracking(id, action) = action {
            self.tracking_action(id, action, ctx);
            return;
        }
        if let Action::ReaderEntry(request) = action {
            self.review_reader_entry(request, ctx);
            return;
        }
        if let Action::Scratchpad(id, edit) = action {
            self.scratchpad_action(id, edit, ctx);
            return;
        }
        if let Action::FitInput(id, sequence, limit) = action {
            // The draft can change between rendering the suggestion and a click.
            if self.tabs.active_id() == Some(id)
                && let Some(page) = self.openrouter_page(id)
                && page.sequence == sequence
                && page.conversation_visible()
                && !page.redaction_pending()
                && page.context_usage().fitting_limit() == Some(limit)
            {
                page.change_input_limit(limit);
                self.resize_command_preview(id);
            }
            return;
        }
        if let Action::InputLimit(id, sequence, Some(index)) = action
            && self.tabs.active_id() == Some(id)
            && let Some(page) = self.openrouter_page(id)
            && page.sequence == sequence
            && page.pending.is_none()
            && let Some(limit) = openrouter::InputLimit::CHOICES.get(index)
            && page.input_limit != *limit
        {
            page.change_input_limit(*limit);
            self.resize_command_preview(id);
            return;
        }
        if !matches!(
            action,
            Action::Ready(..) | Action::Preview(..) | Action::Budget(..)
        ) && matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::OpenRouter(page))
                if page.scratchpad.busy())
        {
            return;
        }
        if let Action::Find(id, edit) = action {
            if self.tabs.active_id() == Some(id)
                && self.can_open_window_dialog()
                && self.picker.is_none()
                && self.switcher.is_none()
                && let Some(page) = self.openrouter_page(id)
            {
                page.find_action(edit);
            }
            return;
        }
        if !matches!(action, Action::Ready(..) | Action::Preview(..) | Action::Budget(..))
            && self.tabs.active().is_some_and(|tab| {
                matches!(&tab.page, Page::OpenRouter(page)
                    if page.find.is_some() || (page.link_picker.is_some() && !matches!(action, Action::Link(..))))
            })
        {
            return;
        }
        if let Action::Suggestion(id, action) = action {
            self.suggestion_action(id, action, ctx);
            return;
        }
        let id = match &action {
            Action::ReturnReader(id, sequence, view) => {
                self.restore_reviewed_entry(*id, *sequence, *view, None);
                return;
            }
            Action::OpenDiagnosticText(id, target) => {
                if self.tabs.active_id() == Some(*id)
                    && self.can_open_window_dialog()
                    && self.picker.is_none()
                    && self.switcher.is_none()
                    && let Some(owner) = self.keyboard.hwnd()
                    && let Some(page) = self.openrouter_page(*id)
                    && page.can_pick_text(target)
                {
                    let target = target.clone();
                    let (ticket, _) = page.begin("Opening diagnostic text…", false);
                    let owner = owner.0 as usize;
                    run(ctx, *id, ticket, move |stopped| {
                        if stopped() {
                            return Ok(Outcome::DiagnosticText(target, None));
                        }
                        let text = file_picker::pick(owner, file_picker::Purpose::DiagnosticText)?
                            .map(|selection| openrouter::read_diagnostic_text(&selection.path))
                            .transpose()?;
                        Ok(Outcome::DiagnosticText(target, text))
                    });
                }
                return;
            }
            Action::Link(id, change) => {
                self.link_action(*id, change);
                return;
            }
            Action::ShowReport(id, sequence, turns) => {
                let pair = self.tabs.active_id() == Some(*id)
                    && matches!(self.tabs.active().map(|tab| &tab.page), Some(Page::OpenRouter(page))
                        if page.sequence == *sequence && page.turns.len() == *turns && page.linked_pair(self).is_some());
                if !self.triage.open
                    && (pair || self.report_conversation(*id, *sequence, *turns).is_some())
                {
                    self.reveal_report();
                }
                return;
            }
            Action::ShowTriageTable(id, sequence, turns) => {
                self.show_triage_table(*id, *sequence, *turns);
                return;
            }
            Action::InspectCitation(target) => {
                self.inspect_citation(*target);
                return;
            }
            Action::InspectLog(target) => {
                self.inspect_log_citation(*target, ctx);
                return;
            }
            Action::InspectCpu(target) => {
                self.inspect_cpu_citation(*target);
                return;
            }
            Action::AttachCpu(target) => {
                self.attach_cpu_profile(*target, ctx);
                return;
            }
            Action::InspectOutput(target) => {
                self.inspect_command_citation(*target);
                return;
            }
            Action::AttachLog(target) => {
                self.attach_log_entry(*target);
                return;
            }
            Action::AttachFromHealthLog(target) => {
                self.attach_from_health_log(*target, ctx);
                return;
            }
            Action::RelativeLogTime(target) => {
                self.use_relative_log_time(*target);
                return;
            }
            Action::RestoreInterval(target) => {
                self.restore_reviewed_interval(*target);
                return;
            }
            Action::AttachMemory(target) => {
                self.attach_memory_sample(*target);
                return;
            }
            Action::InspectMemory(citation) => {
                self.inspect_memory_citation(*citation);
                return;
            }
            Action::InspectStorage(citation) => {
                self.inspect_storage_citation(*citation);
                return;
            }
            Action::InspectInterval(citation) => {
                self.inspect_interval_citation(*citation);
                return;
            }
            Action::AttachPacketRange(target) => {
                self.attach_packet_range(*target);
                return;
            }
            Action::AttachWatchPoint(target) => {
                self.attach_watch_point(*target);
                return;
            }
            Action::AttachTriageChange(target) => {
                self.attach_triage_change(*target);
                return;
            }
            Action::AttachCpuChange(target) => {
                self.attach_cpu_change(target);
                return;
            }
            Action::AttachLogChange(target) => {
                self.attach_log_change(*target);
                return;
            }
            Action::AttachTimelineEvent(target) => {
                self.attach_timeline_event(*target);
                return;
            }
            Action::InspectPacket(citation) => {
                self.inspect_packet_citation(*citation);
                return;
            }
            Action::InspectWatch(citation) => {
                self.inspect_watch_citation(*citation, ctx);
                return;
            }
            Action::InspectTriageChange(citation) => {
                self.inspect_triage_change(*citation);
                return;
            }
            Action::InspectCpuChange(citation) => {
                self.inspect_cpu_change(*citation);
                return;
            }
            Action::InspectComparedLog(citation) => {
                self.inspect_compared_log(*citation, ctx);
                return;
            }
            Action::InspectTimelineEvent(citation) => {
                self.inspect_timeline_event(*citation);
                return;
            }
            Action::InspectSyscall(citation) => {
                self.inspect_syscall_citation(*citation, ctx);
                return;
            }
            Action::InspectTiming(citation) => {
                self.inspect_timing_citation(*citation, ctx);
                return;
            }
            Action::AttachSlowCalls(target) => {
                self.attach_slow_calls(target, ctx);
                return;
            }
            Action::AttachSyscall(target) => {
                self.attach_syscall_pair(*target, ctx);
                return;
            }
            Action::InspectProcess(citation) => {
                self.inspect_process_citation(*citation);
                return;
            }
            Action::AttachInterval(target) => {
                self.attach_health_interval(*target);
                return;
            }
            Action::ReviewTriageLines(target) => {
                self.review_triage_lines(target, ctx);
                return;
            }
            Action::AttachSample(target, lines) => {
                self.attach_triage_sample(*target, lines.as_ref());
                return;
            }
            Action::TriageMatch(target) => {
                self.triage_match(target, ctx);
                return;
            }
            Action::Suggestion(..)
            | Action::Find(..)
            | Action::Scratchpad(..)
            | Action::Tracking(..)
            | Action::ReaderEntry(_) => unreachable!(),
            Action::OpenSaved => {
                self.show_openrouter(Task::Draft, Evidence::Saved, ctx);
                return;
            }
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
            Action::AttachLast(target) | Action::AttachInView(target) => {
                self.attach_from_terminal(*target, matches!(action, Action::AttachInView(_)), ctx);
                return;
            }
            Action::AttachReviewed(target) | Action::AttachReviewedHere(target) => {
                let id = target.conversation.analysis;
                let capture = if matches!(action, Action::AttachReviewedHere(_)) {
                    let Some(Page::OpenRouter(page)) = self.tabs.active().map(|tab| &tab.page)
                    else {
                        return;
                    };
                    if self.tabs.active_id() != Some(id) {
                        return;
                    }
                    self.reviewed_for_analysis(id, page).ok()
                } else {
                    self.reviewed_capture()
                };
                let attached = capture
                    .filter(|(current, _)| current == target)
                    .is_some_and(|(_, entry)| {
                        self.attach_to_follow_up(
                            *target,
                            &entry,
                            command_history::analysis_excerpt_with_budget(
                                &entry,
                                None,
                                target.limit(),
                            ),
                            ctx,
                        )
                    });
                if attached {
                    if let Some(page) = self.openrouter_page(id) {
                        page.staged_review = true;
                    }
                } else {
                    self.window_error = Some("The reviewed result or conversation changed. Choose a capture from command history.".into());
                }
                return;
            }
            Action::AttachSelected(target) => {
                self.attach_selected(*target, ctx);
                return;
            }
            Action::GoToPane(target) => {
                self.go_to_analysis_pane(*target, ctx);
                return;
            }
            Action::SetupHistory(target) => {
                self.setup_history_from_analysis(*target, ctx);
                return;
            }
            Action::Source(id, sequence, request) => {
                self.change_analysis_source(*id, *sequence, *request, ctx);
                return;
            }
            Action::Attach(id, pane, generation)
            | Action::ChooseOutput(id, pane, generation)
            | Action::AttachViewport(id, pane, generation, ..) => {
                if self.tabs.active_id() != Some(*id) {
                    return;
                }
                let frame = self.analysis_source(*pane, *generation);
                let Some(page) = self
                    .openrouter_page(*id)
                    .filter(|p| p.bound_to(*pane, *generation) && p.can_attach())
                else {
                    return;
                };
                if let Action::AttachViewport(_, _, _, sequence, turns) = &action
                    && (*sequence != page.sequence || *turns != page.turns.len())
                {
                    return;
                }
                page.review = None;
                let Some((_, frame)) = frame else {
                    page.status = Some(
                        "The original pane closed, reconnected or is busy. No output was added."
                            .into(),
                    );
                    return;
                };
                if matches!(action, Action::AttachViewport(..)) {
                    let (ticket, _) = page.begin("Preparing visible terminal text…", false);
                    run(ctx, *id, ticket, move |_| {
                        Ok(Outcome::Captured(
                            Evidence::Viewport(frame)
                                .read()
                                .map(|viewport| Attachment::Viewport { viewport }),
                        ))
                    });
                    return;
                }
                if matches!(action, Action::ChooseOutput(..)) {
                    if frame.command_history.is_empty() {
                        page.status = Some(
                            "No completed commands available. Shell integration is required."
                                .into(),
                        );
                        return;
                    }
                    page.status = None;
                    self.choose_history_output(*pane, ctx);
                    return;
                }
                if !frame.command_history.back().is_some_and(|entry| {
                    page.attach_output(
                        entry,
                        command_history::analysis_excerpt_with_budget(
                            entry,
                            None,
                            page.input_limit.bytes(),
                        ),
                    )
                }) {
                    page.status = Some(
                        "No captured result for the last command. Check shell integration and command history."
                            .into(),
                    );
                }
                return;
            }
            Action::ExplainLast((target, id)) => {
                if let Some((_, frame)) = self
                    .openrouter_viewport()
                    .filter(|(origin, _)| origin == target)
                    && let Some(last) = frame.command_history.back().filter(|c| c.id == *id)
                    && let Some(text) = command_history::analysis_excerpt(last, None)
                {
                    self.review_command_output(
                        CommandStart::Terminal(&frame),
                        (target.pane, target.connection),
                        text,
                        last,
                        ctx,
                    );
                } else {
                    self.window_error = Some(
                        "The pane or completed command changed. Choose the command again.".into(),
                    );
                }
                return;
            }
            Action::ExplainViewport(target) => {
                if let Some((_, frame)) = self
                    .openrouter_viewport()
                    .filter(|(origin, _)| origin == target)
                {
                    self.show_openrouter(Task::Viewport, Evidence::Viewport(frame), ctx);
                } else {
                    self.window_error = Some("The focused pane changed. Choose the pane again to review its visible text.".into());
                }
                return;
            }
            Action::ShowProcesses(id, sequence, row) => {
                self.show_reviewed_processes(*id, *sequence, *row, ctx);
                return;
            }
            Action::BackToSource(id) => {
                if self.tabs.active_id() == Some(*id)
                    && let Some((source, pair)) = self
                        .openrouter_page(*id)
                        .and_then(|page| Some((page.source_tab?, page.group_difference)))
                {
                    if pair.is_some_and(|pair| !pair.current(self, source)) {
                        if let Some(page) = self.openrouter_page(*id) {
                            page.status =
                                Some("The original SSH group comparison is no longer open.".into());
                        }
                    } else if self.tabs.get(source).is_some() {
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
            | Action::Jump(id, ..)
            | Action::RevealEarlier(id, ..)
            | Action::Budget(id, ..)
            | Action::Preview(id, ..)
            | Action::ScrollPreview(id, ..)
            | Action::ReadPreview(id, ..)
            | Action::StopReply(id, ..)
            | Action::PartialReply(id, ..)
            | Action::SaveReply(id, ..)
            | Action::RecoverReply(id, ..)
            | Action::Context(id, _)
            | Action::Billing(id, _)
            | Action::InputLimit(id, ..)
            | Action::FitInput(id, ..)
            | Action::ReplyLimit(id, ..)
            | Action::IdleTimeout(id, ..)
            | Action::Opinion(id, _)
            | Action::Library(id, _)
            | Action::WebUi(id, _)
            | Action::Direct(id, _)
            | Action::Startup(id, _)
            | Action::ShowTerminalOutput(id, _)
            | Action::TerminalOutput(id, ..)
            | Action::Question(id, ..)
            | Action::CommandLine(id, ..)
            | Action::DismissReviewed(id, ..)
            | Action::TrimLog(id, _)
            | Action::Detach(id, _)
            | Action::SwitchExcerpt(id, _)
            | Action::Restart(id)
            | Action::Settings(id)
            | Action::History(id)
            | Action::Recent(id, ..)
            | Action::Branch(id, ..)
            | Action::Expand(id, ..)
            | Action::Key(id, _)
            | Action::SaveKey(id)
            | Action::RemoveKey(id)
            | Action::Model(id, _)
            | Action::WebModel(id, ..)
            | Action::UseRouter(id)
            | Action::Zdr(id, _)
            | Action::SaveSettings(id)
            | Action::Catalog(id, ..)
            | Action::Edit(id, ..)
            | Action::Redact(id, ..)
            | Action::Review(id)
            | Action::ReviewSuggested(id, ..)
            | Action::MaskDraft(id, _)
            | Action::MaskConversation(id, _)
            | Action::Send(id, _)
            | Action::Cancel(id)
            | Action::CopyCode(id, _)
            | Action::Copy(id) => *id,
        };
        let background = self.tabs.active_id() != Some(id);
        if matches!(
            action,
            Action::Send(..)
                | Action::Jump(..)
                | Action::RevealEarlier(..)
                | Action::ReplyLimit(..)
                | Action::IdleTimeout(..)
                | Action::CommandLine(..)
                | Action::MaskDraft(..)
                | Action::MaskConversation(..)
                | Action::UseRouter(_)
                | Action::TrimLog(..)
                | Action::Context(..)
                | Action::Billing(..)
                | Action::Opinion(..)
                | Action::Catalog(..)
                | Action::ReviewSuggested(..)
                | Action::DismissReviewed(..)
                | Action::Library(..)
                | Action::WebUi(..)
                | Action::Direct(..)
                | Action::Startup(..)
                | Action::ShowTerminalOutput(..)
                | Action::TerminalOutput(..)
                | Action::CopyCode(..)
                | Action::PartialReply(..)
                | Action::ReadPreview(..)
                | Action::StopReply(..)
                | Action::SaveReply(..)
                | Action::RecoverReply(..)
                | Action::Copy(_)
                | Action::Recent(..)
                | Action::Branch(..)
        ) && background
        {
            return;
        }
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        match action {
            Action::Jump(_, ticket, label) => page.jump(&ticket, &label),
            Action::RevealEarlier(_, ticket, token) => page.reveal_earlier(&ticket, &token),
            Action::ReplyLimit(_, sequence, opinion, index) => {
                if sequence == page.sequence
                    && opinion == page.opinion.is_some()
                    && let Some(limit) = index.and_then(|i| openrouter::ReplyLimit::CHOICES.get(i))
                {
                    page.change_reply_limit(*limit);
                }
            }
            Action::IdleTimeout(_, ticket, index) => {
                if page.pending.is_none()
                    && page.paused_reply.is_none()
                    && let Some(review) = page.review.as_mut()
                    && let Some(timeout) =
                        index.and_then(|i| openrouter::StreamIdleTimeout::CHOICES.get(i))
                {
                    review.set_idle_timeout(&ticket, *timeout);
                }
            }
            Action::Budget(_, notice) => page.accept_reminder(notice),
            Action::Preview(_, ticket) => {
                if let Some(pending) = &mut page.pending
                    && Arc::ptr_eq(&ticket, &pending.ticket)
                    && let Some(preview) = &mut pending.preview
                {
                    preview.flush();
                }
            }
            Action::ScrollPreview(_, ticket, follow) => {
                page.scroll_preview(&ticket, follow);
            }
            Action::ReadPreview(_, ticket, action) => page.read_preview(&ticket, action),
            Action::StopReply(_, ticket, stop) => page.stop_waiting(Some((&ticket, stop))),
            Action::PartialReply(_, ticket, command) => page.partial_reply(&ticket, command),
            Action::RecoverReply(_, ticket, action) => page.recover_reply(&ticket, action),
            Action::SaveReply(_, target) => {
                if let Some((subject, text)) = target.snapshot(page) {
                    self.begin_text_export(
                        subject,
                        move |file| {
                            use std::io::Write;
                            file.write_all(text.as_bytes())
                        },
                        ctx,
                    );
                }
            }
            Action::Ready(_, ticket, result) => {
                let inserted = match &result {
                    Ok(Outcome::Inserted(target, _))
                        if page
                            .pending
                            .as_ref()
                            .is_some_and(|p| Arc::ptr_eq(&p.ticket, &ticket)) =>
                    {
                        Some(*target)
                    }
                    _ => None,
                };
                page.finish(ticket, result);
                if !background {
                    page.acknowledge_analysis_activity();
                }
                if page.pending.is_none() && matches!(page.library, library::Panel::Opening) {
                    if page.loaded {
                        page.open_library(id, ctx);
                    } else {
                        page.library = library::Panel::Closed;
                    }
                }
                if let Some(target) = inserted {
                    self.show_inserted_command(id, target, ctx);
                }
            }
            Action::TerminalOutput(_, owner, terminal_output::Edit::SaveText(version)) => {
                if page.pending.is_none()
                    && let Some(panel) = &page.terminal_output
                    && let Some((subject, text)) =
                        panel.save_snapshot(&owner, &version, page.input_limit)
                {
                    // Freeze the reviewed text before opening the asynchronous picker.
                    self.begin_text_export(
                        subject,
                        move |file| {
                            use std::io::Write;
                            file.write_all(text.as_bytes())
                        },
                        ctx,
                    );
                }
            }
            Action::TerminalOutput(_, owner, edit) => {
                page.terminal_output_action(id, owner, edit, ctx)
            }
            _ if page.terminal_output.is_some() => (),
            Action::ShowTerminalOutput(_, sequence) if sequence == page.sequence => {
                page.open_terminal_output()
            }
            Action::Recent(_, ticket, change) => page.recent_action(ticket, change),
            _ if page.recent_panel.is_some() => (),
            _ if page.suggestion.is_some() => (),
            Action::Catalog(_, owner, server, change)
                if !page.needs_provider
                    && page.server() == server.as_ref()
                    && !page.direct.editing()
                    && page.web_model.as_ref().is_none_or(|active| active.current)
                    && page.pending.is_none()
                    && page.picker.is_none()
                    && page.web.is_none()
                    && matches!(page.library, library::Panel::Closed) =>
            {
                if let Some(preferred) = page.catalog_change(owner, change) {
                    let status = if server.as_ref().is_some_and(|s| s.is_openai()) {
                        "Fetching the OpenAI model catalog…"
                    } else if server.is_some() {
                        "Fetching the Open WebUI model catalog…"
                    } else {
                        "Fetching the OpenRouter model catalog…"
                    };
                    let (ticket, cancel) = page.begin(status, true);
                    let cancel = cancel.unwrap();
                    run(ctx, id, ticket, move |stopped| {
                        let cancelled = || stopped() || cancel.load(Ordering::Acquire);
                        match server {
                            Some(server) => {
                                openrouter::webui::models(&server, &preferred, cancelled)
                            }
                            None => openrouter::models(&preferred, cancelled),
                        }
                        .map(Outcome::Models)
                    });
                }
            }
            Action::Opinion(_, action)
                if !page.needs_provider
                    && page.pending.is_none()
                    && page.paused_reply.is_none()
                    && page.picker.is_none()
                    && page.web.is_none()
                    && matches!(page.library, library::Panel::Closed) =>
            {
                let review_requested = matches!(action, opinion::Action::Review(_));
                if page.opinion_action(action)
                    && let Some(review) = &page.review
                {
                    page.apply(id, Action::Send(id, review.ticket()), ctx);
                } else if review_requested {
                    page.check_reminder(id, ctx);
                }
            }
            _ if page.opinion.is_some()
                && !matches!(
                    action,
                    Action::Cancel(_)
                        | Action::Expand(_, _, Section::Instructions, _)
                        | Action::MaskConversation(..)
                ) => {}
            Action::Context(_, change)
                if page.pending.is_none()
                    && page.web.is_none()
                    && matches!(page.library, library::Panel::Closed) =>
            {
                page.context_action(change)
            }
            _ if page.picker.is_some() => (),
            Action::WebUi(_, action) if !page.direct.editing() => page.web_action(id, action, ctx),
            _ if page.web.is_some() => (),
            Action::Library(_, change) if page.pending.is_none() => {
                page.library_action(id, change, ctx)
            }
            _ if !matches!(page.library, library::Panel::Closed) => (),
            Action::Direct(_, action) => page.direct_action(id, action, ctx),
            Action::Startup(_, edit) => page.update_startup(id, edit, ctx),
            Action::Billing(_, edit)
                if page.show_settings && page.pending.is_none() && !page.direct.editing() =>
            {
                page.billing_action(id, edit, ctx)
            }
            Action::Detach(_, sequence) if page.can_return_to_local_checks() => {
                page.remove_attachment(sequence);
            }
            _ if page.needs_provider && !matches!(action, Action::UseRouter(_)) => (),
            Action::Expand(_, sequence, section, open) if sequence == page.sequence => {
                if open {
                    page.expanded.insert(section);
                } else {
                    if section == Section::Earlier {
                        page.cancel_earlier_jump();
                    }
                    page.expanded.remove(&section);
                }
            }
            Action::CopyCode(_, code) => {
                // A queued click from an archived/replaced reply cannot write
                // to the clipboard, even if its text happens to match.
                if page.has_snippet(&code) {
                    page.status = Some(match w11term::clipboard::write(&display_safe(&code)) {
                        Ok(()) => "Copied code block".into(),
                        Err(error) => format!("{error:#}"),
                    });
                }
            }
            Action::Cancel(_) => page.stop_waiting(None),
            Action::CommandLine(_, sequence, include) if page.pending.is_none() => {
                if page.change_command(sequence, include) {
                    self.resize_command_preview(id);
                }
            }
            action if page.pending.is_none() => page.apply(id, action, ctx),
            _ => (),
        }
    }
}

impl PageState {
    pub(super) fn file_review_back(&self, app: &TerminalApp) -> Option<Message> {
        let source = self.file_return.as_ref()?;
        if self.conversation_visible()
            || self
                .terminal_output
                .as_ref()
                .is_some_and(|panel| panel.local_editor())
        {
            source.back_message(app)
        } else {
            None
        }
    }

    pub(super) fn back_source(&self) -> Option<TabId> {
        self.source_tab
    }

    fn change_reply_limit(&mut self, limit: openrouter::ReplyLimit) {
        if self.pending.is_some() || self.redaction_pending() || limit == self.reply_limit {
            return;
        }
        self.reply_limit = limit;
        self.review = None;
        self.addresses = Default::default();
        if let Some(panel) = self.opinion.as_mut() {
            panel.reset_approval();
        }
    }

    fn change_input_limit(&mut self, limit: openrouter::InputLimit) {
        // A selection event can arrive after the redaction editor disables
        // the combo. Keep the limit and its preview in sync.
        if self.redaction_pending() {
            return;
        }
        self.input_limit = limit;
        self.scratchpad.changed_limit();
        if let Some(panel) = &mut self.terminal_output {
            panel.changed_limit();
        }
        if let Some(web) = &mut self.web {
            web.changed_limit();
        }
        self.review = None;
        self.status = None;
        self.resize_report_preview();
    }

    fn waiting_for_checks(&self) -> bool {
        self.task == Some(Task::Scratchpad) && self.turns.is_empty() && self.attachment.is_none()
    }

    // Only the standalone scratchpad can work before a provider is chosen.
    // Keep needs_provider set so no model request or fallback is authorized.
    fn requires_provider_choice(&self) -> bool {
        self.needs_provider && !self.waiting_for_checks()
    }

    fn can_return_to_local_checks(&self) -> bool {
        self.needs_provider
            && self.task == Some(Task::Scratchpad)
            && self.turns.is_empty()
            && matches!(self.attachment, Some(Attachment::Scratchpad { .. }))
            && self.conversation_visible()
            && !self.direct.editing()
            && !self.redaction_pending()
    }

    fn editable(&self) -> bool {
        (self.turns.is_empty() && !self.waiting_for_checks()) || self.attachment.is_some()
    }

    fn draft_text(&self) -> &str {
        if self.edit_primary {
            &self.evidence
        } else {
            self.attachment.as_deref().unwrap_or(&self.evidence)
        }
    }

    fn has_snippet(&self, code: &Arc<str>) -> bool {
        self.turns
            .iter()
            .filter_map(|turn| turn.formatted.get())
            .any(|reply| reply.snippets.iter().any(|s| Arc::ptr_eq(s, code)))
    }

    fn dismiss_analysis_panels(&mut self) {
        self.acknowledge_analysis_activity();
        self.dismiss_reply_reader();
        self.anchors.matched = None;
        self.cancel_earlier_jump();
        self.scratchpad.dismiss();
        // Saved analyses can open over an existing draft without switch_away.
        // Retire the importer's credentials and callbacks before a library read.
        self.terminal_output = None;
        self.direct = direct::State::default();
        self.key = Zeroizing::default();
        self.suggestion = None;
        self.find = None;
        self.link_picker = None;
        self.picker = None;
        self.opinion = None;
        self.web = None;
        self.recent_panel = None;
    }

    fn conversation_visible(&self) -> bool {
        self.pending.is_none()
            && self.paused_reply.is_none()
            && !self.scratchpad.busy()
            && self.terminal_output.is_none()
            && self.find.is_none()
            && self.link_picker.is_none()
            && matches!(self.library, library::Panel::Closed)
            && self.web.is_none()
            && self.suggestion.is_none()
            && self.recent_panel.is_none()
            && self.picker.is_none()
            && self.opinion.is_none()
    }

    fn bound_to(&self, pane: u64, generation: u64) -> bool {
        self.conversation_visible() && self.terminal() == Some((pane, generation))
    }

    fn health_section_target(&self, id: TabId, visit: &Arc<()>) -> Option<(QuoteTarget, bool)> {
        if self.task != Some(Task::HealthSection)
            || self.turns.is_empty()
            || !self.health_history.ptr_eq(&Arc::downgrade(visit))
        {
            return None;
        }
        let target = QuoteTarget {
            id,
            sequence: self.sequence,
            turns: self.turns.len(),
        };
        // Keep the paperclip in place while a draft is staged, but never
        // replace an excerpt already being edited.
        Some((target, self.quote_id(id).is_some()))
    }

    fn quote_id(&self, id: TabId) -> Option<QuoteTarget> {
        if !self.conversation_visible() || self.quote_target().is_none() || self.prepare_result {
            return None;
        }
        Some(QuoteTarget {
            id,
            sequence: self.sequence,
            turns: self.turns.len(),
        })
    }

    fn file_question(&self, id: TabId, origin: Option<(u64, u64)>) -> Option<QuoteTarget> {
        // Saved and multi-source comparisons have no single trusted session.
        // Only an unlinked conversation can accept them as an attachment.
        if !self.can_open_diagnostic_text()
            || self.terminal().is_some_and(|pane| Some(pane) != origin)
        {
            return None;
        }
        self.quote_id(id)
    }

    fn quote_target(&self) -> Option<&'static str> {
        if self.can_attach() {
            Some("follow-up")
        } else if self.turns.is_empty()
            && self.task.is_some_and(Task::accepts_initial_quote)
            && !self.evidence.trim().is_empty()
            && self.attachment.is_none()
            && !self.redaction_pending()
        {
            Some("first question")
        } else {
            None
        }
    }

    fn has_initial_quote(&self) -> bool {
        self.turns.is_empty()
            && self
                .attachment
                .as_ref()
                .is_some_and(Attachment::is_analysis_quote)
    }

    fn editing_quote(&self) -> bool {
        self.has_initial_quote() && !self.edit_primary
    }

    fn switch_excerpt(&mut self, sequence: u64) {
        if self.sequence != sequence || !self.has_initial_quote() || self.redaction_pending() {
            return;
        }
        self.sequence += 1;
        self.review = None;
        self.redaction = None;
        self.edit_primary = !self.edit_primary;
    }

    fn remove_attachment(&mut self, sequence: u64) {
        if self.sequence != sequence || self.attachment.is_none() || self.redaction_pending() {
            return;
        }
        if self.has_initial_quote() {
            // The command toggle and original capture still belong together.
            self.scratchpad.finish_attachment(false);
            self.sequence += 1;
            self.edit_primary = false;
            self.attachment = None;
            self.redaction = None;
            self.review = None;
            self.status = None;
        } else {
            self.detach();
        }
    }

    fn snapshot_route(
        &self,
        id: TabId,
        source: &health::snapshot::Source,
    ) -> Option<health::snapshot::Route> {
        use health::snapshot::Route;
        let old = self.inspection_review.as_ref()?;
        if self.task != Some(source.task()) || !old.same_inspection(source) {
            return None;
        }
        if old == source {
            return Some(Route::Resume(id, self.sequence));
        }
        (self.conversation_visible() && self.can_attach()).then_some(Route::FollowUp(
            id,
            self.sequence,
            self.turns.len(),
        ))
    }

    fn can_attach(&self) -> bool {
        !self.turns.is_empty() && self.attachment.is_none() && !self.redaction_pending()
    }

    fn follow_up_target(&self, analysis: TabId, command: CommandTarget) -> Option<FollowUpTarget> {
        let (origin, command) = command;
        Some(FollowUpTarget {
            conversation: self.conversation_target(analysis, origin)?,
            command,
        })
    }

    fn conversation_target(
        &self,
        analysis: TabId,
        origin: clipboard_paste::Origin,
    ) -> Option<ConversationTarget> {
        self.source_target(analysis, origin)
            .filter(|_| self.can_attach())
    }

    fn source_target(
        &self,
        analysis: TabId,
        origin: clipboard_paste::Origin,
    ) -> Option<ConversationTarget> {
        self.bound_to(origin.pane, origin.connection)
            .then_some(ConversationTarget {
                origin,
                analysis,
                sequence: self.sequence,
                turns: self.turns.len(),
                limit: self.input_limit,
            })
    }

    fn attach_output(
        &mut self,
        entry: &wezterm_term::CompletedCommand,
        text: Option<command_history::Excerpt>,
    ) -> bool {
        let Some(mut excerpt) = text else {
            return false;
        };
        let Some(ordinal) = self.next_result() else {
            return false;
        };
        self.prepare_result = false;
        self.staged_output = Some(CapturedOutput::Command(output::Source::result(
            entry.id,
            ordinal,
            &mut excerpt,
        )));
        self.review = None;
        self.command = command::Line::from_capture(entry);
        self.attachment = Some(Attachment::Command(
            excerpt.text.replace("\r\n", "\r").replace('\n', "\r"),
        ));
        self.status = None;
        true
    }

    fn detach(&mut self) {
        self.tracked = None;
        self.scratchpad.finish_attachment(false);
        self.edit_primary = false;
        self.prepare_result = false;
        self.staged_review = false;
        self.staged_output = None;
        self.attachment = None;
        self.review = None;
        self.redaction = None;
        self.command = None;
        self.status = None;
    }

    fn start_quoted_analysis(&mut self, text: String) {
        self.web = None;
        self.library = library::Panel::Closed;
        let limit = self.input_limit;
        self.switch_away();
        self.input_limit = limit;
        self.set_settings_visible(!self.can_submit() || self.selected_model().is_empty());
        self.pane = None;
        self.source_tab = None;
        self.task = Some(Task::WebChat);
        self.question.clear();
        self.set_evidence(Ok(text));
        self.input_edited = true;
        if self.status.is_none() {
            self.status = Some(
                "Draft only. Check the quoted text and add your question before sending.".into(),
            );
        }
    }

    fn stage_excerpt(&mut self, mut excerpt: Attachment) {
        self.web = None;
        self.library = library::Panel::Closed;
        self.recent_panel = None;
        // Local SSH checks can precede provider setup. Leave any unfinished
        // model settings in place while the first question is being drafted.
        if !self.turns.is_empty() || !matches!(excerpt, Attachment::Scratchpad { .. }) {
            self.set_settings_visible(false);
        }
        if self.turns.is_empty() && excerpt.is_analysis_quote() {
            self.sequence += 1;
            self.review = None;
            self.redaction = None;
            self.edit_primary = false;
        } else {
            self.detach();
        }
        *excerpt.text_mut() = self.prepare_text(&excerpt);
        self.attachment = Some(excerpt);
    }

    fn branch(&mut self, sequence: u64, keep: usize) {
        if self.sequence != sequence || !(1..self.turns.len()).contains(&keep) {
            return;
        }
        if self.attachment.is_some() {
            self.status = Some("Finish or remove the attached output before branching.".into());
            return;
        }
        self.keep_turns(|index| index < keep);
        self.status = Some(format!(
            "Branched from reply {keep}. The original is in Recent analyses."
        ));
    }

    fn prepare_text(&mut self, text: &str) -> String {
        // CRLF pairs can halve the byte count. Leave enough input to
        // fill the limit, including one UTF-8 character at the boundary.
        let prefix = clip(text, 2 * openrouter::HARD_INPUT + 4);
        let clipped = prefix.len() < text.len();
        let text = display_safe(prefix)
            .replace("\r\n", "\r")
            .replace('\n', "\r");
        self.status = (clipped || text.len() > openrouter::HARD_INPUT)
            .then(|| "The preview includes the first 1024 KiB of the selected evidence.".into());
        clip(&text, openrouter::HARD_INPUT).to_owned()
    }

    fn set_evidence(&mut self, evidence: Result<String, &'static str>) {
        match evidence {
            Ok(text) => {
                if let Some(source) = &mut self.cpu_source {
                    source.capture(&text);
                }
                self.evidence = self.prepare_text(&text);
            }
            Err(error) => self.status = Some(error.into()),
        }
    }

    fn begin(&mut self, status: &str, cancellable: bool) -> (Arc<()>, Option<Arc<AtomicBool>>) {
        self.acknowledge_analysis_activity();
        self.paused_reply = None;
        self.anchors.matched = None;
        self.cancel_earlier_jump();
        let ticket = Arc::new(());
        let cancel = cancellable.then(|| Arc::new(AtomicBool::new(false)));
        self.pending = Some(Pending {
            ticket: ticket.clone(),
            cancel: cancel.clone(),
            preview: None,
            preview_timer: None,
        });
        self.status = Some(status.into());
        (ticket, cancel)
    }

    fn finish(&mut self, ticket: Arc<()>, result: Result<Outcome, String>) {
        let Some(pending) = self
            .pending
            .take_if(|pending| Arc::ptr_eq(&ticket, &pending.ticket))
        else {
            return;
        };
        self.status = None;
        if result.is_err()
            && let Some(panel) = &mut self.terminal_output
        {
            panel.stop_following();
        }
        if self.scratchpad.stopping() {
            // The matching worker has released the SSH diagnostic lock. A
            // completed result queued just before Stop must also be discarded.
            let notice = if self.scratchpad.running_group() {
                "Discarded this group. Remote commands may still be running."
            } else {
                "Stopped collecting. The remote command may still be running."
            };
            self.scratchpad.fail(notice.into());
            return;
        }
        let unrecorded = matches!(result, Ok(Outcome::Unrecorded(_)));
        match result {
            Ok(Outcome::Usage(ledger, setting)) => self.usage_loaded(ledger, setting),
            Ok(Outcome::Check(done)) => self.scratchpad.finish(done),
            Ok(Outcome::Group(checks)) => self.scratchpad.finish_group(checks),
            Err(error) if self.scratchpad.busy() => self.scratchpad.fail(error),
            Ok(Outcome::Startup(saved)) => self.finish_startup(saved),
            Ok(Outcome::Inserted(target, prepare)) => {
                self.tracked = None;
                self.reviewed_prompt = Some(target.prompt);
                self.prepare_result = prepare && self.can_attach();
            }
            Ok(Outcome::Library(change)) => self.finish_library(change),
            Ok(Outcome::WebUi(change)) => self.finish_web(change),
            Ok(Outcome::Direct(change)) => self.direct_outcome(change),
            Ok(Outcome::TerminalOutput(change)) => self.finish_terminal_output(change),
            Ok(Outcome::DiagnosticText(target, Some(text))) => self.picked_text(&target, text),
            Ok(Outcome::DiagnosticText(_, None)) => {}
            Ok(Outcome::Prepared {
                startup,
                preferences,
                saved_key,
                evidence,
            }) => {
                let evidence = evidence.map(|(text, bytes)| {
                    self.report_bytes = bytes;
                    text
                });
                self.set_evidence(evidence);
                if let Some(preferences) = preferences {
                    match preferences {
                        Ok(prefs) => self.prefs = prefs,
                        Err(error) => self.status = Some(error),
                    }
                }
                if let Some(saved_key) = saved_key {
                    match saved_key {
                        Ok(saved) => {
                            self.saved_key = saved;
                            self.set_settings_visible(!saved || self.prefs.model.is_empty());
                        }
                        Err(error) => self.status = Some(error),
                    }
                }
                if !self.loaded
                    && let Some(startup) = startup
                {
                    self.initialize_provider(*startup);
                }
                self.loaded = true;
                self.preview_captured_text();
                if self.waiting_for_checks() {
                    self.set_settings_visible(false);
                }
            }
            Ok(Outcome::Key(saved)) => {
                self.saved_key = saved;
                self.show_settings = true;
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
            Ok(Outcome::Models(mut catalog)) => {
                let count = catalog.models.len();
                let provider = self.server().map_or("OpenRouter", |s| s.provider());
                self.status = Some(if catalog.shortened {
                    format!("Showing {count} {provider} models. Enter any other model ID manually.")
                } else {
                    format!("Loaded {count} {provider} models")
                });
                for model in &mut catalog.models {
                    model.name = approval_text_preview(&model.name, 120);
                    if let Some(server) = self.server() {
                        model.facts = server.openai_rates(&model.id).unwrap_or_default();
                    }
                }
                let models: Arc<[Model]> = catalog.models.into();
                let current = self
                    .web_model
                    .as_mut()
                    .map_or(&mut self.model_picker, |active| &mut active.picker);
                if let Some(panel) = &mut self.opinion {
                    ModelPicker::refresh(&mut panel.picker, models.clone());
                }
                ModelPicker::refresh(current, models);
            }
            Ok(Outcome::Captured(Ok(Attachment::CpuProfile { cpu_profile }))) => {
                let rows = cpu::Rows::capture(&cpu_profile);
                self.stage_excerpt(Attachment::CpuProfile { cpu_profile });
                self.staged_output = Some(CapturedOutput::Cpu(rows));
            }
            Ok(Outcome::Captured(Ok(mut attachment))) => {
                self.detach();
                let text = self.prepare_text(&attachment);
                if text.trim().is_empty() {
                    self.status = Some("No visible text to attach.".into());
                } else {
                    *attachment.text_mut() = text;
                    self.attachment = Some(attachment);
                }
            }
            Ok(Outcome::Captured(Err(error))) => self.status = Some(error.into()),
            Ok(Outcome::SourceViewport(capture)) => self.receive_viewport(capture),
            Ok(Outcome::Reply(mut reply) | Outcome::Unrecorded(mut reply)) => {
                self.reply_notice = Some(if reply.truncated {
                    streaming::ReplyNotice::Limited
                } else {
                    streaming::ReplyNotice::Ready
                });
                self.interrupted_reply = None;
                // Commit the actual reply immediately. Only the reader stays
                // on the paused preview, without a worker or timer attached.
                self.paused_reply = pending
                    .preview
                    .and_then(|preview| preview.finish(reply.truncated))
                    .map(|preview| (ticket, preview));
                if unrecorded {
                    self.status = Some(
                        "Reply received. Its usage could not be added to local totals.".into(),
                    );
                }
                reply.text = display_safe(&reply.text);
                if let Some(panel) = &mut self.opinion {
                    panel.receive(reply);
                    return;
                }
                if matches!(self.attachment, Some(Attachment::Scratchpad { .. })) {
                    self.scratchpad.finish_attachment(true);
                }
                self.command = None;
                self.alternates.clear();
                self.tracked = None;
                self.edit_primary = false;
                if std::mem::take(&mut self.staged_review) {
                    self.reviewed_prompt = None;
                }
                self.input_edited = false;
                self.set_settings_visible(false);
                self.expanded.remove(&Section::SyscallAliases);
                let output = self.commit_output();
                if matches!(
                    self.task,
                    Some(Task::ServiceComparison | Task::ContainerComparison)
                ) && (self.turns.is_empty()
                    || matches!(
                        self.attachment,
                        Some(Attachment::InspectionComparison { .. })
                    ))
                {
                    self.reviewed_comparison = self.inspection_review.clone();
                }
                self.turns.push(Turn {
                    output,
                    attachment: self.attachment.take().map(Attachment::normalized),
                    formatted: Default::default(),
                    question: std::mem::take(&mut self.question)
                        .replace("\r\n", "\n")
                        .replace('\r', "\n"),
                    reply,
                });
            }
            Err(error) => {
                // Retire the live callbacks. A failed retry with no new text
                // must not destroy an interrupted answer from this draft.
                if let Some(preview) = pending.preview {
                    if let Some(preview) = preview.interrupt(&error) {
                        self.reply_notice = Some(streaming::ReplyNotice::Interrupted);
                        self.interrupted_reply = None;
                        self.paused_reply = Some((Arc::new(()), preview));
                    } else {
                        self.reply_notice = Some(streaming::ReplyNotice::Failed);
                    }
                }
                self.status = Some(error);
            }
        }
    }

    fn set_settings_visible(&mut self, visible: bool) {
        if !visible {
            self.billing = Default::default();
            self.key = Zeroizing::default();
            self.direct = direct::State::default();
        }
        self.show_settings = visible || self.needs_provider;
    }

    fn apply(&mut self, id: TabId, action: Action, ctx: &ComponentContext<TerminalApp>) {
        match action {
            Action::Key(_, value)
                if self.web_model.is_none() && self.show_settings && !self.direct.editing() =>
            {
                self.key = value
            }
            Action::SaveKey(_) if self.web_model.is_none() && !self.direct.editing() => {
                let key = std::mem::take(&mut self.key);
                self.review = None;
                let (ticket, _) = self.begin("Protecting the OpenRouter key with Windows…", false);
                run(ctx, id, ticket, move |_| {
                    openrouter::save_key(&key)?;
                    Ok(Outcome::Key(true))
                });
            }
            Action::RemoveKey(_) if self.web_model.is_none() && !self.direct.editing() => {
                self.key = Zeroizing::default();
                self.review = None;
                let (ticket, _) = self.begin("Removing the saved OpenRouter key…", false);
                run(ctx, id, ticket, |_| {
                    openrouter::remove_key()?;
                    Ok(Outcome::Key(false))
                });
            }
            Action::UseRouter(_)
                if (self.web_model.is_some() || self.needs_provider)
                    && self.show_settings
                    && !self.direct.editing() =>
            {
                self.web_model = None;
                self.needs_provider = false;
                self.review = None;
                self.status = None;
            }
            Action::WebModel(_, server, model) if !self.direct.editing() => {
                if let Some(active) = &mut self.web_model
                    && active.server == server
                    && active.model != model
                    && active.current
                {
                    active.model = model;
                    self.review = None;
                }
            }
            Action::Model(_, model) if self.web_model.is_none() && !self.direct.editing() => {
                self.set_model(model)
            }
            Action::Zdr(_, require)
                if self.web_model.is_none()
                    && !self.direct.editing()
                    && self.prefs.require_zdr != require =>
            {
                self.review = None;
                self.prefs.require_zdr = require;
            }
            Action::SaveSettings(_) if self.web_model.is_none() && !self.direct.editing() => {
                let prefs = self.prefs.clone();
                let (ticket, _) = self.begin("Saving OpenRouter settings…", false);
                run(ctx, id, ticket, move |_| {
                    prefs.save()?;
                    Ok(Outcome::SettingsSaved)
                });
            }
            Action::Settings(_) => {
                self.set_settings_visible(!self.show_settings);
                self.review = None;
            }
            Action::History(_) if !self.recent.is_empty() => {
                self.recent_panel = Some(Box::default());
                self.review = None;
            }
            Action::Branch(_, sequence, keep) => self.branch(sequence, keep),
            Action::Restart(_) if !self.turns.is_empty() => self.restart_evidence(),
            Action::Question(_, sequence, question)
                if sequence == self.sequence && self.question != question =>
            {
                self.edit_question(question);
            }
            Action::DismissReviewed(_, sequence, prompt)
                if self.sequence == sequence
                    && self.reviewed_prompt == Some(prompt)
                    && self.conversation_visible()
                    && self.can_attach() =>
            {
                self.reviewed_prompt = None;
                self.prepare_result = false;
            }
            Action::Detach(_, sequence) => self.remove_attachment(sequence),
            Action::SwitchExcerpt(_, sequence) => self.switch_excerpt(sequence),
            Action::TrimLog(_, trim) => self.trim_log(trim),
            Action::Edit(_, sequence, evidence)
                if sequence == self.sequence
                    && self.editable()
                    && self.draft_text() != evidence =>
            {
                let editing_quote = self.editing_quote();
                if !editing_quote {
                    self.freeze_command_preview();
                }
                self.input_edited |= self.turns.is_empty() && !editing_quote;
                self.review = None;
                if let Some(editor) = &mut self.redaction {
                    editor.clear_undo();
                }
                let text = self
                    .attachment
                    .as_mut()
                    .filter(|_| !self.edit_primary)
                    .map(Attachment::text_mut)
                    .unwrap_or(&mut self.evidence);
                if !editing_quote {
                    Self::track_command_edit(&mut self.command, text, &evidence);
                }
                *text = evidence;
            }
            Action::Redact(_, sequence, edit)
                if sequence == self.sequence && (self.editable() || self.has_question()) =>
            {
                self.redact(edit)
            }
            Action::Review(_) | Action::ReviewSuggested(..)
                if !self.redaction_pending() && !self.direct.editing() =>
            {
                if let Action::ReviewSuggested(_, sequence, turns, suggested) = action
                    && !self.draft_suggested(sequence, turns, suggested)
                {
                    return;
                }
                self.prepare_result = false;
                self.redaction = None;
                self.status = None;
                self.review = None;
                let mut preferences = self.prefs.clone();
                preferences.model = self.selected_model().to_owned();
                let result = Review::prepare_with_limit(
                    self.task.unwrap_or(Task::Draft),
                    preferences,
                    self.evidence.replace("\r\n", "\n").replace('\r', "\n"),
                    self.server().cloned(),
                    self.input_limit,
                )
                .and_then(|review| {
                    review.with_reply_limit(self.reply_limit).conversation(
                        self.turns.iter().map(Turn::parts),
                        &self.question.replace("\r\n", "\n").replace('\r', "\n"),
                        self.attachment.clone().map(Attachment::normalized).as_ref(),
                    )
                });
                match result {
                    Ok(review) => {
                        self.addresses = redaction::Notice::scan(&review, false);
                        self.review = Some(review);
                        self.check_reminder(id, ctx);
                    }
                    Err(error) => self.status = Some(format!("{error:#}")),
                }
            }
            Action::MaskDraft(_, ticket) => self.mask_reviewed_draft(&ticket),
            Action::MaskConversation(_, ticket) => self.mask_conversation(&ticket),
            Action::Send(_, ticket) if self.paused_reply.is_none() => {
                let Some(review) = self.take_review(&ticket) else {
                    return;
                };
                let (ticket, cancel) = self.begin(self.waiting_label(), true);
                let cancel = cancel.unwrap();
                // The timer only signals. Completion can overtake a pending
                // UI tick, so the reader drains any final text on interruption.
                let preview = streaming::Preview::default();
                let latest = preview.updates.clone();
                let reader = latest.clone();
                let sender = ctx.sender();
                let request = ticket.clone();
                let pending = self.pending.as_mut().unwrap();
                pending.preview = Some(preview);
                pending.preview_timer = crate::ui_timer::RetryTimer::new(move || {
                    if reader.lock().unwrap().queue_tick() {
                        sender.send(message(Action::Preview(id, request.clone())));
                    }
                })
                .ok();
                run(ctx, id, ticket, move |stopped| {
                    let provider = review.provider();
                    let reply = review
                        .submit_with_preview(
                            || stopped() || cancel.load(Ordering::Acquire),
                            |text| latest.lock().unwrap().receive(text),
                        )
                        .map_err(|error| billing::account_empty_answer(provider, error))?;
                    // Account once, after the full reply, even if this tab goes
                    // away before the completion can be delivered to the UI.
                    Ok(
                        if openrouter::ledger::record(provider, reply.usage.as_ref()).is_ok() {
                            Outcome::Reply(reply)
                        } else {
                            Outcome::Unrecorded(reply)
                        },
                    )
                });
            }
            Action::Copy(_) => {
                if let Some(Turn { reply, .. }) = self.turns.last() {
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
        let active = self
            .web_model
            .as_mut()
            .map_or(&mut self.prefs.model, |web| &mut web.model);
        if *active != model {
            self.review = None;
            *active = model;
        }
    }

    fn is_direct(&self) -> bool {
        self.server().is_some_and(|server| server.is_openai())
    }

    // Shared by the page, tab strip and cross-window search. Never expose
    // connection names, URLs, model IDs or evidence in a window title.
    pub(super) fn assistance_title(&self) -> &'static str {
        if self.requires_provider_choice() {
            return "Choose provider";
        }
        if self.waiting_for_checks() {
            return "SSH scratchpad";
        }
        match self.web_model.as_deref() {
            Some(active) if !active.current => "Choose provider",
            Some(active) if active.server.is_official_openai() => "OpenAI assistance",
            Some(active) if active.server.is_openai() => "OpenAI compatible",
            Some(_) => "Open WebUI assistance",
            None => LABEL,
        }
    }

    fn settings_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let button = panel_button(id, ctx);
        if self.direct_fields(id, ctx, idle, fields) {
            return;
        }
        if self.web_model.is_some() {
            return self.web_model_fields(id, ctx, idle, fields);
        }
        if self.show_settings || !self.loaded {
            fields.extend([
                self.provider_controls(id, ctx, idle),
                line(
                    "key-state",
                    if self.saved_key {
                        "OpenRouter API key is stored with Windows protection"
                    } else {
                        "Save an OpenRouter key or choose OpenAI or Open WebUI for this tab."
                    },
                ),
                KeyedView::new(
                    "key",
                    PasswordBox::new()
                        .automation_name("OpenRouter API key")
                        .password(self.key.as_str())
                        .is_enabled(idle)
                        .password_reveal_mode(PasswordRevealMode::Hidden)
                        .on_password_changed(ctx.callback(move |value| {
                            message(Action::Key(id, Zeroizing::new(value)))
                        })),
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
                        .on_text_changed(
                            ctx.callback(move |value| message(Action::Model(id, value))),
                        ),
                ),
            ]);
            self.catalog_fields(id, ctx, fields);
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
            ]);
        } else {
            if !self.saved_key {
                fields.push(line(
                    "missing-key",
                    "Open Model settings to save an OpenRouter API key.",
                ));
            }
            fields.push(line(
                "model-info",
                format!(
                    "{} · {}",
                    self.prefs.model,
                    if self.prefs.require_zdr {
                        "Zero Data Retention required"
                    } else {
                        "Provider data collection denied"
                    }
                ),
            ));
        }
    }

    fn quoted_chat_label(&self) -> String {
        match &self.web_model {
            Some(active) if !active.current => {
                "Choose a current connection before sharing quoted conversation text.".into()
            }
            Some(active) if active.server.is_openai() => format!(
                "Review quoted conversation text before sharing with {} · {}",
                active.server.provider(),
                active.server.address
            ),
            Some(active) => format!(
                "Review quoted conversation text before sharing with Open WebUI · {}",
                approval_text_preview(&active.server.name, 64)
            ),
            None => "Review quoted conversation text before sharing with OpenRouter".into(),
        }
    }

    fn evidence_label(&self) -> String {
        if let Some(attachment) = self.attachment.as_ref().filter(|_| !self.edit_primary) {
            return match attachment {
                Attachment::Viewport { .. } => {
                    "Pane snapshot · Check visible commands, arguments and prompts for secrets before sending."
                }
                Attachment::Scrollback { .. } => "Scrollback matches · Check these filtered lines for secrets before sending.",
                Attachment::ScrollbackContext { .. } => "Scrollback matches and context · Check nearby lines for secrets before sending.",
                Attachment::Selection { .. } => {
                    "Terminal selection · Review the selected text for secrets before sending."
                }
                Attachment::WebChat { .. } => return self.quoted_chat_label(),
                Attachment::TerminalOutput { .. } => "Review Open Terminal output",
                Attachment::LocalText { .. } => "Review attached diagnostic text before sending",
                Attachment::CommandDifferences { .. } => "Review command differences before sending",
                Attachment::Scratchpad { .. } => "Review scratchpad results before sending",
                Attachment::Saved { .. }
                | Attachment::SyscallPair { .. }
                | Attachment::SyscallSamples { .. }
                | Attachment::LogChange { .. }
                | Attachment::TimelineEvent { .. }
                | Attachment::CpuChange { .. }
                | Attachment::TriageChange { .. }
                | Attachment::PacketRange { .. }
                | Attachment::WatchPoint { .. }
                | Attachment::CpuProfile { .. }
                | Attachment::HealthLog { .. }
                | Attachment::LogEntry { .. }
                | Attachment::RecentReply { .. }
                | Attachment::ManualExample { .. }
                | Attachment::HealthInterval { .. }
                | Attachment::HealthSection { .. }
                | Attachment::Inspection { .. }
                | Attachment::InspectionComparison { .. }
                | Attachment::MemorySample { .. }
                | Attachment::TriageSample { .. } => attachment.label(),
                Attachment::Command(_) => "Explain completed command output",
            }.into();
        }
        match self.task.unwrap_or(Task::Draft) {
            Task::Viewport => "Explain visible terminal output",
            Task::Scratchpad => "SSH scratchpad",
            Task::Explain => "Explain terminal output",
            Task::LocalText => "Review diagnostic text before sending",
            Task::Scrollback => "Review matching scrollback lines for secrets before sharing",
            Task::ScrollbackContext => "Review matches and nearby lines for secrets before sharing",
            Task::ScrollbackBookmarks => {
                "Review bookmark names and lines for secrets before sharing"
            }
            Task::BookmarkRange => "Review text between bookmarks for secrets before sharing",
            Task::WebChat => return self.quoted_chat_label(),
            Task::ManualExample => "Explain a manual example",
            Task::ProcessMemory => "Review process memory",
            Task::ProcessMemoryComparison => "Compare process memory",
            Task::ProcessMemoryHistory => "Review process memory recording",
            Task::ProcessPage => "Review process page",
            Task::ServiceSnapshot => "Review systemd service snapshot",
            Task::ContainerSnapshot => "Review Docker container snapshot",
            Task::ServiceComparison => "Compare systemd service inspections",
            Task::ContainerComparison => "Compare Docker container inspections",
            Task::ProcessStorage => "Review process storage I/O",
            Task::ProcessStorageComparison => "Compare process storage I/O",
            Task::CommandOutput => "Explain completed command output",
            Task::CommandComparison => "Review command output differences",
            Task::SshGroupComparison => "Review SSH group output differences",
            Task::SshRunComparison => "Review SSH run output differences",
            Task::Draft => "Describe the Bash task",
            Task::Triage => "Review Linux performance evidence",
            Task::TriageHosts => "Compare host metrics",
            Task::TriageComparison => "Review Linux performance changes",
            Task::SyscallComparison => "Review syscall comparison evidence",
            Task::SyscallSummary => "Review syscall timings",
            Task::CpuComparison => "Review CPU profile changes",
            Task::CpuProfile => "Review the selected CPU call path",
            Task::PacketComparison => "Review packet capture changes",
            Task::PacketInterval => "Explain selected packet interval",
            Task::LogEntry => "Review the log excerpt for secrets before sharing it",
            Task::LogComparison => "Review SSH log changes",
            Task::LogTimeline => "Review timeline messages for secrets before sharing",
            Task::WatchComparison => "Review SSH Health watch changes",
            Task::HealthInterval => "Review SSH Health interval readings",
            Task::HealthSection => "Review SSH Health section",
        }
        .into()
    }

    fn evidence_fields(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        if let Some(attachment) = &self.attachment {
            let label = match attachment {
                Attachment::WebChat { .. } => "Remove chat excerpt",
                Attachment::LocalText { .. } => "Remove diagnostic text",
                Attachment::CommandDifferences { .. } => "Remove command differences",
                Attachment::Scrollback { .. } => "Remove scrollback matches",
                Attachment::ScrollbackContext { .. } => "Remove scrollback matches and context",
                Attachment::Scratchpad { .. } => "Remove scratchpad results",
                Attachment::Saved { .. } => "Remove saved excerpt",
                Attachment::RecentReply { .. } => "Remove recent reply",
                Attachment::ManualExample { .. } => "Remove manual example",
                Attachment::TriageSample { .. } => "Remove triage sample",
                Attachment::HealthInterval { .. } => "Remove Health interval",
                Attachment::HealthSection { .. } => "Remove Health section",
                Attachment::Inspection { .. } => "Remove Health snapshot",
                Attachment::InspectionComparison { .. } => "Remove Health comparison",
                Attachment::MemorySample { .. } => "Remove memory sample",
                Attachment::HealthLog { .. } => "Remove Health log excerpt",
                Attachment::CpuProfile { .. } => "Remove CPU call path",
                Attachment::SyscallPair { .. } => "Remove syscall evidence pair",
                Attachment::SyscallSamples { .. } => "Remove slow calls",
                Attachment::LogChange { .. } => "Remove log change",
                Attachment::TimelineEvent { .. } => "Remove timeline event",
                Attachment::CpuChange { .. } => "Remove CPU change",
                Attachment::TriageChange { .. } => "Remove triage change",
                Attachment::PacketRange { .. } => "Remove packet interval",
                Attachment::WatchPoint { .. } => "Remove watch readings",
                _ => "Remove attached output",
            };
            let sequence = self.sequence;
            let remove = Button::new()
                .is_enabled(idle && !self.redaction_pending())
                .on_click(ctx.callback(move |_| message(Action::Detach(id, sequence))))
                .content(label);
            let controls = if self.has_initial_quote() && self.task != Some(Task::Scratchpad) {
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(idle && !self.redaction_pending())
                            .on_click(
                                ctx.callback(move |_| message(Action::SwitchExcerpt(id, sequence))),
                            )
                            .content(if self.edit_primary && self.task == Some(Task::LogEntry) {
                                "Edit scratchpad results"
                            } else if self.edit_primary {
                                "Edit excerpt"
                            } else if self.task == Some(Task::Triage) {
                                "Edit triage report"
                            } else if self.task == Some(Task::LogEntry) {
                                "Edit log excerpt"
                            } else if self.task == Some(Task::LocalText) {
                                "Edit original text"
                            } else {
                                "Edit terminal text"
                            }),
                        remove,
                    ))
            } else {
                remove
            };
            fields.push(KeyedView::new("attach", controls));
        } else if let Some((pane, generation)) = self.terminal().filter(|_| self.can_attach()) {
            let setup = self.history_setup_target(id, app);
            let choose = "Choose output from command history";
            let snapshot = if self.linked.is_some() {
                "Attach visible text from the linked pane"
            } else {
                "Attach visible text from the original pane"
            };
            let latest = "Attach latest command output";
            let attach = ctx.callback(move |_| message(Action::Attach(id, pane, generation)));
            let (primary, alternate) = if let Some(prompt) = self.reviewed_prompt.filter(|_| idle) {
                let primary = match app.reviewed_for_analysis(id, self) {
                    Ok((target, entry)) => {
                        let label = "Attach reviewed result";
                        let status = command_history::command_status(&entry);
                        let detail = command_history::timing_label(&entry);
                        Button::new()
                            .automation_name(label)
                            .on_click(
                                ctx.callback(move |_| message(Action::AttachReviewedHere(target))),
                            )
                            .content(
                                TextBlock::new()
                                    .text(format!("{label} · {status}"))
                                    .tooltip_with(title_tools::below(format!(
                                        "Command {} · {detail}",
                                        entry.id
                                    ))),
                            )
                    }
                    Err(reason) => {
                        let reason = if self.prepare_result {
                            format!("Preparing follow-up · {reason}")
                        } else {
                            reason.to_owned()
                        };
                        let dismiss = "Stop tracking this reviewed command";
                        let sequence = self.sequence;
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(4.0)
                            .max_width(430.0)
                            .children((
                                TextBlock::new()
                                    .text(reason)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .text_wrapping(TextWrapping::Wrap),
                                title_tools::button(dismiss)
                                    .grid_column(1)
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::DismissReviewed(id, sequence, prompt))
                                    }))
                                    .content(
                                        FontIcon::new()
                                            .glyph("\u{e711}")
                                            .tooltip_with(title_tools::below(dismiss)),
                                    ),
                            ))
                    }
                };
                (
                    primary,
                    title_tools::button(latest).on_click(attach).content(
                        FontIcon::new()
                            .glyph("\u{e896}")
                            .tooltip_with(title_tools::below(latest)),
                    ),
                )
            } else if let Some(tracking) = self.tracking_controls(id, app, ctx, idle) {
                (
                    tracking,
                    title_tools::button(latest)
                        .is_enabled(idle)
                        .on_click(attach)
                        .content(
                            FontIcon::new()
                                .glyph("\u{e896}")
                                .tooltip_with(title_tools::below(latest)),
                        ),
                )
            } else if let Some(target) = setup {
                (source::setup_button(target, ctx), View::empty())
            } else {
                (
                    Button::new()
                        .is_enabled(idle)
                        .on_click(attach)
                        .content(latest),
                    View::empty(),
                )
            };
            let sequence = self.sequence;
            let turns = self.turns.len();
            let control = StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children((
                    primary,
                    alternate,
                    if setup.is_some() {
                        View::empty()
                    } else {
                        title_tools::button(choose)
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                message(Action::ChooseOutput(id, pane, generation))
                            }))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e81c}")
                                    .tooltip_with(title_tools::below(choose)),
                            )
                    },
                    title_tools::button(snapshot)
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            message(Action::AttachViewport(
                                id, pane, generation, sequence, turns,
                            ))
                        }))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e722}")
                                .tooltip_with(title_tools::below(snapshot)),
                        ),
                ));
            fields.push(KeyedView::new("attach", control));
        }
        if self.editable() {
            let sequence = self.sequence;
            let picker = self.source_picker(id, app, ctx, idle);
            if let Some(picker) = picker {
                fields.push(picker);
            } else {
                fields.push(
                    self.log_trim_heading(id, ctx, idle)
                        .unwrap_or_else(|| line("task", self.evidence_label())),
                );
            }
            if let Some(toggle) = self.command_toggle(id, ctx, idle) {
                fields.push(toggle);
            }
            if let Some(note) = self.triage_input_notice() {
                fields.push(line("triage-input-notice", note));
            }
            fields.push(KeyedView::new(
                format!("evidence-{sequence}"),
                TextBox::new()
                    .automation_name(
                        if !self.edit_primary
                            && matches!(self.attachment, Some(Attachment::Scratchpad { .. }))
                        {
                            "Scratchpad results"
                        } else if self.is_direct() {
                            "OpenAI request preview"
                        } else if self.web_model.is_some() {
                            "Open WebUI request preview"
                        } else {
                            "OpenRouter request preview"
                        },
                    )
                    .height(170.0)
                    .accepts_return(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .is_enabled(idle)
                    .text(self.draft_text())
                    .on_text_changed(
                        ctx.callback(move |text| message(Action::Edit(id, sequence, text))),
                    ),
            ));
        }
    }

    fn expander(&self, id: TabId, section: Section, ctx: &ViewContext<TerminalApp>) -> Expander {
        let sequence = self.sequence;
        Expander::new()
            .is_expanded(self.expanded.contains(&section))
            .on_is_expanded_changed(
                ctx.callback(move |open| message(Action::Expand(id, sequence, section, open))),
            )
    }

    fn answer_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let ssh = app.suggestion_source(self.suggestion_pane()).is_some();
        let checks = self.scratchpad.triage.is_some() || ssh;
        let button = panel_button(id, ctx);
        let can_save = idle && app.export.pending.is_none();
        let task = self.task.unwrap_or(Task::Draft);
        if let Some(turn) = self.turns.last() {
            let Turn {
                reply, question, ..
            } = turn;
            fields.push(KeyedView::new(
                "original",
                self.expander(id, Section::Input, ctx)
                    .automation_name("Original input")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .slots([
                        SlotView::new(
                            ExpanderSlot::Header,
                            TextBlock::new().text("Original input"),
                        ),
                        SlotView::new(
                            ExpanderSlot::Content,
                            ScrollViewer::new()
                                .max_height(200.0)
                                .content(selectable_text(
                                    &w11term::diagnostic_text::approval_multiline_text(
                                        &self.evidence.replace('\r', "\n"),
                                    ),
                                    "",
                                )),
                        ),
                    ]),
            ));
            if self.turns.len() > 1 {
                let sequence = self.sequence;
                let earlier =
                    self.turns[..self.turns.len() - 1]
                        .iter()
                        .enumerate()
                        .map(|(i, turn)| {
                            let keep = i + 1;
                            let answer = turn.answer(id, ctx, ssh, checks, self.reply_jump(i));
                            KeyedView::new(
                                i,
                                StackPanel::new().spacing(6.0).children((
                                    question_text(if turn.question.is_empty() {
                                        task.purpose()
                                    } else {
                                        &turn.question
                                    }),
                                    turn.attachment_view(self.expander(
                                        id,
                                        Section::Attachment(i),
                                        ctx,
                                    )),
                                    Grid::new().element_ref(&answer.outline.earlier).children((
                                        StackPanel::new().spacing(6.0).children((
                                            Grid::new()
                                                .columns([GridLength::STAR, GridLength::Auto])
                                                .children((
                                                    history_heading(&turn.reply, keep),
                                                    Border::new().grid_column(1).content(
                                                        reply_export::Target::turn(i, answer)
                                                            .button(id, can_save, ctx),
                                                    ),
                                                )),
                                            answer.view.clone(),
                                        )),
                                    )),
                                    billing::usage_view(&turn.reply),
                                    Button::new()
                                        .style(ButtonStyle::Subtle)
                                        .is_enabled(idle)
                                        .automation_name(format!("Branch from reply {keep}"))
                                        .on_click(ctx.callback(move |_| {
                                            message(Action::Branch(id, sequence, keep))
                                        }))
                                        .content("Branch from here"),
                                )),
                            )
                        });
                fields.push(KeyedView::new(
                    "prior",
                    self.expander(id, Section::Earlier, ctx)
                        .automation_name("Earlier replies")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .slots([
                            SlotView::new(
                                ExpanderSlot::Header,
                                TextBlock::new().text("Earlier replies"),
                            ),
                            SlotView::new(
                                ExpanderSlot::Content,
                                StackPanel::new().spacing(10.0).keyed_children(earlier),
                            ),
                        ]),
                ));
            }
            if !question.is_empty() {
                fields.push(KeyedView::new(
                    "asked",
                    selectable_text(&display_safe(question), ""),
                ));
            }
            if turn.attachment.is_some() {
                fields.push(KeyedView::new(
                    "attached",
                    turn.attachment_view(self.expander(
                        id,
                        Section::Attachment(self.turns.len() - 1),
                        ctx,
                    )),
                ));
            }

            let index = self.turns.len() - 1;
            let response = turn.answer(id, ctx, ssh, checks, self.reply_jump(index));
            let save = reply_export::Target::turn(index, response).button(id, can_save, ctx);
            fields.push(KeyedView::new(
                "reply-model",
                self.reply_heading(id, ctx, reply, idle, save),
            ));
            if reply.truncated {
                fields.push(line(
                    "truncated",
                    "The model reached its reply limit. Commands may be incomplete. Review a continuation or ask your own follow-up.",
                ));
            }
            fields.push(KeyedView::new(
                "reply",
                Border::new()
                    .automation_id("openrouter-response")
                    .padding(Thickness::uniform(14.0))
                    .background(Color::rgb(35, 37, 41))
                    .content(response.view.clone()),
            ));
            fields.push(KeyedView::new("usage", billing::usage_view(reply)));
            if let Some(total) = billing::conversation(&self.turns) {
                fields.push(line("path-cost", total));
            }
            fields.push(KeyedView::new(
                "copy",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button("Copy response", idle, Action::Copy),
                        button("Save analysis…", idle, |id| {
                            Action::Library(id, library::Action::Name)
                        }),
                        button("Edit evidence and start over", idle, Action::Restart),
                    )),
            ));
        }
    }

    fn question_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        app: &TerminalApp,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        let button = panel_button(id, ctx);
        let suggested = self.suggested_question(self.turns.last());
        if self.has_question() {
            let sequence = self.sequence;
            let label = if self.turns.is_empty() {
                "Question or context (optional)"
            } else {
                "Ask a follow-up"
            };
            let count = self.turns.len();
            fields.push(KeyedView::new(
                "question-label",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .children((
                        TextBlock::new()
                            .text(label)
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap),
                        self.custom_check_button(id, ctx, app, idle),
                        title_tools::button("Reuse a question")
                            .grid_column(2)
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                message(Action::Library(
                                    id,
                                    library::Action::OpenQuestions(sequence, count),
                                ))
                            }))
                            .content(
                                FontIcon::new()
                                    .glyph("\u{e81c}")
                                    .tooltip_with(title_tools::below("Reuse a question")),
                            ),
                    )),
            ));
            fields.push(KeyedView::new(
                "question",
                TextBox::new()
                    .automation_name(label)
                    .element_ref(&self.anchors.question)
                    .placeholder_text(if let Some(question) = suggested {
                        question.text
                    } else if self.turns.is_empty() {
                        "What should the model focus on?"
                    } else {
                        "Ask about this answer or add more detail"
                    })
                    .accepts_return(true)
                    .text_wrapping(TextWrapping::Wrap)
                    .min_height(64.0)
                    .max_height(140.0)
                    .text(&self.question)
                    .is_enabled(idle)
                    .on_text_changed(
                        ctx.callback(move |text| message(Action::Question(id, sequence, text))),
                    ),
            ));
        }
        let usage = self.context_usage();
        let warning = usage.warning();
        if !self.turns.is_empty() || warning.is_some() {
            fields.push(line("scope", usage.caption()));
        }
        if let Some(reason) = &warning {
            if let Some(limit) = usage.fitting_limit() {
                let sequence = self.sequence;
                fields.push(KeyedView::new(
                    "context-fit",
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(8.0)
                        .children((
                            TextBlock::new()
                                .text(reason)
                                .text_wrapping(TextWrapping::Wrap)
                                .vertical_alignment(VerticalAlignment::Center),
                            Button::new()
                                .grid_column(1)
                                .is_enabled(idle && !self.redaction_pending())
                                .on_click(ctx.callback(move |_| message(Action::FitInput(id, sequence, limit))))
                                .content(format!("Use {}", limit.label()))
                                .tooltip_with(title_tools::below("Raise the limit for this analysis to fit the current draft. Check the refreshed preview before sending.")),
                        )),
                ));
            } else {
                fields.push(line("context-warning", reason.clone()));
            }
        }
        let pending = self.redaction_pending();
        let sequence = self.sequence;
        let can_review = idle
            && !self.waiting_for_checks()
            && (!self.has_initial_quote()
                || (!self.evidence.trim().is_empty()
                    && self
                        .attachment
                        .as_deref()
                        .is_some_and(|text| !text.trim().is_empty())))
            && !pending
            && warning.is_none()
            && !self.direct.editing()
            && self
                .web_model
                .as_ref()
                .is_none_or(|m| m.current && !m.model.trim().is_empty());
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
                    if let Some(question) = suggested {
                        let sequence = self.sequence;
                        let turns = self.turns.len();
                        Button::new()
                            .is_enabled(can_review)
                            .on_click(ctx.callback(move |_| {
                                message(Action::ReviewSuggested(id, sequence, turns, question))
                            }))
                            .content(question.label)
                    } else {
                        button(
                            if self.turns.is_empty() && self.is_direct() {
                                "Review OpenAI request"
                            } else if self.turns.is_empty() && self.web_model.is_some() {
                                "Review Open WebUI request"
                            } else if self.turns.is_empty() {
                                "Review OpenRouter request"
                            } else {
                                "Review follow-up"
                            },
                            can_review
                                && !self.draft_text().trim().is_empty()
                                && (self.turns.is_empty() || !self.question.trim().is_empty()),
                            Action::Review,
                        )
                    },
                    if self.editable() || self.redaction.is_some() || !self.question.is_empty() {
                        Button::new()
                            .is_enabled(idle)
                            .on_click(ctx.callback(move |_| {
                                message(Action::Redact(id, sequence, redaction::Edit::Toggle))
                            }))
                            .content(redact)
                    } else {
                        View::empty()
                    },
                    self.choose_replies_button(id, ctx, idle && !pending),
                )),
        ));
    }

    fn review_fields(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
        fields: &mut Vec<KeyedView>,
    ) {
        if let Some(review) = &self.review {
            let bytes = review.message_bytes();
            fields.extend([
                line(
                    "destination",
                    format!("Destination {}", review.request_destination()),
                ),
                line("review-model", format!("Model {}", review.model())),
                line(
                    "review-reply-limit",
                    format!(
                        "Reply limit · {} including any reasoning tokens",
                        review.reply_limit().label()
                    ),
                ),
            ]);
            if let Some(description) = self.reviewed_model_description(review) {
                fields.push(line("review-catalog", description));
            }
            if let Some(preview) = self.output_preview(review) {
                fields.push(line("review-output-cost", preview));
            }
            fields.extend([
                line(
                    "review-privacy",
                    if review.web_server().is_some_and(|s| s.is_openai()) {
                        "Direct API request · The destination controls retention. OpenRouter routing and privacy settings do not apply."
                    } else if review.web_server().is_some() {
                        "Open WebUI · The server controls routing, filters and retention. OpenRouter privacy settings do not apply."
                    } else if review.require_zdr() {
                        "Zero Data Retention required · Provider data collection denied"
                    } else {
                        "Provider data collection denied"
                    },
                ),
                line(
                    "review-bytes",
                    format!(
                        "{} bytes of message text · {} context · {} instructions",
                        bytes.total(), bytes.context(), bytes.instructions
                    ),
                ),
                line(
                    "review-context-bytes",
                    format!(
                        "{} original input · {} questions and attachments · {} previous replies",
                        bytes.input, bytes.questions, bytes.replies
                    ),
                ),
                KeyedView::new(
                    "instructions",
                    self.expander(id, Section::Instructions, ctx)
                        .automation_name("Instructions to the model")
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .slots([
                            SlotView::new(
                                ExpanderSlot::Header,
                                TextBlock::new().text("Instructions to the model"),
                            ),
                            SlotView::new(
                                ExpanderSlot::Content,
                                TextBlock::new()
                                    .text(review.instructions())
                                    .text_wrapping(TextWrapping::Wrap)
                                    .is_text_selection_enabled(true),
                            ),
                        ]),
                ),
                line("reviewed-input-heading", "Reviewed input"),
                KeyedView::new(
                    "reviewed-input",
                    ScrollViewer::new().max_height(170.0).content(
                        selectable_text(review.preview(), "openrouter-reviewed-input"),
                    ),
                ),
            ]);
            let context = review.conversation_preview();
            if !context.is_empty() {
                fields.push(line(
                    "context-heading",
                    if self.has_initial_quote() {
                        "Excerpt and question included in this request"
                    } else {
                        "Questions and replies included in this request"
                    },
                ));
                fields.push(KeyedView::new(
                    "context",
                    ScrollViewer::new()
                        .max_height(200.0)
                        .content(selectable_text(&context, "")),
                ));
            }
            fields.extend(self.addresses.view(id, ctx, review, idle));
            if let Some(notice) = self.reminder_text(review) {
                fields.push(line("review-budget", notice));
            }
            let send_label = if review.web_server().is_some_and(|s| !s.is_openai()) {
                "Send to Open WebUI"
            } else {
                "Send reviewed request"
            };
            let send = if let Some(panel) = &self.opinion {
                panel.send_button(id, ctx, idle && self.can_submit(), send_label)
            } else {
                let ticket = review.ticket();
                Button::new()
                    .is_enabled(idle && self.can_submit())
                    .on_click(ctx.callback(move |_| message(Action::Send(id, ticket.clone()))))
                    .content(send_label)
            };
            let ticket = review.ticket();
            let choices = openrouter::StreamIdleTimeout::CHOICES;
            fields.push(KeyedView::new(
                "send",
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR])
                    .column_spacing(10.0)
                    .children((
                        send,
                        ComboBox::new()
                            .grid_column(1)
                            .automation_name("Idle timeout for this request")
                            .items_source(choices.map(|idle| format!("Idle timeout · {}", idle.label())))
                            .selected_index(choices.iter().position(|&choice| choice == review.idle_timeout()))
                            .is_enabled(idle)
                            .on_selection_changed(ctx.callback(move |index| {
                                message(Action::IdleTimeout(id, ticket.clone(), index))
                            }))
                            .tooltip_with(title_tools::below(
                                "How long to wait for the first response or more data. Applies only to this request. The overall limit is 30 minutes.",
                            )),
                    )),
            ));
        }
    }

    fn heading(&self, id: TabId, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let heading = TextBlock::new()
            .text(self.assistance_title())
            .font_size(22.0)
            .vertical_alignment(VerticalAlignment::Center);
        let with_source = |heading: TextBlock, source: View| {
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(10.0)
                .children((heading, source))
        };
        if let Some(button) = self.reader_button(id, ctx) {
            return with_source(heading, button);
        }
        let link = self.link_heading(id, app, ctx);
        if let Some(restore) = self
            .reviewed_interval(id, app)
            .map(|target| target.restore_button(ctx))
            .or_else(|| self.triage_table_button(id, app, ctx))
        {
            return Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((heading, link.unwrap_or_else(View::empty), restore));
        }
        if (self.task == Some(Task::Triage) && link.is_none() || self.triage_changes.is_some())
            && self.conversation_visible()
        {
            let linked = app
                .triage
                .report_source()
                .is_some_and(|report| self.linked_report(report))
                || self.linked_pair(app).is_some();
            if linked && app.triage.open {
                return match link {
                    Some(control) => with_source(heading, control),
                    None => heading.into(),
                };
            }
            let source: View = if linked {
                let sequence = self.sequence;
                let turns = self.turns.len();
                Button::new()
                    .grid_column(2)
                    .style(ButtonStyle::Subtle)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .automation_name("Show source report")
                    .on_click(
                        ctx.callback(move |_| message(Action::ShowReport(id, sequence, turns))),
                    )
                    .content("Show source report")
            } else {
                TextBlock::new()
                    .grid_column(2)
                    .horizontal_alignment(HorizontalAlignment::Right)
                    .vertical_alignment(VerticalAlignment::Center)
                    .text("Source report unavailable")
                    .text_trimming(TextTrimming::CharacterEllipsis)
                    .into()
            };
            return Grid::new()
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .column_spacing(6.0)
                .children((heading, link.unwrap_or_else(View::empty), source));
        }
        if let Some(control) = link {
            return with_source(heading, control);
        }
        let Some((pane, generation)) = self.pane.filter(|_| self.pending.is_none()) else {
            return heading.into();
        };
        let link = app
            .analysis_source(pane, generation)
            .and_then(|(origin, _)| self.source_target(id, origin))
            .and_then(|target| {
                let tab = app.tabs.get(app.tab_for_pane(pane)?)?;
                let label = pane_text::pane_label(pane, tab.profile_name().unwrap_or(&tab.label));
                Some((target, label))
            });
        let source: View = if let Some((target, label)) = link {
            let name = format!("Go to source pane {pane}");
            Button::new()
                .grid_column(1)
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Right)
                .automation_name(name)
                .on_click(ctx.callback(move |_| message(Action::GoToPane(target))))
                .content(
                    Grid::new()
                        .columns([GridLength::Auto, GridLength::STAR])
                        .column_spacing(6.0)
                        .children((
                            FontIcon::new().glyph("\u{e8a7}"),
                            TextBlock::new()
                                .grid_column(1)
                                .text(label.clone())
                                .text_trimming(TextTrimming::CharacterEllipsis)
                                .tooltip_with(title_tools::below(format!("Go to {label}"))),
                        )),
                )
        } else {
            TextBlock::new()
                .grid_column(1)
                .horizontal_alignment(HorizontalAlignment::Right)
                .vertical_alignment(VerticalAlignment::Center)
                .text(format!("Pane {pane} · Source unavailable"))
                .text_trimming(TextTrimming::CharacterEllipsis)
                .into()
        };
        with_source(heading, source)
    }

    pub(super) fn view(
        &self,
        id: TabId,
        ctx: &mut ViewContext<TerminalApp>,
        app: &TerminalApp,
    ) -> View {
        if let Some(panel) = &self.find {
            return panel.view(self, id, ctx, app.keyboard.find_tag());
        }
        if let Some(picker) = &self.link_picker {
            return picker.view(id, app, ctx);
        }
        if let Some(panel) = &self.recent_panel {
            return panel.view(self, id, ctx);
        }
        if let Some(picker) = &self.picker {
            return picker.view(self, id, ctx);
        }
        if let Some(draft) = &self.suggestion {
            return draft.view(id, ctx, app);
        }
        if let Some(panel) = &self.terminal_output {
            return panel.view(
                id,
                self,
                ctx,
                app.keyboard.find_tag(),
                app.export.pending.is_none(),
            );
        }
        if let Some(web) = &self.web {
            return web.view(id, self, ctx);
        }
        if !matches!(self.library, library::Panel::Closed) {
            return self.library_view(id, ctx);
        }
        if self.requires_provider_choice() {
            return self.choose_provider_view(id, ctx);
        }
        let idle = self.pending.is_none() && self.loaded && !self.scratchpad.busy();
        self.scratchpad.focus_finder(ctx);
        if self.needs_provider {
            return self.local_checks_view(id, ctx, app, idle);
        }
        if let Some((ticket, preview)) = self.stream_preview() {
            return preview.view(self, id, ticket, ctx, app);
        }
        self.reveal_reply_match(ctx);
        let button = panel_button(id, ctx);
        if let Some(panel) = &self.opinion {
            return panel.view(self, id, ctx);
        }
        let mut fields = vec![
            KeyedView::new(
                "heading",
                if self.turns.is_empty() {
                    self.heading(id, app, ctx)
                } else {
                    Grid::new()
                        .element_ref(&self.anchors.top)
                        .height(1.0)
                        .into()
                },
            ),
            KeyedView::new(
                "controls",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        button(
                            if self.show_settings {
                                "Hide model settings"
                            } else {
                                "Model settings"
                            },
                            idle,
                            Action::Settings,
                        ),
                        button(
                            "Recent analyses",
                            idle && !self.recent.is_empty(),
                            Action::History,
                        ),
                        button("Saved analyses", idle, |id| {
                            Action::Library(id, library::Action::Browse)
                        }),
                        self.diagnostic_text_button(id, ctx),
                    )),
            ),
        ];
        self.recovery_controls(id, ctx, &mut fields);
        let task = self.task.unwrap_or(Task::Draft);
        if self.conversation_visible()
            && let Some(chat) = &self.created_chat
        {
            fields.push(library::handoff(&chat.link, id, ctx));
        }
        self.settings_fields(id, ctx, idle, &mut fields);
        if self.show_settings && self.loaded && !self.direct.editing() {
            fields.push(self.startup_control(id, ctx, idle));
            self.billing.fields(id, ctx, idle, &mut fields);
        }
        if self.waiting_for_checks() {
            fields.push(line("purpose", "Checks stay local. Choose Include scratchpad results to prepare a model request. No pane text was captured."));
        } else {
            fields.push(line("purpose", task.purpose()));
        }
        fields.extend(self.process_key_field(id, app, ctx));
        self.answer_fields(id, ctx, app, idle, &mut fields);
        self.citation_fields(id, app, ctx, &mut fields);
        self.syscall_alias_fields(id, app, ctx, &mut fields);
        fields.push(KeyedView::new(
            "input-limit",
            self.analysis_limits(id, ctx, idle),
        ));
        self.scratchpad_fields(id, ctx, app, idle, &mut fields);
        self.evidence_fields(id, app, ctx, idle, &mut fields);
        fields.extend(app.packet_attachment_button(ctx));
        fields.extend(app.memory_attachment_button(ctx));
        if let Some(target) = app.watch_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.triage_change_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.cpu_change_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.log_change_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.timeline_event_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.interval_attachment_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.cpu_attachment_target() {
            fields.push(target.button(ctx));
        }
        if let Some(target) = app.log_attachment_target() {
            fields.push(target.button(ctx));
        }
        self.question_fields(id, ctx, app, idle, &mut fields);
        if let Some(editor) = &self.redaction {
            fields.push(editor.view(id, self, ctx, idle, self.relative_log_time(id, app)));
        }
        if let Some(source) = self.source_tab {
            let label = match self.task {
                Some(Task::SyscallComparison | Task::SyscallSummary) => "Back to syscall viewer",
                Some(Task::CommandComparison) => "Back to command differences",
                Some(Task::SshGroupComparison) => "Back to SSH group differences",
                Some(Task::SshRunComparison) => "Back to SSH run differences",
                Some(Task::Scratchpad)
                    if matches!(
                        app.tabs.get(source).map(|tab| &tab.page),
                        Some(Page::Terminal(_))
                    ) =>
                {
                    "Back to SSH pane"
                }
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
        if self.redaction.is_some()
            || [self.draft_text(), &self.question]
                .iter()
                .any(|text| text.contains("[redacted]") || text.contains("ip-"))
        {
            fields.push(line("redaction-note","[redacted] hides text. IP aliases apply within one edit. The model receives this explanation. Check all fields for secrets."));
        }
        self.review_fields(id, ctx, idle, &mut fields);
        if !self.scratchpad.busy()
            && self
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
        let body = ScrollViewer::new().content(
            StackPanel::new()
                .spacing(8.0)
                .margin(12.0)
                .max_width(900.0)
                .keyed_children(fields),
        );
        // Find can open history before the newest outline has been built.
        self.schedule_earlier_jump(id, ctx);
        let body = self.with_outline(id, app, ctx, body, idle);
        if self.loaded {
            self.scratchpad.with_bar(id, ctx, body, self, app)
        } else {
            body
        }
    }
}

fn panel_button<'a>(
    id: TabId,
    ctx: &'a ViewContext<TerminalApp>,
) -> impl Fn(&str, bool, fn(TabId) -> Action) -> View + Copy + 'a {
    move |label: &str, enabled, action: fn(TabId) -> Action| {
        Button::new()
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| message(action(id))))
            .content(label)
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

// Read-only answers never expose clipboard or SSH actions from a live turn.
fn read_only_answer(answer: &str) -> View {
    let text = display_safe(answer);
    file_drawer::markdown::Document::response(&text, &mut |_, _| None)
        .unwrap_or_else(|| selectable_text(&text, ""))
}

fn line(key: &str, text: impl Into<String>) -> KeyedView {
    KeyedView::new(
        key,
        TextBlock::new()
            .text(text.into())
            .text_wrapping(TextWrapping::Wrap),
    )
}

fn literal_search(needle: &str) -> Result<regex::Regex, &'static str> {
    if needle.len() > 1024 {
        return Err("Limit the search phrase to 1 KiB");
    }
    regex::RegexBuilder::new(&regex::escape(needle))
        .case_insensitive(true)
        .build()
        .map_err(|_| "Use a shorter search phrase")
}

fn match_preview(text: &str, start: usize) -> String {
    let line = text[..start]
        .rsplit(['\r', '\n'])
        .next()
        .unwrap_or_default();
    let offset = line.char_indices().rev().nth(23).map_or(0, |(i, _)| i);
    let prefix = &line[offset..];
    let rest = text[start..].split(['\r', '\n']).next().unwrap_or_default();
    let ellipsis = if offset == 0 { "" } else { "…" };
    // Reserve space for the match even if every prefix character needs escaping.
    format!(
        "{ellipsis}{}{}",
        approval_text_preview(prefix, 36),
        approval_text_preview(rest, 100)
    )
}

pub(super) fn clip(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes.min(text.len()))]
}

pub(super) fn display_safe(text: &str) -> String {
    w11term::diagnostic_text::approval_reply_text(text)
}

#[cfg(test)]
mod conversation_tests {
    use super::*;

    #[test]
    fn opening_saved_analyses_dismisses_the_importer_and_keeps_the_draft() {
        let mut page = PageState::default();
        page.loaded = true;
        page.set_settings_visible(true);
        page.question.push_str("Why did the build fail?");
        page.open_terminal_output();
        assert!(!page.conversation_visible() && page.terminal_output.is_some());
        page.dismiss_analysis_panels();
        assert!(page.terminal_output.is_none() && page.conversation_visible());
        assert_eq!(page.question, "Why did the build fail?");
    }

    #[test]
    fn closing_settings_forgets_an_unsaved_key() {
        let mut page = PageState::default();
        page.set_settings_visible(true);
        page.key.push_str("test-value");
        page.set_settings_visible(false);
        page.set_settings_visible(true);
        assert!(page.key.is_empty());
    }

    #[test]
    fn model_text_and_copies_reveal_invisible_characters_without_reescaping() {
        let plain = "雪 🙂\r\n\tC:\\example\\file\n";
        assert_eq!(display_safe(plain), plain);
        for c in [
            '\0',
            '\u{1b}',
            '\u{ad}',
            '\u{200b}',
            '\u{2028}',
            '\u{2029}',
            '\u{202e}',
            '\u{2060}',
            '\u{fe0f}',
            '\u{e0000}',
            '\u{e0061}',
            '\u{e007f}',
        ] {
            let shown = display_safe(&format!("before{c}after"));
            assert_eq!(shown, format!("before{}after", c.escape_default()));
            assert_eq!(display_safe(&shown), shown);
        }
    }

    #[test]
    fn continuation_only_fills_a_blank_follow_up_on_the_same_cut_off_turn() {
        let mut page = PageState::default();
        page.turns.push(Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "part one".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        assert!(!page.draft_suggested(0, 1, context::CONTINUATION));
        page.turns[0].reply.truncated = true;
        assert!(!page.draft_suggested(1, 1, context::CONTINUATION));
        assert!(!page.draft_suggested(0, 2, context::CONTINUATION));
        page.question.push_str("my question");
        assert!(!page.draft_suggested(0, 1, context::CONTINUATION));
        assert_eq!(page.question, "my question");
        page.question.clear();
        page.attachment = Some(Attachment::Command("my result".into()));
        assert!(!page.draft_suggested(0, 1, context::CONTINUATION));
        assert_eq!(page.attachment.as_deref(), Some("my result"));
        page.detach();
        assert!(page.draft_suggested(0, 1, context::CONTINUATION));
        assert!(page.question.contains("repeat it in full"));
        assert!(!page.draft_suggested(0, 1, context::CONTINUATION));
    }

    #[test]
    fn a_frozen_snapshot_keeps_the_draft_and_ignores_stale_capture_results() {
        let mut page = PageState::default();
        page.evidence = "the initial evidence".into();
        page.question = "what changed?".into();
        let (ticket, _) = page.begin("capturing", false);
        page.finish(
            Arc::new(()),
            Ok(Outcome::Captured(Ok(Attachment::Selection {
                selection: "stale".into(),
            }))),
        );
        assert!(page.attachment.is_none() && page.pending.is_some());
        page.finish(
            ticket,
            Ok(Outcome::Captured(Ok(Attachment::Viewport {
                viewport: format!(
                    "new\r\n\u{202e}{}",
                    "雪".repeat(openrouter::HARD_INPUT / 3 + 1)
                ),
            }))),
        );
        assert!(page.draft_text().starts_with("new\r\\u{202e}雪"));
        assert!(page.draft_text().len() <= openrouter::HARD_INPUT);
        assert!(page.status.as_ref().unwrap().contains("1024 KiB"));
        assert!(page.command.is_none());
        page.detach();
        assert_eq!(page.draft_text(), "the initial evidence");
        assert_eq!(page.question, "what changed?");
    }

    #[test]
    fn source_link_survives_unsent_edits_but_not_a_new_session_or_replaced_draft() {
        let origin = clipboard_paste::Origin {
            pane: 5,
            connection: 7,
            group: 9,
        };
        let mut page = PageState::default();
        page.pane = Some((5, 7));
        let target = page.source_target(10, origin).unwrap();
        assert!(page.conversation_target(10, origin).is_none());
        page.question = "unsent".into();
        page.attachment = Some(Attachment::Viewport {
            viewport: "text".into(),
        });
        assert_eq!(page.source_target(10, origin), Some(target));
        assert!(
            page.source_target(
                10,
                clipboard_paste::Origin {
                    connection: 8,
                    ..origin
                }
            )
            .is_none()
        );
        assert!(
            page.source_target(10, clipboard_paste::Origin { pane: 6, ..origin })
                .is_none()
        );
        assert_ne!(
            page.source_target(
                10,
                clipboard_paste::Origin {
                    group: 11,
                    ..origin
                }
            ),
            Some(target)
        );
        page.archive();
        assert!(page.recent.is_empty());
        assert_ne!(page.source_target(10, origin), Some(target));
        page.pane = None;
        assert!(page.source_target(10, origin).is_none());
    }

    #[test]
    fn follow_up_respects_the_connection_conversation_and_pending_attachment() {
        let origin = clipboard_paste::Origin {
            pane: 10,
            connection: 20,
            group: 3,
        };
        let mut page = PageState::default();
        page.pane = Some((10, 20));
        let offer = |p: &PageState| p.follow_up_target(1, (origin, 44));
        assert!(offer(&page).is_none());
        let turn = || Turn {
            output: None,
            question: String::new(),
            attachment: None,
            reply: Reply {
                text: "reply".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        };
        page.turns.push(turn());
        let original = offer(&page).unwrap();
        assert_ne!(page.follow_up_target(1, (origin, 45)), Some(original));
        for changed in [
            clipboard_paste::Origin { pane: 11, ..origin },
            clipboard_paste::Origin {
                connection: 21,
                ..origin
            },
        ] {
            assert!(page.follow_up_target(1, (changed, 44)).is_none());
        }
        page.attachment = Some(Attachment::Command("unsent output".into()));
        assert!(offer(&page).is_none());
        page.detach();
        page.turns.push(turn());
        assert_ne!(offer(&page), Some(original));
        page.branch(0, 1);
        assert_ne!(offer(&page), Some(original));
        let _ = page.begin("busy", false);
        assert!(offer(&page).is_none());
    }

    #[test]
    fn branching_preserves_the_full_path_and_rejects_stale_or_ambiguous_actions() {
        let mut page = PageState::default();
        page.question.push_str("new angle");
        page.pane = Some((10, 20));
        for i in 1..=3 {
            page.turns.push(Turn {
                output: None,
                question: format!("question {i}"),
                attachment: Some(Attachment::Command(format!("result {i}"))),
                reply: Reply {
                    text: format!("answer {i}"),
                    model: None,
                    truncated: false,
                    usage: None,
                },
                formatted: Default::default(),
            });
        }
        page.attachment = Some(Attachment::Command("in progress".into()));
        page.branch(0, 2);
        assert_eq!(page.attachment.as_deref(), Some("in progress"));
        page.detach();
        page.branch(0, 0);
        page.branch(0, 3);
        assert!(page.recent.is_empty());
        page.branch(0, 2);
        page.branch(0, 1);
        assert_eq!(page.question, "new angle");
        assert_eq!(page.turns.len(), 2);
        assert_eq!(page.turns[1].attachment.as_deref(), Some("result 2"));
        assert_eq!(page.recent.len(), 1);
        assert_eq!(page.recent[0].turns[2].reply.text, "answer 3");
        assert_eq!(page.pane, Some((10, 20)));
        assert_eq!(page.recent[0].pane, page.pane);
    }
}

#[cfg(test)]
mod model_picker_tests {
    use super::*;

    fn model(id: &str) -> Model {
        Model {
            id: id.into(),
            name: "Fixture".into(),
            facts: Default::default(),
        }
    }

    #[test]
    fn model_search_matches_abbreviated_names_and_ids_and_ignores_stale_positions() {
        let mut picker = ModelPicker::from_catalog(vec![
            model("alpha/base"),
            Model {
                id: "beta/large".into(),
                name: "Nightly Build".into(),
                facts: Default::default(),
            },
            Model {
                id: "beta/small".into(),
                name: "Nightly Build".into(),
                facts: Default::default(),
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
        let picker = ModelPicker::from_catalog(vec![model("alpha/first"), model("beta/second")]);
        let previous = ModelPicker::from_catalog(vec![model("older/removed")]);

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
