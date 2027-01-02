use super::*;
use regex::{Regex, RegexBuilder};
use std::{borrow::Cow, cmp::Reverse, collections::HashMap, ops::Range, sync::Weak};
use w11term::command_timing::RunBaseline;
use w11term::control::CommandStatus;
use w11term::events::CommandLink;
use w11term::saved_commands::{Entry, valid_command_text};
use w11term::terminal::Snapshot;
use wezterm_term::CompletedCommand;

mod assistance;
pub(super) use assistance::{Excerpt, comparison as comparison_excerpt, group_comparison_excerpt};
mod browser;
mod compare;
mod completion;
pub(super) use completion::CompletionWatch;
pub(super) mod filters;
mod markdown;
pub(super) use markdown::block as markdown_block;
mod matching_lines;
pub(super) mod navigation;
pub(super) mod pages;
mod runs;
pub(super) use runs::running_baseline_label;
mod setup;
mod visible;
pub use compare::Request as CompareRequest;
pub use visible::{ReferenceAction, RunComparison};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputCapture {
    pub(super) pane: u64,
    pub(super) link: CommandLink,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ReferenceFile {
    Comparison,
    Text,
}

pub(super) struct HistoryPage {
    pane: u64,
    directory_visit: Option<(CommandLink, Weak<()>)>,
    setup_menu: std::cell::OnceCell<Menu>,
    setup_review: Option<setup::Review>,
    setup_return: Option<openrouter_assistance::ConversationTarget>,
    selected: Option<(u64, u64)>, // Connection generation and command id.
    search: HistorySearch,
    show_search_help: bool,
    output_hit: Option<(CommandLink, Box<OutputHit>)>,
    output_page: Option<usize>,
    browser: Option<Box<browser::Browser>>,
    stepping: Option<navigation::Step>,
    window_search: Option<Box<pane_picker::WindowHistoryReturn>>,
    alert_return: Option<Box<attention::HistoryReturn>>,
    status: CommandStatus,
    order: HistoryOrder,
    feedback: String,
    save: Option<SaveDraft>,
    showing: Option<Arc<()>>,
    comparison: Option<compare::Panel>,
    runs: Option<Arc<CommandLink>>,
}

impl HistoryPage {
    fn owns_directory_visit(&self, pane: u64, visit: &Arc<()>) -> Option<CommandLink> {
        let (link, owner) = self.directory_visit.as_ref()?;
        (owner.ptr_eq(&Arc::downgrade(visit))
            && self.shows_command(pane, *link)
            && self.setup_review.is_none()
            && self.save.is_none())
        .then_some(*link)
    }

    pub(super) fn back_message(&self, source_open: impl FnOnce(u64) -> bool) -> Option<Message> {
        if self.save.is_some() {
            return None;
        }
        let request = if let Some(review) = &self.setup_review {
            review.back()
        } else if let Some(panel) = &self.comparison {
            HistoryAction::Compare(CompareRequest::Back(panel.request.clone()))
        } else if let Some(runs) = &self.runs {
            HistoryAction::Compare(CompareRequest::CloseRuns(runs.clone()))
        } else if let Some(browser) = &self.browser {
            browser.back()
        } else if self.window_search.is_some() {
            HistoryAction::ReturnToWindowSearch
        } else if self
            .alert_return
            .as_deref()
            .is_some_and(attention::HistoryReturn::available)
        {
            HistoryAction::ReturnToAlerts
        } else if let Some(target) = self.setup_return {
            HistoryAction::ReturnToAnalysis(target)
        } else if source_open(self.pane) {
            HistoryAction::Return
        } else {
            return None;
        };
        Some(Message::History(Action::InPane(self.pane, request)))
    }

    pub(super) fn shows_command(&self, pane: u64, link: CommandLink) -> bool {
        self.pane == pane
            && self.selected == Some((link.generation, link.id))
            && self.comparison.is_none()
            && self.runs.is_none()
    }
}

#[derive(Clone, PartialEq)]
enum MenuKind {
    Logs,
    Shell,
    MatchingLines(Option<Box<matching_lines::Offer>>),
    Earlier(compare::EarlierMenu),
}

pub(super) const OPEN_READER: &str = "Open output in reader";
pub(super) const SHELL_MENU: &str = "Open shell in command directory";
pub(super) const SHELL_TARGETS: [(&str, &str, directory_split::Destination); 3] = [
    ("tab", "New tab", directory_split::Destination::Tab),
    (
        "right",
        "Split right of source pane",
        directory_split::Destination::Split(Axis::Columns),
    ),
    (
        "below",
        "Split below source pane",
        directory_split::Destination::Split(Axis::Rows),
    ),
];

pub(super) fn shell_menu(
    sender: LocalSender<Message>,
    open: impl Fn(directory_split::Destination) -> Message + 'static,
) -> Menu {
    Menu::new(
        SHELL_TARGETS.map(|(key, label, _)| MenuItem::item(key, label)),
        sender.callback(move |label: String| {
            SHELL_TARGETS
                .into_iter()
                .find(|(_, text, _)| *text == label)
                .map_or(Message::ControlIdle, |(_, _, destination)| {
                    open(destination)
                })
        }),
    )
}

#[derive(Clone)]
struct CommandMenu {
    kind: MenuKind,
    pane: u64,
    link: CommandLink,
    sender: LocalSender<Message>,
}

impl PartialEq for CommandMenu {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.pane == other.pane && self.link == other.link
    }
}

struct CommandMenuButton;

impl Component for CommandMenuButton {
    type Input = CommandMenu;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let CommandMenu {
            kind,
            pane,
            link,
            sender,
        } = input.clone();
        if let MenuKind::MatchingLines(offer) = kind {
            return matching_lines::menu(pane, link, offer, sender);
        }
        if let MenuKind::Earlier(menu) = kind {
            return compare::earlier_menu(pane, link, menu, sender);
        }
        if kind == MenuKind::Shell {
            return title_tools::button(SHELL_MENU)
                .width(32.0)
                .height(32.0)
                .content(
                    FontIcon::new()
                        .glyph("\u{e710}")
                        .tooltip_with(title_tools::below(SHELL_MENU)),
                )
                .menu(shell_menu(sender, move |destination| {
                    Message::History(Action::InPane(
                        pane,
                        HistoryAction::OpenShell(link, destination),
                    ))
                }));
        }
        let label = "Logs around command…";
        Button::new()
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .automation_name(label)
            .content(label)
            .menu(health::LogDestination::menu(sender, move |destination| {
                Message::History(Action::InPane(
                    pane,
                    HistoryAction::OpenLogs(link, destination),
                ))
            }))
    }
}

struct SaveDraft {
    target: (u64, u64),
    name: String,
}

pub enum Action {
    Open,
    ReturnFromFiles(u64, TabId),
    AttachOutput {
        page: TabId,
        target: openrouter_assistance::FollowUpTarget,
        hit: Option<Range<usize>>,
    },
    InView(InView, Option<(clipboard_paste::Origin, CommandLink)>),
    InPane(u64, HistoryAction),
    PreviewReady {
        page: TabId,
        link: CommandLink,
        request: Arc<()>,
        result: navigation::PreviewResult,
    },
    OutputShown {
        page: TabId,
        pane: u64,
        target: (u64, u64),
        request: Arc<()>,
        result: Result<(), &'static str>,
    },
    ComparisonReady {
        page: TabId,
        request: Arc<()>,
        result: Result<text_diff::OutputComparison, &'static str>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetupAccount {
    Saved(String),
    OneTime,
}

#[derive(Clone)]
pub struct ScratchpadCapture {
    pub(super) entry: Weak<CompletedCommand>,
    pub(super) existing: Option<Arc<()>>,
}

pub enum HistoryAction {
    Script(setup::Request),
    ReturnToAnalysis(openrouter_assistance::ConversationTarget),
    Setup(u64, SetupAccount),
    Preview(CommandLink, navigation::Request),
    OutputPage(pages::Change),
    Browse(browser::Action),
    Search(String),
    Fuzzy(bool),
    IncludeOutput(bool),
    ToggleSearchHelp,
    Status(CommandStatus),
    Order(HistoryOrder),
    Refresh,
    Select(u64, u64),
    Copy(u64, u64, CopyPart),
    ExportOutput((u64, u64)),
    ReadOutput((u64, u64)),
    ExplainOutput((u64, u64)),
    Collect(clipboard_paste::Origin, ScratchpadCapture),
    ShowOutput((u64, u64)),
    OpenDirectory((u64, u64)),
    OpenShell(CommandLink, directory_split::Destination),
    OpenLogs(CommandLink, health::LogDestination),
    LookUpManual((u64, u64)),
    Compare(CompareRequest),
    Insert((u64, u64)),
    BeginSave((u64, u64)),
    SaveName((u64, u64), String),
    Save((u64, u64)),
    CancelSave((u64, u64)),
    Return,
    ReturnToWindowSearch,
    ReturnToAlerts,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HistoryOrder {
    #[default]
    Newest,
    Slowest,
}

pub(super) enum DirectoryNavigation {
    Sftp(TabId, String),
    Explorer(explorer::Location),
}

#[derive(Clone, Copy)]
pub enum CopyPart {
    Command,
    Output,
    Markdown,
    MatchingLine { start: usize, end: usize },
}

impl InView {
    fn copy_part(self) -> Option<CopyPart> {
        match self {
            Self::Open
            | Self::InsertCommand
            | Self::Manual
            | Self::Explain
            | Self::SaveOutput
            | Self::Collect => None,
            Self::CopyCommand => Some(CopyPart::Command),
            Self::CopyOutput => Some(CopyPart::Output),
            Self::CopyMarkdown => Some(CopyPart::Markdown),
        }
    }

    pub(super) fn target(self, frame: &Snapshot) -> Option<CommandLink> {
        let link = frame.command_in_view()?;
        if self == Self::InsertCommand {
            return w11term::session::ClipboardPaste::recall_line(frame, link).map(|_| link);
        }
        let entry = frame.command_for_link(link)?;
        match self {
            Self::Explain | Self::Collect if !can_analyze(entry) => return None,
            Self::SaveOutput if entry.output.is_err() => return None,
            Self::Manual
                if entry
                    .command
                    .as_deref()
                    .is_none_or(|line| line.trim().is_empty()) =>
            {
                return None;
            }
            _ => {}
        }
        if let Some(part) = self.copy_part()
            && !part.available(entry, false)
        {
            return None;
        }
        Some(link)
    }
}

impl CopyPart {
    pub(super) fn available(self, entry: &CompletedCommand, allow_empty: bool) -> bool {
        // Rendering is deferred until copy, including for every palette refresh.
        match self {
            Self::Markdown => markdown::parts(entry).is_some(),
            _ => self
                .text(entry)
                .is_some_and(|text| allow_empty || !text.is_empty()),
        }
    }

    pub(super) fn nonempty_text(self, entry: &CompletedCommand) -> Option<Cow<'_, str>> {
        self.text(entry).filter(|text| !text.is_empty())
    }

    pub(super) fn text(self, entry: &CompletedCommand) -> Option<Cow<'_, str>> {
        match self {
            Self::Command => entry.command.as_deref().map(Cow::Borrowed),
            Self::Output => entry.output.as_deref().ok().map(Cow::Borrowed),
            Self::Markdown => markdown::transcript(entry).map(Cow::Owned),
            Self::MatchingLine { start, end } => {
                navigation::matching_line(entry.output.as_deref().ok()?, start..end)
                    .map(Cow::Borrowed)
            }
        }
    }
}

pub(super) const STATUS_OPTIONS: [(CommandStatus, &str); 4] = [
    (CommandStatus::All, "All commands"),
    (CommandStatus::Failed, "Failed"),
    (CommandStatus::Succeeded, "Succeeded"),
    (CommandStatus::Unknown, "Status unknown"),
];

pub(super) const ORDER_OPTIONS: [(HistoryOrder, &str); 2] = [
    (HistoryOrder::Newest, "Newest first"),
    (HistoryOrder::Slowest, "Slowest first"),
];

/// Window scope comes first, then command metadata, then the text query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HistoryTerms<'a> {
    filters: filters::Filters,
    pub(super) text: &'a str,
    pub(super) output_only: bool,
}

impl<'a> HistoryTerms<'a> {
    fn parse(text: &'a str, fuzzy: bool) -> Self {
        let (filters, text) = filters::Filters::parse(text);
        let prefixed = |s: &str| s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("out:"));
        if !fuzzy && prefixed(text) {
            return Self {
                filters,
                text: text[4..].trim_start(),
                output_only: true,
            };
        }
        let text = if !fuzzy
            && let Some(literal) = text.strip_prefix('\'').filter(|s| {
                prefixed(s) || filters::Filters::parse(s).0 != filters::Filters::default()
            }) {
            literal
        } else {
            text
        };
        Self {
            filters,
            text,
            output_only: false,
        }
    }

    pub(super) fn window(query: &'a str, fuzzy: bool) -> Self {
        Self::parse(
            pane_picker::Here::command_query(query, fuzzy).1.trim(),
            fuzzy,
        )
    }

    fn accepts_output(self, entry: &CompletedCommand, matched: bool) -> bool {
        matched
            || (self.text.is_empty() && entry.output.as_ref().is_ok_and(|text| !text.is_empty()))
    }

    // Each candidate gets its own baseline from its original pane. Neither
    // the search nor an exit-status filter narrows the earlier successes.
    fn baseline_for(self, frame: &Snapshot, entry: &CompletedCommand) -> Option<RunBaseline> {
        let duration = entry.timing.duration_ms?;
        let stats = frame.command_run_baseline(CommandLink {
            generation: frame.connection_generation,
            id: entry.id,
        })?;
        self.filters
            .matches_change(Some(duration), Some(stats))
            .then_some(stats)
    }
}

#[derive(Default)]
struct HistorySearch {
    query: String,
    needle: String,
    include_output: bool,
    fuzzy: bool,
    matcher: Option<HistoryMatcher>,
    cache: RefCell<HistoryMatches>,
}

enum HistoryMatcher {
    Command(command_palette::query::Query),
    Output(Regex),
}

#[derive(Clone)]
enum HistoryMatch {
    Command,
    Output(Range<usize>),
}

#[derive(Default)]
struct HistoryMatches {
    // Previewing command history should not keep evicted output in memory.
    history: Weak<VecDeque<Arc<CompletedCommand>>>,
    entries: HashMap<u64, HistoryMatch>,
    baselines: HashMap<u64, RunBaseline>,
}

impl HistorySearch {
    fn terms(&self) -> HistoryTerms<'_> {
        HistoryTerms::parse(&self.query, self.fuzzy)
    }

    fn update_matcher(&mut self) {
        let terms = HistoryTerms::parse(&self.query, self.fuzzy);
        self.needle = terms.text.to_lowercase();
        self.matcher = if self.fuzzy && !terms.text.trim().is_empty() {
            Some(HistoryMatcher::Command(
                command_palette::query::Query::names_and_details(terms.text),
            ))
        } else if (self.include_output || terms.output_only)
            && !self.fuzzy
            && !terms.text.is_empty()
        {
            output_matcher(terms.text).map(HistoryMatcher::Output)
        } else {
            None
        };
        *self.cache.get_mut() = HistoryMatches::default();
    }

    fn cached_rows(&self, frame: &Snapshot) -> std::cell::Ref<'_, HistoryMatches> {
        if self.cache.borrow().history.as_ptr() != Arc::as_ptr(&frame.command_history) {
            let mut cache = self.cache.borrow_mut();
            let terms = self.terms();
            let mut baselines = HashMap::new();
            cache.entries = frame
                .command_history
                .iter()
                .filter(|entry| terms.filters.matches(entry))
                .filter_map(|entry| {
                    if terms.filters.needs_baseline() {
                        baselines.insert(entry.id, terms.baseline_for(frame, entry)?);
                    }
                    let matched = match self.matcher.as_ref()? {
                        HistoryMatcher::Command(pattern) => {
                            let command = entry.command.as_deref()?;
                            pattern.rank_fields([(command, &command.to_lowercase(), true)])?;
                            HistoryMatch::Command
                        }
                        HistoryMatcher::Output(pattern) => {
                            let text = entry.output.as_ref().ok()?;
                            HistoryMatch::Output(pattern.find(text)?.range())
                        }
                    };
                    Some((entry.id, matched))
                })
                .collect();
            cache.baselines = baselines;
            cache.history = Arc::downgrade(&frame.command_history);
        }
        self.cache.borrow()
    }

    fn cached_match(&self, frame: &Snapshot, id: u64) -> Option<HistoryMatch> {
        self.matcher.as_ref()?;
        self.cached_rows(frame).entries.get(&id).cloned()
    }

    fn output_match(&self, frame: &Snapshot, id: u64) -> Option<Range<usize>> {
        if let Some(HistoryMatcher::Output(_)) = self.matcher
            && let Some(HistoryMatch::Output(hit)) = self.cached_match(frame, id)
        {
            return Some(hit);
        }
        None
    }

    fn includes(&self, frame: &Snapshot, entry: &CompletedCommand, status: CommandStatus) -> bool {
        self.matches_terms(frame, entry, status, self.terms())
    }

    fn matches_terms(
        &self,
        frame: &Snapshot,
        entry: &CompletedCommand,
        status: CommandStatus,
        terms: HistoryTerms<'_>,
    ) -> bool {
        status.matches(entry.exit_code)
            && terms.filters.matches(entry)
            && (!terms.filters.needs_baseline()
                || self.cached_rows(frame).baselines.contains_key(&entry.id))
            && if self.fuzzy {
                self.matcher.is_none() || self.cached_match(frame, entry.id).is_some()
            } else if terms.output_only {
                terms.accepts_output(entry, self.output_match(frame, entry.id).is_some())
            } else {
                command_text_matches(entry, &self.needle)
                    || self.output_match(frame, entry.id).is_some()
            }
    }
}

pub(super) fn output_matcher(query: &str) -> Option<Regex> {
    RegexBuilder::new(&regex::escape(query))
        .case_insensitive(true)
        .build()
        .ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowTarget {
    pub(super) pane: u64,
    pub(super) link: CommandLink,
    // A sibling result remains bound to the window that published it.
    pub(super) window: Option<u64>,
}

pub(super) struct WindowCapture {
    pub(super) window: Option<u64>,
    pub(super) pane: u64,
    pub(super) source: directory_split::DirectorySource,
    pub(super) label: String,
    pub(super) profile: Option<String>,
    pub(super) address: Option<String>,
    pub(super) position: String,
    pub(super) summary: String,
    pub(super) origin: String,
    pub(super) frame: Arc<Snapshot>,
}

pub(super) fn command_picker_origin(pane: u64, source: &Source, name: &str) -> String {
    let ssh = match source {
        Source::Ssh(ssh) => Some((ssh.user.as_str(), ssh.host.as_str(), ssh.port)),
        _ => None,
    };
    picker_origin(pane, ssh, name)
}

pub(super) fn picker_origin(pane: u64, ssh: Option<(&str, &str, u16)>, name: &str) -> String {
    use w11term::diagnostic_text::{approval_text_preview, ssh_endpoint};

    let mut origin = format!("Pane {pane}");
    if let Some((user, host, port)) = ssh {
        let user = approval_text_preview(user, 24);
        let host = host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host);
        let host = approval_text_preview(host, 55);
        origin.push_str(" · ");
        origin.push_str(&ssh_endpoint(&user, &host, port));
    }
    if !name.is_empty() {
        origin.push_str(" · ");
        origin.push_str(&approval_text_preview(name, 48));
    }
    origin
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) struct WindowHistoryOptions {
    pub(super) all_windows: bool,
    pub(super) status: CommandStatus,
    pub(super) order: HistoryOrder,
    pub(super) include_output: bool,
    pub(super) fuzzy: bool,
}

impl WindowHistoryOptions {
    pub(super) fn searches_output(self) -> bool {
        self.include_output && !self.fuzzy
    }
}

pub(super) fn window_history_rows(
    captures: Vec<WindowCapture>,
    query: &str,
    options: WindowHistoryOptions,
    filter: &pane_picker::PaneFilter,
    cancelled: impl Fn() -> bool,
) -> Vec<command_palette::Row> {
    let terms = HistoryTerms::parse(query.trim(), options.fuzzy);
    let query = terms.text;
    let needle = query.to_lowercase();
    let fuzzy = (options.fuzzy && !query.is_empty())
        .then(|| command_palette::query::Query::names_and_details(query));
    let matcher = ((options.searches_output() || terms.output_only) && !query.is_empty())
        .then(|| output_matcher(query))
        .flatten();
    let mut rows = Vec::new();
    let scoped = captures
        .iter()
        .filter(|capture| options.all_windows || capture.window.is_none());
    let commands = scoped.flat_map(|capture| {
        let source_matches = !terms.output_only
            && fuzzy.is_none()
            && (capture.summary.to_lowercase().contains(&needle)
                || capture
                    .profile
                    .as_ref()
                    .is_some_and(|name| name.to_lowercase().contains(&needle)));
        capture
            .frame
            .command_history
            .iter()
            .filter(move |command| {
                options.status.matches(command.exit_code) && terms.filters.matches(command)
            })
            .map(move |command| (capture, command, source_matches))
    });
    for (capture, command, source_matches) in commands {
        if cancelled() {
            return Vec::new();
        }
        // Use the shell report captured at command start even if this
        // pane has since moved elsewhere. Filter before inspecting output.
        if !filter.includes_directory(&capture.source, command.reported_directory.as_deref()) {
            continue;
        }
        let baseline = if terms.filters.needs_baseline() {
            let Some(stats) = terms.baseline_for(&capture.frame, command) else {
                continue;
            };
            Some(stats)
        } else {
            None
        };
        let directory = || {
            capture
                .source
                .decode(command.reported_directory.as_deref()?)
        };
        let output_match = matcher.as_ref().and_then(|matcher| {
            let output = command.output.as_deref().ok()?;
            Some((output, matcher.find(output)?.range()))
        });
        if terms.output_only && !terms.accepts_output(command, output_match.is_some()) {
            continue;
        }
        let fields_match = terms.output_only
            || source_matches
            || fuzzy.as_ref().map_or_else(
                || {
                    command_text_matches(command, &needle)
                        || directory()
                            .is_some_and(|path| path.display().to_lowercase().contains(&needle))
                },
                |pattern| {
                    let directory = directory();
                    let directory = directory.as_ref().map(directory_split::Directory::display);
                    pattern
                        .rank_text_fields(
                            [
                                (command.command.as_deref().unwrap_or_default(), true),
                                (&capture.label, true),
                                (capture.profile.as_deref().unwrap_or_default(), true),
                                (capture.address.as_deref().unwrap_or_default(), false),
                                // Sibling positions include the user-assigned window name.
                                (&capture.position, capture.window.is_some()),
                                (directory.as_deref().unwrap_or_default(), false),
                            ]
                            .into_iter(),
                        )
                        .is_some()
                },
            );
        if !fields_match && output_match.is_none() {
            continue;
        }
        let pane = capture.pane;
        let link = CommandLink {
            generation: capture.frame.connection_generation,
            id: command.id,
        };
        let hit = output_match.map(|(_, range)| OutputHit {
            range,
            position: None,
        });
        let label = result_label(&capture.origin, command, hit.as_ref());
        let duration = match options.order {
            HistoryOrder::Newest => None,
            HistoryOrder::Slowest => command.timing.duration_ms,
        };
        let elapsed = match (baseline, command.timing.duration_ms) {
            (Some(stats), Some(ms)) => format!(
                "{} · {}",
                elapsed_label(ms),
                runs::delta_label(stats.twice_delta_ms(ms))
            ),
            _ if options.order == HistoryOrder::Slowest => {
                duration.map_or_else(|| "Duration unavailable".into(), elapsed_label)
            }
            _ => String::new(),
        };
        rows.push((
            Reverse((duration, command.finished_at, pane, command.id)),
            command_palette::Row {
                id: command_palette::CommandId::OpenWindowCommand(
                    WindowTarget {
                        pane,
                        link,
                        window: capture.window,
                    },
                    hit.map(Box::new),
                ),
                label,
                chord: elapsed,
                enabled: true,
            },
        ));
    }
    rows.sort_unstable_by_key(|(order, _)| *order);
    rows.into_iter().map(|(_, row)| row).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputHit {
    pub(super) range: Range<usize>,
    pub(super) position: Option<(usize, usize)>,
}

pub(super) fn result_label(
    origin: &str,
    command: &CompletedCommand,
    hit: Option<&OutputHit>,
) -> String {
    let status = command_status(command);
    let caption = command.command.as_deref().map_or_else(
        || format!("Command {}", command.id),
        |text| w11term::diagnostic_text::approval_text_preview(text, 120),
    );
    if let (Ok(output), Some(hit)) = (&command.output, hit) {
        let excerpt = output_excerpt(output, &hit.range);
        let position = hit.position.map_or_else(String::new, |(current, total)| {
            format!("{current} of {total} · ")
        });
        format!("{origin} · {status} · {position}{excerpt} · {caption}")
    } else {
        format!("{origin} · {status} · {caption}")
    }
}

fn output_excerpt(output: &str, hit: &Range<usize>) -> String {
    let start = output.ceil_char_boundary(hit.start.saturating_sub(24));
    let end = output.floor_char_boundary(output.len().min(hit.start + 64));
    let excerpt = output[start..end]
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let excerpt = w11term::diagnostic_text::approval_text_preview(&excerpt, 112);
    format!(
        "{}{excerpt}{}",
        if start > 0 { "…" } else { "" },
        if end < output.len() { "…" } else { "" }
    )
}

fn command_text_matches(entry: &CompletedCommand, needle: &str) -> bool {
    needle.is_empty()
        || entry
            .command
            .as_ref()
            .is_some_and(|text| text.to_lowercase().contains(needle))
}

fn command_name(entry: &CompletedCommand) -> String {
    entry.command.as_ref().map_or_else(
        || format!("Command {}", entry.id),
        |text| {
            text.chars()
                .take(120)
                .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                .collect()
        },
    )
}

// A completed, silent command can still answer a diagnostic question.
// Capture errors (lost scrollback, missing markers, etc.) are not silence.
pub(super) fn can_analyze(entry: &CompletedCommand) -> bool {
    entry
        .output
        .as_ref()
        .is_ok_and(|output| entry.exit_code.is_some() || !output.trim().is_empty())
}

pub(super) fn analysis_excerpt(
    entry: &CompletedCommand,
    hit: Option<Range<usize>>,
) -> Option<Excerpt> {
    analysis_excerpt_with_budget(entry, hit, w11term::openrouter::MAX_INPUT)
}

pub(super) fn analysis_excerpt_with_budget(
    entry: &CompletedCommand,
    hit: Option<Range<usize>>,
    budget: usize,
) -> Option<Excerpt> {
    let output = entry.output.as_ref().ok()?;
    if output.trim().is_empty() {
        return entry
            .exit_code
            .map(|code| Excerpt {
                text: format!("Completed command · exit {code}\nNo visible output was captured."),
                ..Default::default()
            })
            .filter(|excerpt| excerpt.text.len() <= budget);
    }
    assistance::excerpt_with_budget(output, &command_status(entry), hit, budget)
}

pub(super) fn command_status(entry: &CompletedCommand) -> String {
    entry
        .exit_code
        .map_or_else(|| "status unknown".into(), |code| format!("exit {code}"))
}

pub(super) fn elapsed_label(ms: u64) -> String {
    match ms {
        0 => "<1 ms".into(),
        1..=999 => format!("{ms} ms"),
        1000..=59_999 => format!("{}.{:03} s", ms / 1000, ms % 1000),
        _ => {
            let seconds = ms / 1000;
            format!("{}m {:02}s", seconds / 60, seconds % 60)
        }
    }
}

pub(super) fn comparison_timing(times: [Option<u64>; 2]) -> String {
    // The compact history list drops fractional seconds for long commands.
    // Keep those digits here so runs a few milliseconds apart remain distinct.
    let precise = |ms: u64| match ms {
        0..=59_999 => elapsed_label(ms),
        _ => format!("{}m {:02}.{:03}s", ms / 60_000, ms / 1000 % 60, ms % 1000),
    };
    let [before, after] = times.map(|ms| ms.map_or_else(|| "unavailable".into(), precise));
    let change = match w11term::command_timing::delta_ms(times) {
        Some(0) => "No change".into(),
        Some(ms) if ms > 0 => format!("{} slower", precise(ms as u64)),
        Some(ms) => format!("{} faster", precise(ms.unsigned_abs())),
        None => "Change unavailable".into(),
    };
    format!("Elapsed · {before} → {after} · {change}")
}

pub(super) fn timestamp_label(ms: u64) -> Option<String> {
    format_local_time(ms, "%Y-%m-%d %H:%M:%S %:z")
}

fn format_local_time(ms: u64, format: &str) -> Option<String> {
    let time = chrono::DateTime::from_timestamp_millis(i64::try_from(ms).ok()?)?;
    Some(
        time.with_timezone(&chrono::Local)
            .format(format)
            .to_string(),
    )
}

pub(super) fn timing_label(entry: &CompletedCommand) -> String {
    let timing = entry.timing;
    let mut fields = Vec::new();
    if let Some(start) = timing.started_unix_ms.and_then(timestamp_label) {
        fields.push(format!("Started {start}"));
    }
    if let Some(finish) = timestamp_label(timing.finished_unix_ms) {
        fields.push(format!("Finished {finish}"));
    }
    if let Some(elapsed) = timing.duration_ms {
        fields.push(format!("Elapsed {}", elapsed_label(elapsed)));
    }
    fields.join(" · ")
}

fn selected_command(frame: &Snapshot, selected: Option<(u64, u64)>) -> Option<&CompletedCommand> {
    let (generation, id) = selected?;
    frame
        .command_for_link(w11term::events::CommandLink { generation, id })
        .map(AsRef::as_ref)
}

fn single_line_command(frame: &Snapshot, target: (u64, u64)) -> Option<&str> {
    selected_command(frame, Some(target))?
        .command
        .as_deref()
        .filter(|text| valid_command_text(text))
}

fn history_matches<'a>(
    frame: &'a Snapshot,
    search: &HistorySearch,
    status: CommandStatus,
    order: HistoryOrder,
) -> Vec<&'a CompletedCommand> {
    let terms = search.terms();
    let mut matches: Vec<_> = frame
        .command_history
        .iter()
        .rev()
        .map(AsRef::as_ref)
        .filter(|entry| search.matches_terms(frame, entry, status, terms))
        .collect();
    if order == HistoryOrder::Slowest {
        matches.sort_unstable_by_key(|entry| Reverse((entry.timing.duration_ms, entry.id)));
    }
    matches
}

fn first_matching(
    frame: &Snapshot,
    search: &HistorySearch,
    status: CommandStatus,
    order: HistoryOrder,
) -> Option<(u64, u64)> {
    history_matches(frame, search, status, order)
        .first()
        .map(|entry| (frame.connection_generation, entry.id))
}

impl HistoryPage {
    fn preview_match(&self, frame: &Snapshot, entry: &CompletedCommand) -> Option<Range<usize>> {
        self.preview_hit(frame, entry)
            .map(|hit| hit.range.clone())
            .or_else(|| self.search.output_match(frame, entry.id))
    }

    fn keep_matching_selection(&mut self, frame: &Snapshot) {
        if !selected_command(frame, self.selected)
            .is_some_and(|entry| self.search.includes(frame, entry, self.status))
        {
            self.selected = first_matching(frame, &self.search, self.status, self.order);
        }
    }
}

impl TerminalApp {
    #[cfg(feature = "ui-smoke")]
    pub(super) fn history_smoke_select_older(&mut self, ctx: &ComponentContext<Self>) {
        let Page::CommandHistory(page) = &self.tabs.active().unwrap().page else {
            panic!("expected history page")
        };
        let frame = self.history_frame(page.pane).unwrap();
        assert_eq!(
            selected_command(&frame, page.selected)
                .unwrap()
                .command
                .as_deref(),
            Some("status")
        );
        let first = frame.command_history.front().unwrap().id;
        self.update(
            Message::History(Action::InPane(
                page.pane,
                HistoryAction::Select(frame.connection_generation, first),
            )),
            ctx,
        );
    }

    #[cfg(feature = "ui-smoke")]
    pub(super) fn history_smoke_verify_older(&mut self, ctx: &ComponentContext<Self>) {
        let Page::CommandHistory(page) = &self.tabs.active().unwrap().page else {
            panic!("expected history page")
        };
        let frame = self.history_frame(page.pane).unwrap();
        let selected = selected_command(&frame, page.selected).unwrap();
        assert_eq!(selected.command.as_deref(), Some("first"));
        assert_eq!(selected.output.as_deref(), Ok("first result\r\n"));
        assert_eq!(selected.exit_code, Some(0));
        let pane = page.pane;
        let id = self.tabs.active_id().unwrap();
        let generation = frame.connection_generation;
        self.history_script(id, pane, setup::Request::Open(generation), ctx);
        assert!(matches!(&self.tabs.active().unwrap().page,
            Page::CommandHistory(history) if history.setup_review.is_some()));
        let capture = |id| OutputCapture {
            pane,
            link: CommandLink { generation, id },
        };
        self.start_history_comparison(
            id,
            capture(selected.id),
            capture(frame.command_history.back().unwrap().id),
            false,
            ctx,
        );
        assert!(matches!(&self.tabs.active().unwrap().page,
            Page::CommandHistory(history) if history.setup_review.is_none() && history.comparison.is_some()));
        self.update(Message::Shortcut(Shortcut::NavigateBack), ctx);
        assert!(matches!(&self.tabs.active().unwrap().page,
            Page::CommandHistory(history) if history.comparison.is_none()));
    }

    pub(super) fn history_frame(&self, pane: u64) -> Option<Arc<Snapshot>> {
        let tab = self.tabs.get(self.tab_for_pane(pane)?)?;
        match &tab.page {
            Page::Terminal(live) => Some(live.session.frames.load()),
            _ => None,
        }
    }

    fn history_scratchpad_origin(
        &self,
        pane: u64,
        connection: u64,
    ) -> Option<clipboard_paste::Origin> {
        let (tab, live) = self.suggestion_source(Some((pane, connection)))?;
        if live.read_only.get() || self.sibling_history_preview(pane).is_some() {
            return None;
        }
        Some(clipboard_paste::Origin {
            pane,
            group: self.tabs.group_id(tab)?,
            connection,
        })
    }

    fn scratchpad_capture(
        &self,
        origin: clipboard_paste::Origin,
        entry: &Arc<CompletedCommand>,
    ) -> ScratchpadCapture {
        ScratchpadCapture {
            entry: Arc::downgrade(entry),
            existing: self.collected_shell_result((origin.pane, origin.connection), entry.id),
        }
    }

    pub(super) fn sibling_history_preview(&self, pane: u64) -> Option<WindowTarget> {
        let Page::CommandHistory(page) = &self.tabs.get(self.history_tab_for_pane(pane)?)?.page
        else {
            return None;
        };
        page.window_search.as_ref()?.sibling()
    }

    // Only explicit cross-window previews can read a sibling's history.
    // Shell actions and group operations still require a local terminal.
    fn review_history_frame(&self, pane: u64) -> Option<Arc<Snapshot>> {
        if let Some(target) = self.sibling_history_preview(pane) {
            return Some(self.sibling_command(target)?.capture.frame);
        }
        self.history_frame(pane)
    }

    pub(super) fn window_command_history_rows(
        &self,
        query: &str,
        options: WindowHistoryOptions,
    ) -> Vec<command_palette::Row> {
        let (_, terms) = pane_picker::Here::command_query(query, options.fuzzy);
        let Some(filter) = self.history_filter(query, options) else {
            return Vec::new();
        };
        window_history_rows(
            self.window_command_captures(&filter, options.all_windows),
            terms,
            options,
            &filter,
            || false,
        )
    }

    pub(super) fn window_command_captures(
        &self,
        filter: &pane_picker::PaneFilter,
        all_windows: bool,
    ) -> Vec<WindowCapture> {
        let mut captures = Vec::new();
        for tab in self.tabs.entries().iter().map(|entry| &entry.value) {
            let Page::Terminal(live) = &tab.page else {
                continue;
            };
            let pane = live.session.pane_id;
            if !filter.includes_login(pane) {
                continue;
            }
            let Some(source) = directory_split::DirectorySource::from_source(&live.source) else {
                continue;
            };
            let label = tab
                .pane_name()
                .map_or(tab.label.as_str(), |name| name.as_str());
            let address = match &live.source {
                Source::Ssh(ssh) => Some(format!("{}@{}:{}", ssh.user, ssh.host, ssh.port)),
                Source::Local(_) => None,
                _ => continue,
            };
            let frame = live.session.frames.load();
            if frame.command_history.is_empty() {
                continue;
            }
            let position = format!("Pane {pane}");
            let summary = match &address {
                Some(address) => format!("{label} · {address} · {position}"),
                None => format!("{label} · {position}"),
            };
            captures.push(WindowCapture {
                window: None,
                pane,
                source,
                label: label.to_owned(),
                profile: tab.profile_name().map(str::to_owned),
                address,
                position,
                summary,
                origin: command_picker_origin(pane, &live.source, label),
                frame,
            });
        }
        if all_windows {
            self.append_sibling_history(&mut captures, filter);
        }
        captures
    }

    pub(super) fn command_directory(
        &self,
        pane: u64,
        generation: u64,
        report: Option<&str>,
    ) -> Option<(directory_split::Directory, Option<DirectoryNavigation>)> {
        let tab_id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(tab_id)?.page else {
            return None;
        };
        let directory = directory_split::Directory::reported(&live.source, report?)?;
        let navigation = match &directory {
            directory_split::Directory::Ssh(path) => (live.session.ssh_connection_generation()
                == Some(generation)
                && live.files.can_reveal_path())
            .then(|| DirectoryNavigation::Sftp(tab_id, path.clone())),
            _ => directory
                .explorer_location(&live.source)
                .map(DirectoryNavigation::Explorer),
        };
        Some((directory, navigation))
    }

    pub(super) fn can_insert_shell_text(
        &self,
        origin: clipboard_paste::Origin,
        frame: &Snapshot,
    ) -> bool {
        self.broadcast_typing.is_none()
            && !self.clipboard.is_open()
            && self.saved_command_origin() == Some(origin)
            && self
                .history_insert_target(origin.pane, frame)
                .is_some_and(|(_, current)| current == origin)
    }

    pub(super) fn history_insert_target(
        &self,
        pane: u64,
        frame: &Snapshot,
    ) -> Option<(TabId, clipboard_paste::Origin)> {
        let id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        if frame.alternate
            || frame.prompt.is_some()
            || live.read_only.get()
            || !live.session.events.idle_shell(frame.connection_generation)
        {
            return None;
        }
        Some((
            id,
            clipboard_paste::Origin {
                pane,
                group: self.tabs.group_id(id)?,
                connection: frame.connection_generation,
            },
        ))
    }

    fn show_history_output(
        &mut self,
        page_id: TabId,
        pane: u64,
        target: (u64, u64),
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::Terminal(live)) = self
            .tab_for_pane(pane)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| &tab.page)
        else {
            return;
        };
        let input = live.session.input.clone();
        let Some(Page::CommandHistory(page)) = self.tabs.get_mut(page_id).map(|tab| &mut tab.page)
        else {
            return;
        };
        let (reply, received) = tokio::sync::oneshot::channel();
        let request = Arc::new(());
        let complete = {
            let request = request.clone();
            move |result| {
                Message::History(Action::OutputShown {
                    page: page_id,
                    pane,
                    target,
                    request: request.clone(),
                    result,
                })
            }
        };
        page.showing = Some(request);
        let rejected = complete(Err("Could not locate the command output."));
        let task = ctx.spawn_background_with_rejection(
            move |_| {
                complete(
                    received
                        .blocking_recv()
                        .unwrap_or(Err("The source pane has closed.")),
                )
            },
            rejected,
        );
        if task.status() != ComponentTaskStatus::Rejected {
            let _ = input.send(Command::RevealCommand {
                connection: target.0,
                command: target.1,
                reply,
            });
        }
    }

    fn history_tab_for_pane(&self, pane: u64) -> Option<TabId> {
        self.tabs.entries().iter().find_map(|tab| {
            matches!(&tab.value.page, Page::CommandHistory(page) if page.pane == pane)
                .then_some(tab.id)
        })
    }

    pub(super) fn has_pending_history_save(&self, pane: u64) -> bool {
        let Some(Page::CommandHistory(page)) = self
            .history_tab_for_pane(pane)
            .and_then(|id| self.tabs.get(id))
            .map(|tab| &tab.page)
        else {
            return false;
        };
        // A draft for an evicted command is no longer editable.
        page.save.as_ref().is_some_and(|draft| {
            !draft.name.is_empty()
                && self
                    .review_history_frame(pane)
                    .is_some_and(|frame| single_line_command(&frame, draft.target).is_some())
        })
    }

    pub(super) fn choose_history_output(&mut self, pane: u64, ctx: &ComponentContext<Self>) {
        // Preserve any open search, comparison, or unsaved command in this tab.
        if let Some(id) = self.history_tab_for_pane(pane)
            && self.sibling_history_preview(pane).is_none()
        {
            self.tabs.select(id);
            self.sync_selection(ctx);
            self.activate(ctx);
        } else {
            self.open_command_history(pane, None, ctx);
        }
    }

    pub(super) fn open_command_history(
        &mut self,
        pane: u64,
        target: Option<w11term::events::CommandLink>,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        self.open_command_history_preview(pane, target, None, None, ctx)
    }

    pub(super) fn open_alert_history(
        &mut self,
        pane: u64,
        link: CommandLink,
        origin: attention::HistoryReturn,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        if self.has_pending_history_save(pane) || !self.open_command_history(pane, Some(link), ctx)
        {
            return false;
        }
        let Some(id) = self.tabs.active_id() else {
            return false;
        };
        let Some(Page::CommandHistory(page)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
        else {
            return false;
        };
        page.alert_return = Some(Box::new(origin));
        true
    }

    pub(super) fn open_command_history_preview(
        &mut self,
        pane: u64,
        target: Option<CommandLink>,
        output_hit: Option<Box<OutputHit>>,
        window_search: Option<pane_picker::WindowHistoryReturn>,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let (label, frame) =
            if let Some(selection) = window_search.as_ref().and_then(|s| s.sibling()) {
                if pane != selection.pane || target != Some(selection.link) {
                    return false;
                }
                let Some(source) = self.sibling_command(selection) else {
                    return false;
                };
                (
                    format!("History · {}", source.capture.position),
                    source.capture.frame,
                )
            } else {
                let Some(source) = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id)) else {
                    return false;
                };
                let Some(frame) = self.history_frame(pane) else {
                    return false;
                };
                (format!("History · {}", source.label), frame)
            };
        let search = HistorySearch::default();
        let selected = match target {
            Some(link) if frame.has_command(link) => Some((link.generation, link.id)),
            Some(_) => return false,
            None => first_matching(&frame, &search, CommandStatus::All, HistoryOrder::Newest),
        };
        let existing = self.history_tab_for_pane(pane);
        let page = Page::CommandHistory(HistoryPage {
            pane,
            directory_visit: None,
            setup_menu: Default::default(),
            setup_review: None,
            setup_return: None,
            selected,
            search,
            show_search_help: false,
            output_hit: target.zip(output_hit),
            output_page: None,
            browser: None,
            stepping: None,
            window_search: window_search.map(Box::new),
            alert_return: None,
            status: CommandStatus::All,
            order: HistoryOrder::Newest,
            feedback: String::new(),
            save: None,
            showing: None,
            comparison: None,
            runs: None,
        });
        if let Some(id) = existing {
            *self.tabs.get_mut(id).unwrap() = AppTab { label, page };
            self.tabs.select(id);
        } else {
            self.tabs.insert(AppTab { label, page });
        }
        self.sync_selection(ctx);
        self.activate(ctx);
        true
    }

    pub(super) fn history_from_files(&self, live: &LiveTab) -> Option<TabId> {
        let visit = live.files.command_visit()?;
        let pane = live.session.pane_id;
        let id = self.history_tab_for_pane(pane)?;
        let Page::CommandHistory(page) = &self.tabs.get(id)?.page else {
            return None;
        };
        let link = page.owns_directory_visit(pane, visit)?;
        (live.session.ssh_connection_generation() == Some(link.generation)
            && live.session.frames.load().has_command(link))
        .then_some(id)
    }

    pub(super) fn handle_history(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::ReturnFromFiles(pane, tab) = action {
            if !matches!(self.toolbar_back(),
                Some(Message::History(Action::ReturnFromFiles(source, page))) if (source, page) == (pane, tab))
            {
                return;
            }
            self.file_action(FileAction::Close(pane), ctx);
            if matches!(self.tabs.active().map(|source| &source.page),
                Some(Page::Terminal(live)) if live.session.pane_id == pane && !live.files.open)
                && self.tabs.select(tab)
            {
                self.sync_selection(ctx);
                self.activate(ctx);
            }
            return;
        }
        if let Action::AttachOutput { page, target, hit } = action {
            if self.tabs.active_id() != Some(page) {
                return;
            }
            let Some(AppTab {
                page: Page::CommandHistory(history),
                ..
            }) = self.tabs.get(page)
            else {
                return;
            };
            let staged = history.browser.is_none()
                && self
                    .history_attachment(history)
                    .filter(|(current, _, current_hit)| *current == target && *current_hit == hit)
                    .is_some_and(|(_, entry, _)| {
                        self.attach_to_follow_up(
                            target,
                            &entry,
                            analysis_excerpt_with_budget(&entry, hit, target.limit()),
                            ctx,
                        )
                    });
            if !staged
                && let Some(Page::CommandHistory(view)) =
                    self.tabs.get_mut(page).map(|tab| &mut tab.page)
            {
                view.feedback =
                    "The selected output or conversation changed. Choose the output again.".into();
            }
            return;
        }
        if let Action::InView(operation, target) = action {
            if operation == InView::Collect {
                if let Some((origin, link)) = target
                    && self.paste_origin() == Some(origin)
                    && let Some(return_to) = self.tab_for_pane(origin.pane)
                    && let Some(frame) = self.history_frame(origin.pane)
                    && operation.target(&frame) == Some(link)
                    && let Some(entry) = frame.command_for_link(link)
                    && self.can_open_ssh_scratchpad(origin)
                {
                    let capture = self.scratchpad_capture(origin, entry);
                    if let Err(reason) =
                        self.collect_from_command_history(return_to, origin, &[capture], ctx)
                    {
                        self.export.status = Some(reason.into());
                    }
                } else {
                    self.export.status = Some(
                        "Choose a retained command in a writable SSH pane and try again.".into(),
                    );
                }
                return;
            }
            if operation == InView::Explain {
                if let Some((origin, link)) = target
                    && self.can_start_analysis()
                    && let Some((_, frame)) = self
                        .openrouter_viewport()
                        .filter(|(active, _)| *active == origin)
                    && frame.command_in_view() == Some(link)
                    && let Some(entry) = frame.command_for_link(link)
                    && let Some(text) = analysis_excerpt(entry, None)
                {
                    self.review_command_output(
                        openrouter_assistance::CommandStart::Terminal(&frame),
                        (origin.pane, origin.connection),
                        text,
                        entry,
                        ctx,
                    );
                } else {
                    self.window_error = Some(
                        "The command in view changed or analysis is busy. Choose the command again.".into(),
                    );
                }
                return;
            }
            if let Some((origin, link)) = target
                && self.paste_origin() == Some(origin)
                && link.generation == origin.connection
                && self.can_open_window_dialog()
                && let Some(frame) = self.history_frame(origin.pane)
                && frame.prompt.is_none()
                && !frame.alternate
                && let Some(entry) = frame.command_for_link(link)
            {
                if operation == InView::InsertCommand {
                    if frame.command_in_view() == Some(link)
                        && self.can_insert_shell_text(origin, &frame)
                        && let Some(text) =
                            w11term::session::ClipboardPaste::recall_line(&frame, link)
                    {
                        self.export.status = None;
                        self.paste_history_text(origin, link.id, text.to_owned(), ctx);
                    } else {
                        self.export.status = Some("Choose a visible, single-line command at a writable idle prompt with broadcast typing off.".into());
                    }
                } else if operation == InView::Manual {
                    if frame.command_in_view() == Some(link)
                        && let Some(line) = entry.command.as_deref()
                        && let Some(lookup) = self.recorded_reference_query(origin.pane, line)
                    {
                        self.open_recorded_reference(lookup, ctx);
                    } else {
                        self.export.status = Some("No manual lookup is available for this command. Check the capture and any open example editor.".into());
                    }
                } else if operation == InView::SaveOutput {
                    if frame.command_in_view() == Some(link) && entry.output.is_ok() {
                        self.export_command_output(origin.pane, entry, ctx);
                    } else {
                        self.export.status =
                            Some("The command in view changed or has no captured output.".into());
                    }
                } else if let Some(part) = operation.copy_part() {
                    let name = match part {
                        CopyPart::Command => "command",
                        CopyPart::Markdown => "Markdown",
                        _ => "output",
                    };
                    self.export.status = Some(match part.nonempty_text(entry) {
                        Some(text) => match w11term::clipboard::write(&text) {
                            Ok(()) => format!("Copied {name} from capture {}", link.id),
                            Err(error) => format!("Could not copy {name}. {error:#}"),
                        },
                        None => format!("No {name} to copy from capture {}", link.id),
                    });
                } else {
                    self.open_command_history(origin.pane, Some(link), ctx);
                }
            }
            return;
        }
        if let Action::PreviewReady {
            page,
            link,
            request,
            result,
        } = action
        {
            self.finish_history_preview(page, link, request, result, ctx);
            return;
        }
        if let Action::ComparisonReady {
            page,
            request,
            result,
        } = action
        {
            self.finish_history_comparison(page, &request, result);
            return;
        }
        if let Action::OutputShown {
            page,
            pane,
            target,
            request,
            result,
        } = action
        {
            let active = self.tabs.active_id() == Some(page);
            let frame = self.history_frame(pane);
            let Some(Page::CommandHistory(view)) = self.tabs.get_mut(page).map(|tab| &mut tab.page)
            else {
                return;
            };
            if view.pane != pane
                || !view
                    .showing
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &request))
            {
                return;
            }
            view.showing = None;
            if view.selected == Some(target) {
                match result {
                    Ok(())
                        if frame
                            .as_ref()
                            .is_some_and(|frame| frame.connection_generation == target.0) =>
                    {
                        if active && let Some(source) = self.tab_for_pane(pane) {
                            self.tabs.select(source);
                            self.sync_selection(ctx);
                            self.activate(ctx);
                        }
                    }
                    Ok(()) => view.feedback = "The source pane changed.".into(),
                    Err(error) => view.feedback = error.into(),
                }
            }
            return;
        }
        if matches!(action, Action::Open) {
            let Some(source) = self.tabs.active() else {
                return;
            };
            let Some(pane) = source.pane_id() else { return };
            self.open_command_history(pane, None, ctx);
            return;
        }
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::CommandHistory(history),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let pane = history.pane;
        let Action::InPane(source, action) = action else {
            return;
        };
        if source != pane {
            return;
        }
        if history.runs.is_some() && history.comparison.is_none() {
            // Events from the hidden history list must not change the selection.
            if let HistoryAction::Compare(
                request @ (CompareRequest::CloseRuns(_)
                | CompareRequest::CompareRun(..)
                | CompareRequest::CopyRuns(_)),
            ) = action
            {
                self.history_compare(id, pane, request, ctx);
            }
            return;
        }
        if let HistoryAction::Script(request) = action {
            self.history_script(id, pane, request, ctx);
            return;
        }
        if let HistoryAction::ReturnToAnalysis(target) = action {
            if history.setup_return == Some(target) {
                if let Some(tab) = self.history_return_tab(target) {
                    self.tabs.select(tab);
                    self.sync_selection(ctx);
                    self.activate(ctx);
                } else if let Some(Page::CommandHistory(view)) =
                    self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    view.setup_return = None;
                    view.feedback = "The original analysis changed or was closed.".into();
                }
            }
            return;
        }
        if let HistoryAction::Setup(generation, account) = action {
            if let Err(error) = self.history_shell_setup(pane, generation, &account, ctx)
                && let Some(Page::CommandHistory(view)) =
                    self.tabs.get_mut(id).map(|tab| &mut tab.page)
            {
                view.feedback = error.into();
            }
            return;
        }
        if let HistoryAction::Preview(link, operation) = action {
            self.request_history_preview(id, Some(link), operation, ctx);
            return;
        }
        if let HistoryAction::Browse(action) = action {
            self.browse_output_matches(id, action, ctx);
            return;
        }
        if let HistoryAction::Compare(request) = action {
            self.history_compare(id, pane, request, ctx);
            return;
        }
        if matches!(action, HistoryAction::ReturnToAlerts) {
            if let Some(saved) = history.alert_return.as_deref().cloned() {
                self.restore_command_alert(saved, ctx);
            }
            return;
        }
        if matches!(action, HistoryAction::ReturnToWindowSearch) {
            if let Some(saved) = history.window_search.as_deref().cloned() {
                self.restore_window_history(saved, ctx);
            }
            return;
        }
        if matches!(action, HistoryAction::Return)
            && let Some(selection) = history.window_search.as_ref().and_then(|s| s.sibling())
            && let Some(window) = selection.window
        {
            if let Some(source) = self.sibling_command(selection) {
                self.request_window_result(
                    window,
                    tab_windows::SearchTarget::Pane {
                        group: source.group,
                        pane,
                    },
                );
            }
            return;
        }
        let Some(frame) = self.review_history_frame(pane) else {
            return;
        };
        let Page::CommandHistory(page) = &mut self.tabs.get_mut(id).unwrap().page else {
            return;
        };
        if matches!(action, HistoryAction::ToggleSearchHelp) {
            page.show_search_help = !page.show_search_help;
            return;
        }
        if let HistoryAction::OutputPage(change) = action {
            page.change_output_page(&frame, change);
            return;
        }
        if matches!(&action, HistoryAction::Status(status) if *status == page.status)
            || matches!(&action, HistoryAction::Order(order) if *order == page.order)
            || matches!(&action, HistoryAction::Fuzzy(enabled) if *enabled == page.search.fuzzy)
            || matches!(&action, HistoryAction::IncludeOutput(include) if page.search.fuzzy || page.search.terms().output_only || *include == page.search.include_output)
            || matches!(&action, HistoryAction::Search(query) if *query == page.search.query)
        {
            return;
        }
        page.feedback.clear();
        if matches!(
            action,
            HistoryAction::Search(_)
                | HistoryAction::Fuzzy(_)
                | HistoryAction::IncludeOutput(_)
                | HistoryAction::Refresh
                | HistoryAction::Select(..)
        ) {
            page.output_hit = None;
            page.stepping = None;
            page.output_page = None;
            page.browser = None;
        }
        let previous_selection = page.selected;
        match action {
            HistoryAction::Setup(..)
            | HistoryAction::Script(_)
            | HistoryAction::ReturnToAnalysis(_)
            | HistoryAction::Compare(_)
            | HistoryAction::Preview(..)
            | HistoryAction::OutputPage(..)
            | HistoryAction::Browse(_)
            | HistoryAction::ReturnToWindowSearch
            | HistoryAction::ReturnToAlerts
            | HistoryAction::ToggleSearchHelp => unreachable!(),
            HistoryAction::Search(query) => {
                page.search.query = query;
                page.search.update_matcher();
                page.keep_matching_selection(&frame);
            }
            HistoryAction::Fuzzy(enabled) => {
                page.search.fuzzy = enabled;
                page.search.update_matcher();
                page.keep_matching_selection(&frame);
            }
            HistoryAction::IncludeOutput(include) => {
                page.search.include_output = include;
                page.search.update_matcher();
                page.keep_matching_selection(&frame);
            }
            HistoryAction::Status(status) => {
                page.status = status;
                page.keep_matching_selection(&frame);
            }
            HistoryAction::Order(order) => {
                page.order = order;
                page.keep_matching_selection(&frame);
            }
            HistoryAction::Refresh => {
                page.selected = first_matching(&frame, &page.search, page.status, page.order);
            }
            HistoryAction::Select(generation, command) => {
                let key = Some((generation, command));
                if selected_command(&frame, key)
                    .is_some_and(|entry| page.search.includes(&frame, entry, page.status))
                {
                    page.selected = key;
                }
            }
            HistoryAction::Copy(generation, command, part) => {
                let key = Some((generation, command));
                if page.selected == key
                    && let Some(entry) = selected_command(&frame, key)
                    && let Some(text) = part.text(entry)
                {
                    if let CopyPart::MatchingLine { start, end } = part
                        && (page.stepping.is_some()
                            || page.comparison.is_some()
                            || page.preview_match(&frame, entry) != Some(start..end))
                    {
                        return;
                    }
                    page.feedback = match w11term::clipboard::write(&text) {
                        Ok(()) => match part {
                            CopyPart::Command => "Copied command".into(),
                            CopyPart::Output => "Copied output".into(),
                            CopyPart::Markdown => "Copied Markdown".into(),
                            CopyPart::MatchingLine { .. } => "Copied matching line".into(),
                        },
                        Err(error) => format!("Could not copy to clipboard · {error}"),
                    };
                }
            }
            HistoryAction::ReadOutput(target) => {
                if page.selected == Some(target)
                    && let Some(entry) = selected_command(&frame, Some(target))
                    && !Self::open_command_reader(pane, entry, ctx)
                {
                    page.feedback = "Could not open the command output reader.".into();
                }
                return;
            }
            HistoryAction::ExportOutput(target) => {
                if page.selected == Some(target)
                    && let Some(entry) = frame.command_for_link(CommandLink {
                        generation: target.0,
                        id: target.1,
                    })
                {
                    self.export_command_output(pane, entry, ctx);
                }
                return;
            }
            HistoryAction::ShowOutput(target) => {
                if page.showing.is_none()
                    && page.selected == Some(target)
                    && selected_command(&frame, Some(target)).is_some()
                    && !frame.alternate
                {
                    self.show_history_output(id, pane, target, ctx);
                }
                return;
            }
            HistoryAction::Insert(target) => {
                if page.selected != Some(target) {
                    return;
                }
                let Some(text) = single_line_command(&frame, target) else {
                    return;
                };
                if let Some((source, origin)) = self.history_insert_target(pane, &frame) {
                    self.tabs.select(source);
                    self.sync_selection(ctx);
                    self.activate(ctx);
                    self.paste_history_text(origin, target.1, text.to_owned(), ctx);
                }
                return;
            }
            HistoryAction::BeginSave(target) => {
                if page.selected == Some(target) && single_line_command(&frame, target).is_some() {
                    page.save = Some(SaveDraft {
                        target,
                        name: String::new(),
                    });
                }
            }
            HistoryAction::OpenDirectory(target) => {
                if page.selected != Some(target) {
                    return;
                }
                let navigation = selected_command(&frame, Some(target))
                    .and_then(|entry| {
                        self.command_directory(pane, target.0, entry.reported_directory.as_deref())
                    })
                    .and_then(|(_, navigation)| navigation);
                match navigation {
                    Some(DirectoryNavigation::Explorer(location)) => {
                        explorer::open_location(location, ctx);
                    }
                    Some(DirectoryNavigation::Sftp(tab, path)) if self.tabs.select(tab) => {
                        self.file_action(FileAction::Reveal(pane, target.0, path, None), ctx);
                        if let Some(Page::Terminal(live)) =
                            self.tabs.get_mut(tab).map(|tab| &mut tab.page)
                            && live.files.open
                            && live.session.ssh_connection_generation() == Some(target.0)
                        {
                            let visit = live.files.begin_command_visit();
                            if let Some(Page::CommandHistory(page)) =
                                self.tabs.get_mut(id).map(|tab| &mut tab.page)
                            {
                                page.directory_visit = Some((
                                    CommandLink {
                                        generation: target.0,
                                        id: target.1,
                                    },
                                    visit,
                                ));
                            }
                        }
                        self.sync_selection(ctx);
                        self.activate(ctx);
                    }
                    _ => {}
                }
                return;
            }
            HistoryAction::OpenShell(link, destination) => {
                if page.shows_command(pane, link)
                    && let Err(error) = self.open_command_shell(pane, link, destination, ctx)
                {
                    self.window_error = Some(error.to_string());
                }
                return;
            }
            HistoryAction::OpenLogs(link, destination) => {
                self.open_command_history_logs(id, pane, link, destination, ctx);
                return;
            }
            HistoryAction::Collect(origin, capture) => {
                if page.comparison.is_none()
                    && page.browser.is_none()
                    && page.setup_review.is_none()
                    && origin.pane == pane
                    && let Some(entry) = capture.entry.upgrade()
                    && page.selected == Some((origin.connection, entry.id))
                    && page.search.includes(&frame, &entry, page.status)
                    && self.sibling_history_preview(pane).is_none()
                    && let Err(reason) =
                        self.collect_from_command_history(id, origin, &[capture], ctx)
                    && let Some(Page::CommandHistory(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                {
                    page.feedback = reason.into();
                }
                return;
            }
            HistoryAction::ExplainOutput(target) => {
                if page.comparison.is_none()
                    && page.browser.is_none()
                    && page.selected == Some(target)
                    && let Some(entry) = selected_command(&frame, Some(target))
                        .filter(|entry| page.search.includes(&frame, entry, page.status))
                    && let Some(text) = analysis_excerpt(entry, page.preview_match(&frame, entry))
                {
                    self.review_command_output(
                        openrouter_assistance::CommandStart::History(id),
                        (pane, frame.connection_generation),
                        text,
                        entry,
                        ctx,
                    );
                } else {
                    page.feedback = "No output available for this selection.".into();
                }
                return;
            }
            HistoryAction::LookUpManual(target) => {
                if page.selected == Some(target)
                    && let Some(text) = selected_command(&frame, Some(target))
                        .filter(|entry| page.search.includes(&frame, entry, page.status))
                        .and_then(|entry| entry.command.as_deref())
                    && let Some(lookup) = self.recorded_reference_query(pane, text)
                {
                    self.open_recorded_reference(lookup, ctx);
                }
                return;
            }
            HistoryAction::SaveName(target, name) => {
                if let Some(draft) = &mut page.save
                    && draft.target == target
                {
                    draft.name = name;
                }
            }
            HistoryAction::Save(target) => {
                if let Some(draft) = &page.save
                    && draft.target == target
                    && page.selected == Some(target)
                    && let Some(text) = single_line_command(&frame, target)
                {
                    let entry = Entry {
                        name: draft.name.clone(),
                        text: text.into(),
                    };
                    match saved_commands::create(entry) {
                        Ok(_) => {
                            page.save = None;
                            page.feedback = "Saved command".into();
                        }
                        Err(error) => page.feedback = format!("{error:#}"),
                    }
                }
            }
            HistoryAction::CancelSave(target) => {
                if page
                    .save
                    .as_ref()
                    .is_some_and(|draft| draft.target == target)
                {
                    page.save = None;
                }
            }
            HistoryAction::Return => {
                if let Some(source) = self.tab_for_pane(pane) {
                    self.tabs.select(source);
                    self.sync_selection(ctx);
                    self.activate(ctx);
                }
                return;
            }
        }
        if page.selected != previous_selection {
            page.output_page = None;
            page.browser = None;
        }
        if page
            .stepping
            .as_ref()
            .is_some_and(|step| !page.shows_command(pane, step.link))
        {
            page.stepping = None;
        }
        if page
            .save
            .as_ref()
            .is_some_and(|draft| Some(draft.target) != page.selected)
        {
            page.save = None;
        }
    }

    fn history_attachment(
        &self,
        page: &HistoryPage,
    ) -> Option<(
        openrouter_assistance::FollowUpTarget,
        Arc<CompletedCommand>,
        Option<Range<usize>>,
    )> {
        if page.comparison.is_some() || page.runs.is_some() || page.stepping.is_some() {
            return None;
        }
        let (generation, id) = page.selected?;
        let (origin, frame) = self.analysis_source(page.pane, generation)?;
        let target = self.follow_up_target(Some((origin, id)))?;
        let entry = frame.command_for_link(CommandLink { generation, id })?;
        if !page.search.includes(&frame, entry, page.status) || !can_analyze(entry) {
            return None;
        }
        let hit = page.preview_match(&frame, entry);
        Some((target, entry.clone(), hit))
    }

    pub(super) fn history_view(&self, page: &HistoryPage, ctx: &ViewContext<Self>) -> View {
        if let Some(review) = &page.setup_review {
            return review.view(self, page.pane, ctx);
        }
        if let Some(comparison) = &page.comparison {
            return self.history_comparison_view(page, comparison, ctx);
        }
        if let Some(runs) = &page.runs {
            return runs::view(self, page.pane, runs, &page.feedback, ctx);
        }
        let pane = page.pane;
        let action = move |request| Message::History(Action::InPane(pane, request));
        let page_heading = Grid::new()
            .grid_column_span(2)
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.0)
            .children((
                TextBlock::new()
                    .font_size(24.0)
                    .text_wrapping(TextWrapping::Wrap)
                    .text(format!("Command history · Pane {pane}")),
                if page.window_search.is_some() {
                    Button::new()
                        .grid_column(1)
                        .on_click(
                            ctx.callback(move |_| action(HistoryAction::ReturnToWindowSearch)),
                        )
                        .content("Back to search results")
                } else if let Some(target) = page
                    .setup_return
                    .filter(|target| self.history_return_tab(*target).is_some())
                {
                    Button::new()
                        .grid_column(1)
                        .on_click(
                            ctx.callback(move |_| action(HistoryAction::ReturnToAnalysis(target))),
                        )
                        .content("Back to analysis")
                } else {
                    View::empty()
                },
            ));
        let Some(frame) = self.review_history_frame(page.pane) else {
            return StackPanel::new().margin(16.0).spacing(8.0).children((
                page_heading,
                TextBlock::new().text(
                    if page
                        .window_search
                        .as_ref()
                        .and_then(|s| s.sibling())
                        .is_some()
                    {
                        "The source window or command is no longer available."
                    } else {
                        "The source pane has closed"
                    },
                ),
            ));
        };
        if let Some(setup) = self.history_setup_view(page, &frame, ctx) {
            return Grid::new()
                .margin(16.0)
                .row_spacing(14.0)
                .rows([GridLength::Auto, GridLength::STAR])
                .children((page_heading, setup));
        }
        let generation = frame.connection_generation;
        let selected = selected_command(&frame, page.selected)
            .filter(|entry| page.search.includes(&frame, entry, page.status));
        let matches = history_matches(&frame, &page.search, page.status, page.order);
        let has_matches = !matches.is_empty();
        let relative = page.search.terms().filters.needs_baseline();
        let baseline = |id| {
            if relative {
                page.search.cached_rows(&frame).baselines.get(&id).copied()
            } else {
                None
            }
        };
        let rows = matches.into_iter().map(|entry| {
            let id = entry.id;
            let elapsed = entry.timing.duration_ms.map_or_else(String::new, |ms| {
                let mut label = elapsed_label(ms);
                if let Some(stats) = baseline(id) {
                    label.push('\n');
                    label.push_str(&runs::delta_label(stats.twice_delta_ms(ms)));
                }
                label
            });
            let name = command_name(entry);
            let status = command_status(entry);
            let label = format!("{name} · {status}");
            let active = page.selected == Some((generation, id));
            KeyedView::new(
                format!("{generation}/{id}"),
                Button::new()
                    .style(if active {
                        ButtonStyle::Accent
                    } else {
                        ButtonStyle::Subtle
                    })
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .horizontal_content_alignment(HorizontalAlignment::Stretch)
                    .automation_name(if active {
                        format!("Selected, {label}")
                    } else {
                        label.clone()
                    })
                    .on_click(ctx.callback(move |_| action(HistoryAction::Select(generation, id))))
                    .content(
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                TextBlock::new()
                                    .text(label)
                                    .text_trimming(TextTrimming::CharacterEllipsis),
                                TextBlock::new().grid_column(1).text(elapsed),
                            )),
                    ),
            )
        });
        let preview_hit = selected.and_then(|entry| page.preview_match(&frame, entry));
        let navigation = selected
            .zip(preview_hit.as_ref())
            .map_or_else(View::empty, |(entry, hit)| {
                self.history_output_controls(page, &frame, entry, hit, ctx)
            });
        // Mount a fresh native scroll surface when the matching context moves.
        let hit_start = preview_hit.map(|hit| hit.start);
        let preview_key = format!(
            "output/{:?}/{hit_start:?}/{:?}",
            page.selected, page.output_page
        );
        let mut paging = View::empty();
        let (heading, preview) = match selected {
            Some(entry) => {
                let heading = entry
                    .command
                    .clone()
                    .unwrap_or_else(|| format!("Command {}", entry.id));
                let preview = match &entry.output {
                    Err(why) => (*why).to_owned(),
                    Ok(text) if text.is_empty() => "No output".to_owned(),
                    Ok(text) => {
                        let view = pages::Preview::new(text, hit_start, page.output_page);
                        paging = view.controls(
                            pane,
                            CommandLink {
                                generation,
                                id: entry.id,
                            },
                            ctx,
                        );
                        view.contents().to_owned()
                    }
                };
                (heading, preview)
            }
            None if frame.command_history.is_empty() => (
                "Waiting for a completed command".into(),
                "This pane needs a shell that sends OSC 133 command markers.".into(),
            ),
            None if !has_matches => ("No matching commands".into(), String::new()),
            None => ("Select a command".into(), String::new()),
        };
        let copy_button = |label: &'static str, part: CopyPart| {
            let id = selected
                .filter(|entry| part.available(entry, true))
                .map(|entry| entry.id);
            let copy = ctx.callback(move |_| {
                action(HistoryAction::Copy(
                    generation,
                    id.unwrap_or_default(),
                    part,
                ))
            });
            if matches!(part, CopyPart::Markdown) {
                title_tools::button(label)
                    .is_enabled(id.is_some())
                    .on_click(copy)
                    .content(TextBlock::new().text("M↓"))
                    .tooltip_with(title_tools::below(label))
            } else {
                Button::new()
                    .is_enabled(id.is_some())
                    .on_click(copy)
                    .content(label)
            }
        };
        let single_line_target = page
            .selected
            .filter(|&target| single_line_command(&frame, target).is_some());
        let manual_target = selected
            .filter(|entry| {
                entry
                    .command
                    .as_deref()
                    .is_some_and(|text| self.recorded_reference_query(pane, text).is_some())
            })
            .map(|entry| (generation, entry.id));
        let insert_target = single_line_target
            .filter(|_| selected.is_some() && self.history_insert_target(pane, &frame).is_some());
        let export_target = page.selected.filter(|_| {
            selected.is_some_and(|entry| entry.output.is_ok()) && self.export.pending.is_none()
        });
        let reader_target = page
            .selected
            .filter(|_| selected.is_some_and(|entry| CopyPart::Output.available(entry, false)));
        let show_target = page.selected.filter(|_| {
            selected.is_some()
                && !frame.alternate
                && page.showing.is_none()
                && self.tab_for_pane(pane).is_some()
        });
        let directory = selected.and_then(|entry| {
            self.command_directory(pane, generation, entry.reported_directory.as_deref())
                .map(|(path, navigation)| (entry.id, path, navigation.is_some()))
        });
        let directory_target = directory
            .as_ref()
            .filter(|(_, _, can_open)| *can_open)
            .map(|(id, _, _)| (generation, *id));
        let directory = directory.map_or_else(View::empty, |(id, path, can_open)| {
            let link = CommandLink { generation, id };
            let shell = if self.command_shell_target(pane, link).is_some() {
                View::component::<CommandMenuButton>(CommandMenu {
                    kind: MenuKind::Shell,
                    pane,
                    link,
                    sender: ctx.sender(),
                })
            } else {
                View::empty()
            };
            StackPanel::new().spacing(4.0).children((
                TextBlock::new()
                    .text(format!("Working directory · {}", path.display()))
                    .text_wrapping(TextWrapping::Wrap)
                    .is_text_selection_enabled(true),
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(4.0)
                    .children((
                        Button::new()
                            .is_enabled(can_open)
                            .on_click(ctx.callback(move |_| {
                                action(HistoryAction::OpenDirectory((generation, id)))
                            }))
                            .content("Open command directory"),
                        shell,
                    )),
            ))
        });
        let timing = selected.map_or_else(View::empty, |entry| {
            let mut text = timing_label(entry);
            if let Some(stats) = baseline(entry.id) {
                text.push('\n');
                text.push_str(&runs::baseline(Some(stats), entry.timing.duration_ms));
            }
            TextBlock::new()
                .automation_id("command-timing")
                .text(text)
                .text_wrapping(TextWrapping::Wrap)
                .into()
        });
        let log_menu = selected
            .filter(|entry| {
                w11term::ssh::health::LogRange::cover_command(entry.timing).is_ok()
                    && self.history_log_session(pane, generation).is_some()
            })
            .map_or_else(View::empty, |entry| {
                View::component::<CommandMenuButton>(CommandMenu {
                    kind: MenuKind::Logs,
                    pane,
                    link: CommandLink {
                        generation,
                        id: entry.id,
                    },
                    sender: ctx.sender(),
                })
            });
        let comparison = self.history_reference_view(pane, generation, selected, ctx);
        let earlier = selected
            .filter(|entry| {
                entry.output.is_ok()
                    || entry
                        .command
                        .as_ref()
                        .is_some_and(|text| !text.trim().is_empty())
            })
            .map_or_else(View::empty, |entry| {
                let link = CommandLink {
                    generation,
                    id: entry.id,
                };
                let previous = visible::previous_id(&frame, link, false);
                let successful = visible::previous_id(&frame, link, true);
                View::component::<CommandMenuButton>(CommandMenu {
                    kind: MenuKind::Earlier(compare::EarlierMenu {
                        previous,
                        successful,
                        has_runs: frame.command_runs(link).next().is_some(),
                        readable: entry.output.is_ok(),
                        // WinUI can remove the dialog's controls before
                        // Closed restores the window's ability to open a picker.
                        available: self.can_open_window_dialog()
                            && page.save.is_none()
                            && page.stepping.is_none(),
                    }),
                    pane,
                    link,
                    sender: ctx.sender(),
                })
            });
        let save = match (&page.save, single_line_target) {
            (Some(draft), Some(target)) if draft.target == target => saved_commands::name_form(
                &draft.name,
                ctx.callback(move |name| action(HistoryAction::SaveName(target, name))),
                ctx.callback(move |_| action(HistoryAction::Save(target))),
                ctx.callback(move |_| action(HistoryAction::CancelSave(target))),
            ),
            _ => View::empty(),
        };
        let tool = |name: &'static str,
                    glyph: &'static str,
                    target: Option<(u64, u64)>,
                    request: fn((u64, u64)) -> HistoryAction| {
            title_tools::button(name)
                .width(32.0)
                .height(32.0)
                .is_enabled(target.is_some())
                .on_click(ctx.callback(move |_| {
                    target.map_or(Message::ControlIdle, |target| action(request(target)))
                }))
                .content(FontIcon::new().glyph(glyph))
                .tooltip_with(title_tools::below(name))
        };
        let group = |name: &'static str| {
            TextBlock::new()
                .vertical_alignment(VerticalAlignment::Center)
                .font_size(12.0)
                .text(name)
        };
        let browser = page
            .browser
            .as_ref()
            .filter(|browser| selected.is_some_and(|entry| browser.matches(generation, entry)));
        let tools = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                group("Command"),
                tool(
                    "Look up command manual",
                    "\u{e82d}",
                    manual_target,
                    HistoryAction::LookUpManual,
                ),
                tool(
                    "Insert command",
                    "\u{e77f}",
                    insert_target,
                    HistoryAction::Insert,
                ),
                tool(
                    "Save as command…",
                    "\u{e734}",
                    single_line_target.filter(|_| page.save.is_none()),
                    HistoryAction::BeginSave,
                ),
                // The matching lines replace the normal directory row.
                if browser.is_some() && directory_target.is_some() {
                    tool(
                        "Open command directory",
                        "\u{e8b7}",
                        directory_target,
                        HistoryAction::OpenDirectory,
                    )
                } else {
                    View::empty()
                },
                group("Output").margin(Thickness::new(10.0, 0.0, 0.0, 0.0)),
                tool(
                    "Show output in pane",
                    "\u{e8a7}",
                    show_target,
                    HistoryAction::ShowOutput,
                ),
                tool(
                    OPEN_READER,
                    "\u{e8a4}",
                    reader_target,
                    HistoryAction::ReadOutput,
                ),
                tool(
                    text_export::COMMAND_OUTPUT_LABEL,
                    "\u{e74e}",
                    export_target,
                    HistoryAction::ExportOutput,
                ),
                if browser.is_none()
                    && let Some(entry) = selected.filter(|e| can_analyze(e))
                    && let Some(capture) = frame.command_for_link(CommandLink { generation, id: entry.id })
                    && let Some(origin) = self.history_scratchpad_origin(pane, generation)
                {
                    let capture = self.scratchpad_capture(origin, capture);
                    let (label, glyph, tip) = if capture.existing.is_some() {
                        ("View collected output in SSH scratchpad", "\u{e8a5}", "Open your existing local result with its edits")
                    } else {
                        ("Collect output in SSH scratchpad", "\u{e896}", "Review the captured output in the SSH scratchpad without running the command again")
                    };
                    title_tools::button(label)
                        .width(32.0)
                        .height(32.0)
                        .on_click(ctx.callback(move |_| {
                            action(HistoryAction::Collect(origin, capture.clone()))
                        }))
                        .content(FontIcon::new().glyph(glyph))
                        .tooltip_with(title_tools::below(tip))
                } else {
                    View::empty()
                },
                if let Some(browser) = browser {
                    browser.review_button(pane, page.stepping.is_some(), None, ctx)
                } else {
                    tool(
                        "Explain output with OpenRouter…",
                        "\u{e897}",
                        selected
                            .filter(|entry| can_analyze(entry))
                            .map(|entry| (generation, entry.id)),
                        HistoryAction::ExplainOutput,
                    )
                },
                if let Some((target, _, hit)) = self.history_attachment(page)
                    && let Some(id) = self.tabs.active_id()
                {
                    if let Some(browser) = browser {
                        browser.review_button(pane, page.stepping.is_some(), Some(target), ctx)
                    } else {
                        let name = "Attach output to OpenRouter follow-up…";
                        title_tools::button(name)
                            .width(32.0)
                            .height(32.0)
                            .on_click(ctx.callback(move |_| {
                                Message::History(Action::AttachOutput {
                                    page: id,
                                    target,
                                    hit: hit.clone(),
                                })
                            }))
                            .content(FontIcon::new().glyph("\u{e723}"))
                            .tooltip_with(title_tools::below(name))
                    }
                } else {
                    View::empty()
                },
                earlier,
            ));
        let (preview_key, body, paging) = if let Some(browser) = browser {
            browser.view(pane, page.stepping.is_some(), ctx)
        } else {
            let body = ScrollViewer::new().grid_row(1).content(
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .font_size(18.0)
                        .text(heading)
                        .text_wrapping(TextWrapping::Wrap),
                    timing,
                    log_menu,
                    directory,
                    comparison,
                    TextBlock::new()
                        .text(preview)
                        .is_text_selection_enabled(true)
                        .text_wrapping(TextWrapping::Wrap),
                )),
            );
            (preview_key, body, paging)
        };
        Grid::new()
            .margin(16.0)
            .row_spacing(8.0)
            .column_spacing(12.0)
            .rows([
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::STAR,
            ])
            .columns([GridLength::Star(1.0), GridLength::Star(2.0)])
            .children((
                page_heading,
                StackPanel::new()
                    .grid_row(1)
                    .grid_column_span(2)
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .on_click(ctx.callback(move |_| action(HistoryAction::Refresh)))
                            .content("Refresh history"),
                        copy_button("Copy command", CopyPart::Command),
                        copy_button("Copy output", CopyPart::Output),
                        copy_button("Copy command and output as Markdown", CopyPart::Markdown),
                        Button::new()
                            .on_click(ctx.callback(move |_| action(HistoryAction::Return)))
                            .content("Return to pane"),
                        TextBlock::new().text(&page.feedback),
                    )),
                StackPanel::new().grid_row(2).spacing(4.0).children((
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .children((
                            TextBox::new()
                                .automation_name("Search command history")
                                .placeholder_text("Search command history")
                                .text(&page.search.query)
                                .on_text_changed(
                                    ctx.callback(move |text| action(HistoryAction::Search(text))),
                                ),
                            command_palette::search_help_button(
                                "pane command history",
                                page.show_search_help,
                                false,
                                ctx.callback(move |_| action(HistoryAction::ToggleSearchHelp)),
                            ),
                        )),
                    CheckBox::new()
                        .automation_name("Fuzzy pane command history search")
                        .is_checked(page.search.fuzzy)
                        .on_is_checked_changed(
                            ctx.callback(move |enabled| action(HistoryAction::Fuzzy(enabled))),
                        )
                        .content("Fuzzy search"),
                    if page.show_search_help {
                        command_palette::search_guide(
                            116.0,
                            "Pane command history search syntax",
                            [
                                "Filter with exit:2 or duration:>=30s. With Fuzzy search off, out:error finds output.",
                                "slower:500ms and faster:25% compare with the median of earlier successful runs.",
                                "gst matches git status. ^git matches a prefix. 'status' matches a whole word.",
                                "!debug excludes a term. git | cargo accepts either term.",
                                r"Use \ to escape spaces or operators. Turn off Fuzzy search to include output.",
                            ],
                        )
                    } else {
                        View::empty()
                    },
                    CheckBox::new()
                        .automation_name("Include command output")
                        .is_checked(page.search.include_output || page.search.terms().output_only)
                        .is_enabled(!page.search.fuzzy && !page.search.terms().output_only)
                        .on_is_checked_changed(
                            ctx.callback(move |checked| {
                                action(HistoryAction::IncludeOutput(checked))
                            }),
                        )
                        .content(if page.search.terms().output_only { "Output only" } else { "Include command output" })
                        .tooltip_with(title_tools::below(if page.search.terms().output_only {
                            "Remove out: to search command lines again"
                        } else if page.search.fuzzy {
                            "Turn off Fuzzy search to include command output"
                        } else {
                            "Search retained command output"
                        })),
                    ComboBox::new()
                        .automation_name("Command status")
                        .items_source(STATUS_OPTIONS.map(|(_, label)| label))
                        .selected_index(
                            STATUS_OPTIONS
                                .iter()
                                .position(|(status, _)| *status == page.status),
                        )
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|index| STATUS_OPTIONS.get(index))
                                .map_or(Message::ControlIdle, |&(status, _)| {
                                    action(HistoryAction::Status(status))
                                })
                        })),
                    ComboBox::new()
                        .automation_name("Command order")
                        .items_source(ORDER_OPTIONS.map(|(_, label)| label))
                        .selected_index(
                            ORDER_OPTIONS
                                .iter()
                                .position(|(order, _)| *order == page.order),
                        )
                        .horizontal_alignment(HorizontalAlignment::Stretch)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index
                                .and_then(|index| ORDER_OPTIONS.get(index))
                                .map_or(Message::ControlIdle, |&(order, _)| {
                                    action(HistoryAction::Order(order))
                                })
                        })),
                )),
                ScrollViewer::new()
                    .grid_row(3)
                    .content(StackPanel::new().spacing(4.0).keyed_children(rows)),
                Grid::new()
                    .grid_row(2)
                    .grid_row_span(2)
                    .grid_column(1)
                    .rows([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                    .row_spacing(6.0)
                    .keyed_children([
                        KeyedView::new("tools", StackPanel::new().spacing(4.0).children((tools, save, navigation))),
                        KeyedView::new(preview_key, body),
                        KeyedView::new("paging", paging),
                    ]),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_comparison_labels_elapsed_in_capture_order() {
        assert_eq!(
            comparison_timing([Some(0); 2]),
            "Elapsed · <1 ms → <1 ms · No change"
        );
        assert_eq!(
            comparison_timing([Some(50), Some(1300)]),
            "Elapsed · 50 ms → 1.300 s · 1.250 s slower"
        );
        assert_eq!(
            comparison_timing([Some(60009), Some(60007)]),
            "Elapsed · 1m 00.009s → 1m 00.007s · 2 ms faster"
        );
        assert_eq!(
            comparison_timing([Some(0), None]),
            "Elapsed · <1 ms → unavailable · Change unavailable"
        );
    }

    fn history_page() -> HistoryPage {
        HistoryPage {
            pane: 4,
            directory_visit: None,
            setup_menu: Default::default(),
            setup_review: None,
            setup_return: None,
            selected: Some((7, 15)),
            search: HistorySearch::default(),
            show_search_help: false,
            output_hit: None,
            output_page: None,
            browser: None,
            stepping: None,
            window_search: None,
            alert_return: None,
            status: CommandStatus::All,
            order: HistoryOrder::Newest,
            feedback: String::new(),
            save: None,
            showing: None,
            comparison: None,
            runs: None,
        }
    }

    #[test]
    fn back_from_files_requires_the_original_history_page_visit_and_command() {
        let mut page = history_page();
        let link = CommandLink {
            generation: 7,
            id: 15,
        };
        let visit = Arc::new(());
        page.directory_visit = Some((link, Arc::downgrade(&visit)));
        assert_eq!(page.owns_directory_visit(4, &visit), Some(link));
        assert_eq!(page.owns_directory_visit(3, &visit), None);
        assert_eq!(page.owns_directory_visit(4, &Arc::new(())), None);
        assert_eq!(history_page().owns_directory_visit(4, &visit), None);
        page.selected = Some((7, 16));
        assert_eq!(page.owns_directory_visit(4, &visit), None);
        page.selected = Some((8, 15));
        assert_eq!(page.owns_directory_visit(4, &visit), None);
    }

    #[test]
    fn window_back_leaves_the_matches_list_before_leaving_the_capture() {
        let mut page = history_page();
        let link = CommandLink {
            generation: 7,
            id: 15,
        };
        let visit = Arc::new(());
        page.directory_visit = Some((link, Arc::downgrade(&visit)));
        let offer = matching_lines::Offer {
            query: "word".into(),
            range: 0..4,
        };
        page.browser = Some(Box::new(
            browser::scan("word\n", link, offer, None, false, || false).unwrap(),
        ));
        assert_eq!(page.owns_directory_visit(4, &visit), Some(link));
        assert!(matches!(
            page.back_message(|_| true),
            Some(Message::History(Action::InPane(
                4,
                HistoryAction::Browse(_)
            )))
        ));
        page.browser = None;
        assert!(matches!(
            page.back_message(|_| true),
            Some(Message::History(Action::InPane(4, HistoryAction::Return)))
        ));
    }

    #[test]
    fn history_back_follows_the_original_inbox_visit_only_while_it_is_open() {
        let mut page = history_page();
        let visit = Arc::new(());
        page.alert_return = Some(Box::new(attention::HistoryReturn::Inbox {
            tab: 17,
            visit: Arc::downgrade(&visit),
        }));
        assert!(matches!(
            page.back_message(|_| false),
            Some(Message::History(Action::InPane(
                4,
                HistoryAction::ReturnToAlerts
            )))
        ));
        drop(visit);
        assert!(matches!(
            page.back_message(|_| true),
            Some(Message::History(Action::InPane(4, HistoryAction::Return)))
        ));
        assert!(page.back_message(|_| false).is_none());
    }

    #[test]
    fn history_back_requires_a_live_source_pane() {
        let page = history_page();
        assert!(matches!(
            page.back_message(|pane| pane == 4),
            Some(Message::History(Action::InPane(4, HistoryAction::Return)))
        ));
        assert!(page.back_message(|_| false).is_none());
    }

    #[test]
    fn command_run_history_back_tracks_the_current_visit() {
        let mut page = history_page();
        let link = CommandLink {
            generation: 7,
            id: 15,
        };
        let visit = Arc::new(link);
        page.runs = Some(visit.clone());
        assert!(page.current_runs(&visit));
        assert!(!page.shows_command(4, link));
        assert!(matches!(page.back_message(|_| false),
            Some(Message::History(Action::InPane(4, HistoryAction::Compare(CompareRequest::CloseRuns(token))))) if Arc::ptr_eq(&visit, &token)));
        page.runs = Some(Arc::new(link));
        assert!(!page.current_runs(&visit));
        page.runs = Some(visit.clone());
        page.selected = Some((8, 15));
        assert!(!page.current_runs(&visit));
    }

    #[test]
    fn shell_menu_requires_the_same_history_selection_and_connection() {
        let mut page = history_page();
        let offered = CommandLink {
            generation: 7,
            id: 15,
        };
        assert!(page.shows_command(4, offered));
        assert!(!page.shows_command(5, offered));
        for selection in [None, Some((7, 16)), Some((8, 15))] {
            page.selected = selection;
            assert!(!page.shows_command(4, offered));
        }
    }

    #[test]
    fn earlier_runs_require_the_same_connection_full_command_and_directory_report() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let entry = |id, command: &str, directory: Option<&str>, exit_code| {
            Arc::new(CompletedCommand {
                id,
                start_token: None,
                finished_at: Instant::now(),
                timing: Default::default(),
                command: Some(command.to_owned()),
                reported_directory: directory.map(Arc::from),
                output: if id == 2 {
                    Err("lost")
                } else {
                    Ok(String::new())
                },
                exit_code,
            })
        };
        let cwd = Some("file://host/src");
        frame.command_history = Arc::new(VecDeque::from([
            entry(1, "test", cwd, Some(0)),
            entry(2, "test", cwd, None),
            entry(3, "TEST", cwd, Some(0)),
            entry(4, "test", Some("file://host/other"), Some(0)),
            entry(5, "test", None, Some(0)),
            entry(6, "test ", cwd, Some(0)),
            entry(7, "test", cwd, Some(3)),
            entry(8, "test", cwd, Some(0)),
        ]));
        let current = CommandLink {
            generation: frame.connection_generation,
            id: 7,
        };
        let prior = frame.previous_command_run(current, false).unwrap();
        assert_eq!(
            frame
                .command_runs(current)
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            [1, 2, 7]
        );
        assert_eq!(
            frame
                .command_runs(CommandLink {
                    generation: current.generation + 1,
                    ..current
                })
                .count(),
            0
        );
        assert_eq!(prior.id, 2);
        assert!(prior.output.is_err());
        assert_eq!(frame.previous_command_run(current, true).unwrap().id, 1);
        assert!(
            frame
                .previous_command_run(
                    CommandLink {
                        generation: current.generation + 1,
                        ..current
                    },
                    false
                )
                .is_none()
        );
        assert!(
            frame
                .previous_command_run(CommandLink { id: 1, ..current }, false)
                .is_none()
        );
    }

    #[test]
    fn slowest_order_keeps_the_status_filter_and_places_unknown_durations_last() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        frame.command_history = Arc::new(VecDeque::from(
            [
                (1, Some(45), Some(1)),
                (2, Some(0), Some(1)),
                (3, Some(45), Some(1)),
                (4, Some(900), Some(0)),
                (5, None, Some(1)),
            ]
            .map(|(id, duration_ms, exit_code)| {
                Arc::new(CompletedCommand {
                    id,
                    start_token: None,
                    finished_at: std::time::Instant::now(),
                    timing: wezterm_term::CommandTiming {
                        duration_ms,
                        ..Default::default()
                    },
                    command: Some("timed command".into()),
                    reported_directory: None,
                    exit_code,
                    output: Ok(String::new()),
                })
            }),
        ));
        let search = HistorySearch::default();
        let ordered = |order| {
            history_matches(&frame, &search, CommandStatus::Failed, order)
                .into_iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ordered(HistoryOrder::Newest), [5, 3, 2, 1]);
        assert_eq!(ordered(HistoryOrder::Slowest), [3, 1, 2, 5]);
        let ids = |query: &str, fuzzy| {
            let mut search = HistorySearch {
                query: query.to_owned(),
                fuzzy,
                ..Default::default()
            };
            search.update_matcher();
            history_matches(&frame, &search, CommandStatus::All, HistoryOrder::Newest)
                .into_iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("exit:1", false), [5, 3, 2, 1]);
        assert_eq!(ids("duration:>=45ms exit:1 timed", false), [3, 1]);
        assert_eq!(ids("duration:>=45ms duration:<900ms", false), [3, 1]);
        assert_eq!(ids("duration:<=0ms", false), [2]);
        assert_eq!(ids("duration:>45ms ^timed", true), [4]);
        assert!(ids("exit:2", false).is_empty());
    }

    #[test]
    fn relative_command_search_uses_each_panes_earlier_runs_before_other_filters() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let new_frame = || Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let mut frame = new_frame();
        let make = |id, command: &str, cwd: &str, status, ms| {
            Arc::new(CompletedCommand {
                id,
                start_token: None,
                finished_at: Instant::now(),
                timing: wezterm_term::CommandTiming {
                    duration_ms: Some(ms),
                    ..Default::default()
                },
                command: Some(command.to_owned()),
                reported_directory: Some(Arc::from(cwd)),
                output: if id == 1 {
                    Err("evicted")
                } else {
                    Ok("ready".into())
                },
                exit_code: Some(status),
            })
        };
        frame.connection_generation = 8;
        frame.command_history = Arc::new(VecDeque::from([
            make(1, "build", "a", 0, 100),
            make(2, "build", "a", 0, 101),
            make(3, "build", "b", 0, 900),
            make(4, "BUILD", "a", 0, 900),
            make(5, "build", "a", 1, 900),
            make(6, "build", "a", 2, 151),
            make(7, "build", "a", 0, 50),
        ]));
        let query = "exit:2 slower:50% duration:>=150ms out:ready";
        let mut search = HistorySearch {
            query: query.into(),
            ..Default::default()
        };
        search.update_matcher();
        let first = |search: &HistorySearch, frame: &Snapshot| {
            first_matching(frame, search, CommandStatus::All, HistoryOrder::Newest)
        };
        assert_eq!(first(&search, &frame), Some((8, 6)));
        assert_eq!(search.output_match(&frame, 6), Some(0..5));
        assert_eq!(
            search.cached_rows(&frame).baselines[&6].twice_median_ms,
            201
        );
        assert!(
            first_matching(
                &frame,
                &search,
                CommandStatus::Succeeded,
                HistoryOrder::Newest
            )
            .is_none()
        );
        let mut sibling = new_frame();
        sibling.command_history = Arc::new(VecDeque::from([frame.command_history[5].clone()]));
        assert_eq!(first(&search, &sibling), None);
        assert_eq!(first(&search, &frame), Some((8, 6)));
        search.query = "faster:50% ^bld | ^build".into();
        search.fuzzy = true;
        search.update_matcher();
        assert_eq!(first(&search, &frame), Some((8, 7)));
        assert_eq!(HistoryTerms::parse("'slower:20%", false).text, "slower:20%");

        let capture = |pane, frame| WindowCapture {
            window: Some(2),
            pane,
            source: directory_split::DirectorySource::Local,
            label: "Shell".into(),
            profile: None,
            address: None,
            position: String::new(),
            summary: String::new(),
            origin: "Shell".into(),
            frame: Arc::new(frame),
        };
        let rows = window_history_rows(
            vec![capture(1, frame), capture(2, sibling)],
            query,
            WindowHistoryOptions {
                all_windows: true,
                status: CommandStatus::Failed,
                ..Default::default()
            },
            &pane_picker::PaneFilter::default(),
            || false,
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].chord, "151 ms · 50.5 ms slower");
        assert!(matches!(
            &rows[0].id,
            command_palette::CommandId::OpenWindowCommand(
                WindowTarget {
                    pane: 1,
                    window: Some(2),
                    link: CommandLink {
                        generation: 8,
                        id: 6
                    }
                },
                Some(_)
            )
        ));
    }

    #[test]
    fn output_only_is_a_literal_history_operator_after_scope_filters() {
        let terms = HistoryTerms::window("addr:here exit:2 duration:>5s out: timeout", false);
        assert!(terms.output_only);
        assert_eq!(terms.text, "timeout");
        assert_eq!(HistoryTerms::parse("'exit:2", false).text, "exit:2");
        assert_eq!(
            HistoryTerms::parse("'duration:>1s", false).text,
            "duration:>1s"
        );
        assert_eq!(HistoryTerms::parse("out:exit:2", false).text, "exit:2");
        let terms = HistoryTerms::window("ssh:here cwd:here Out: retry failed", false);
        assert!(terms.output_only);
        assert_eq!(terms.text, "retry failed");
        assert_eq!(HistoryTerms::parse("out:a ", false).text, "a ");
        assert_eq!(
            HistoryTerms::window("ssh:here 'out:ready", false),
            HistoryTerms {
                filters: Default::default(),
                text: "out:ready",
                output_only: false
            }
        );
        for (input, fuzzy) in [
            ("git out:log", false),
            ("'unrelated", false),
            ("out:log", true),
            ("雪a", false),
        ] {
            assert_eq!(
                HistoryTerms::parse(input, fuzzy),
                HistoryTerms {
                    filters: Default::default(),
                    text: input,
                    output_only: false
                }
            );
        }
    }

    #[test]
    fn output_search_uses_literal_unicode_text_and_keeps_the_status_filter() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let message = "Error [Ångström.*]";
        let long = format!("{}\r\n{message}\r\nafter", "界".repeat(4097));
        let entry = |id, output, exit_code| {
            Arc::new(CompletedCommand {
                id,
                start_token: None,
                finished_at: std::time::Instant::now(),
                timing: Default::default(),
                command: Some(format!("run {id}")),
                reported_directory: None,
                output,
                exit_code,
            })
        };
        frame.command_history = Arc::new(VecDeque::from([
            entry(1, Ok(long.clone()), Some(4)),
            entry(2, Ok("error ÅngströmZZ".into()), Some(0)),
            entry(3, Err("Error [Ångström.*]"), Some(8)),
        ]));
        let mut search = HistorySearch {
            query: "[ångstrÖm.*]".into(),
            needle: "[ångström.*]".into(),
            ..Default::default()
        };
        assert_eq!(
            first_matching(&frame, &search, CommandStatus::All, HistoryOrder::Newest),
            None
        );

        search.include_output = true;
        search.update_matcher();
        assert_eq!(
            first_matching(&frame, &search, CommandStatus::Failed, HistoryOrder::Newest),
            Some((0, 1))
        );
        assert_eq!(
            first_matching(
                &frame,
                &search,
                CommandStatus::Succeeded,
                HistoryOrder::Newest
            ),
            None
        );
        assert!(search.output_match(&frame, 3).is_none());
        let hit = search.output_match(&frame, 1).unwrap();
        assert_eq!(&long[hit.clone()], "[Ångström.*]");
        assert!(
            !pages::Preview::new(&long, None, None)
                .contents()
                .contains(message)
        );
        assert!(
            pages::Preview::new(&long, Some(hit.start), None)
                .contents()
                .contains(message)
        );

        search.include_output = false;
        search.query = "out:".into();
        search.update_matcher();
        assert!(search.includes(&frame, &frame.command_history[0], CommandStatus::All));
        assert!(!search.includes(&frame, &frame.command_history[2], CommandStatus::All));
        search.query = "out:run".into();
        search.update_matcher();
        assert!(!search.includes(&frame, &frame.command_history[1], CommandStatus::All));
        search.query = "out:[ångström.*]".into();
        search.update_matcher();
        assert!(search.output_match(&frame, 1).is_some());

        // A new snapshot may reuse numeric IDs after a connection change.
        let old_history = Arc::downgrade(&frame.command_history);
        frame.command_history = Arc::new(VecDeque::from([entry(1, Ok("new".into()), Some(4))]));
        assert!(old_history.upgrade().is_none());
        assert!(search.output_match(&frame, 1).is_none());
    }

    #[test]
    fn silent_command_analysis_requires_a_status_and_an_intact_capture() {
        let mut entry = CompletedCommand {
            id: 8,
            start_token: Some(9),
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: Some("test -e private-argument".into()),
            reported_directory: Some("/private-directory".into()),
            output: Ok(String::new()),
            exit_code: Some(0),
        };
        for (output, code) in [("", 0), (" \r\n\t", 1)] {
            entry.exit_code = Some(code);
            entry.output = Ok(output.into());
            assert!(can_analyze(&entry));
            assert_eq!(
                analysis_excerpt(&entry, None).unwrap().text,
                format!("Completed command · exit {code}\nNo visible output was captured.")
            );
        }
        entry.output = Err("Command output left scrollback");
        assert!(!can_analyze(&entry) && analysis_excerpt(&entry, None).is_none());
        entry.exit_code = None;
        entry.output = Ok(String::new());
        assert!(!can_analyze(&entry) && analysis_excerpt(&entry, None).is_none());
        entry.output = Ok("visible".into());
        assert!(can_analyze(&entry));
        assert!(
            analysis_excerpt(&entry, None)
                .unwrap()
                .text
                .contains("status unknown")
        );
    }

    #[test]
    fn copy_in_view_skips_unavailable_and_empty_parts_without_trimming() {
        let mut entry = CompletedCommand {
            id: 1,
            start_token: None,
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: None,
            reported_directory: None,
            output: Ok(String::new()),
            exit_code: Some(0),
        };
        assert_eq!(CopyPart::Command.nonempty_text(&entry), None);
        assert_eq!(CopyPart::Output.nonempty_text(&entry), None);
        entry.command = Some("  report --all".into());
        entry.output = Ok("first\n\n  second \n".into());
        assert_eq!(
            CopyPart::Command.nonempty_text(&entry).as_deref(),
            Some("  report --all")
        );
        assert_eq!(
            CopyPart::Output.nonempty_text(&entry).as_deref(),
            Some("first\n\n  second \n")
        );
        entry.output = Err("Unavailable");
        assert_eq!(CopyPart::Output.nonempty_text(&entry), None);
    }

    #[test]
    fn command_search_uses_full_captured_input_and_keeps_output_separate() {
        let command = format!("{} [Ångström]\r\n  --final", "x".repeat(130));
        let mut entry = CompletedCommand {
            id: 9,
            start_token: None,
            finished_at: std::time::Instant::now(),
            timing: Default::default(),
            command: Some(command.clone()),
            reported_directory: None,
            output: Ok("archived result\r\n".into()),
            exit_code: Some(17),
        };
        assert!(command_text_matches(&entry, "[ångström]"));
        assert!(!command_text_matches(&entry, "archived"));
        assert!(!command_text_matches(&entry, ".*"));
        assert_eq!(
            CopyPart::Command.text(&entry).as_deref(),
            Some(command.as_str())
        );
        assert_eq!(
            CopyPart::Output.text(&entry).as_deref(),
            Some("archived result\r\n")
        );
        entry.command = None;
        assert!(command_text_matches(&entry, ""));
        assert!(!command_text_matches(&entry, "9"));
        assert_eq!(CopyPart::Command.text(&entry), None);
        entry.output = Err("Unavailable");
        assert_eq!(CopyPart::Output.text(&entry), None);
    }

    #[test]
    fn fuzzy_pane_history_uses_full_command_and_rechecks_reused_ids() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let capture = |command: String| {
            Arc::new(CompletedCommand {
                id: 1,
                start_token: None,
                finished_at: std::time::Instant::now(),
                timing: Default::default(),
                command: Some(command),
                reported_directory: None,
                output: Ok("checkout archive".into()),
                exit_code: Some(2),
            })
        };
        frame.command_history = Arc::new(VecDeque::from([capture(format!(
            "git checkout {} archive",
            "x".repeat(130)
        ))]));
        let mut search = HistorySearch {
            query: "gchk ^git archive$ !debug".into(),
            fuzzy: true,
            include_output: true,
            ..Default::default()
        };
        search.update_matcher();
        assert_eq!(
            first_matching(&frame, &search, CommandStatus::Failed, HistoryOrder::Newest),
            Some((0, 1))
        );
        assert_eq!(
            first_matching(
                &frame,
                &search,
                CommandStatus::Succeeded,
                HistoryOrder::Newest
            ),
            None
        );
        let old = Arc::downgrade(&frame.command_history);
        frame.command_history = Arc::new(VecDeque::from([capture("git status".into())]));
        assert!(old.upgrade().is_none());
        assert_eq!(
            first_matching(&frame, &search, CommandStatus::All, HistoryOrder::Newest),
            None
        );
        search.query = "checkout archive".into();
        search.update_matcher();
        assert!(search.output_match(&frame, 1).is_none());
        search.fuzzy = false;
        search.update_matcher();
        assert!(search.output_match(&frame, 1).is_some());
    }

    #[test]
    fn sibling_commands_require_explicit_scope_and_keep_their_owner_and_generation() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        frame.connection_generation = 7;
        frame.command_history = Arc::new(VecDeque::from([Arc::new(CompletedCommand {
            id: 4,
            start_token: None,
            finished_at: Instant::now(),
            timing: Default::default(),
            command: Some("git status".into()),
            reported_directory: None,
            output: Ok("on branch release".into()),
            exit_code: Some(0),
        })]));
        let frame = Arc::new(frame);
        let rows = |all_windows, query: &str, fuzzy| {
            let position = "Window 2 · Build machine · Pane 10";
            window_history_rows(
                vec![WindowCapture {
                    window: Some(2),
                    pane: 10,
                    source: directory_split::DirectorySource::Local,
                    label: "Shell".into(),
                    profile: None,
                    address: None,
                    position: position.into(),
                    summary: format!("Shell · {position}"),
                    origin: position.into(),
                    frame: frame.clone(),
                }],
                query,
                WindowHistoryOptions {
                    all_windows,
                    fuzzy,
                    ..Default::default()
                },
                &pane_picker::PaneFilter::default(),
                || false,
            )
        };
        for (query, fuzzy) in [
            ("", false),
            ("Build machine", false),
            ("bldmch", true),
            ("out:branch", false),
        ] {
            assert!(rows(false, query, fuzzy).is_empty());
            let found = rows(true, query, fuzzy);
            let [row] = found.as_slice() else {
                panic!("Expected one sibling result for {query}")
            };
            let command_palette::CommandId::OpenWindowCommand(target, hit) = &row.id else {
                unreachable!()
            };
            assert_eq!(
                *target,
                WindowTarget {
                    pane: 10,
                    window: Some(2),
                    link: CommandLink {
                        generation: 7,
                        id: 4
                    },
                }
            );
            assert_eq!(hit.is_some(), query.starts_with("out:"));
            assert!(row.label.starts_with("Window 2 · Build machine · Pane 10"));
            assert!(
                frame
                    .command_for_link(CommandLink {
                        generation: 8,
                        ..target.link
                    })
                    .is_none()
            );
        }
    }

    #[test]
    fn window_history_search_combines_fields_without_changing_literal_shell_search() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let entry = |id, command: &str, output: &str, exit_code| {
            Arc::new(CompletedCommand {
                id,
                start_token: None,
                finished_at: Instant::now(),
                timing: Default::default(),
                command: Some(command.into()),
                reported_directory: Some("file://fleet.example.test/srv/build".into()),
                output: Ok(output.into()),
                exit_code,
            })
        };
        let output = "前\u{202e} pipeline |!";
        frame.command_history = Arc::new(VecDeque::from([
            entry(1, "git log | head", "older logs", Some(1)),
            entry(2, "git status", output, Some(0)),
        ]));
        let frame = Arc::new(frame);
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "host": "fleet.example.test", "port": 2290, "user": "ops", "auth": "none"
        }))
        .unwrap();
        let source = Source::Ssh(ssh);
        let rows = |query, fuzzy, status| {
            window_history_rows(
                vec![WindowCapture {
                    window: None,
                    pane: 4,
                    source: directory_split::DirectorySource::from_source(&source).unwrap(),
                    label: "Customer logs".into(),
                    profile: Some("Fleet production".into()),
                    address: Some("ops@fleet.example.test:2290".into()),
                    position: "Pane 4".into(),
                    summary: "Customer logs · ops@fleet.example.test:2290 · Pane 4".into(),
                    origin: command_picker_origin(4, &source, "Customer logs"),
                    frame: Arc::clone(&frame),
                }],
                query,
                WindowHistoryOptions {
                    status,
                    fuzzy,
                    include_output: true,
                    ..Default::default()
                },
                &pane_picker::PaneFilter::default(),
                || false,
            )
        };
        let results = |query, fuzzy, status| {
            rows(query, fuzzy, status)
                .into_iter()
                .map(|row| {
                    let command_palette::CommandId::OpenWindowCommand(
                        WindowTarget { link, .. },
                        hit,
                    ) = row.id
                    else {
                        unreachable!()
                    };
                    (link.id, hit.is_some())
                })
                .collect::<Vec<_>>()
        };
        let all = CommandStatus::All;
        assert_eq!(results("log | head", false, all), [(1, false)]);
        assert_eq!(results("out:logs", false, all), [(1, true)]);
        assert_eq!(results("exit:1 out:logs", false, all), [(1, true)]);
        assert_eq!(results("exit:0 ^git", true, all), [(2, false)]);
        assert!(results("exit:0 out:logs", false, all).is_empty());
        assert!(results("exit:1", false, CommandStatus::Succeeded).is_empty());
        assert!(results("duration:>=0ms", false, all).is_empty());
        assert_eq!(results("OUT: pipeline |!", false, all), [(2, true)]);
        assert!(results("out:git", false, all).is_empty());
        assert!(results("out:/srv", false, all).is_empty());
        assert!(results("out:fleet", false, all).is_empty());
        assert!(results("out:logs", false, CommandStatus::Succeeded).is_empty());
        assert_eq!(results("pipeline |!", false, all), [(2, true)]);
        let matches = rows("pipeline |!", false, all);
        let [row] = matches.as_slice() else {
            panic!("expected one output hit")
        };
        assert_eq!(
            row.label,
            r"Pane 4 · ops@fleet.example.test:2290 · Customer logs · exit 0 · 前\u{202e} pipeline |! · git status"
        );
        let command_palette::CommandId::OpenWindowCommand(WindowTarget { pane: 4, .. }, Some(hit)) =
            &row.id
        else {
            panic!("expected the exact output match in pane 4");
        };
        assert_eq!(hit.range.start, "前\u{202e} ".len());
        assert_eq!(&output[hit.range.clone()], "pipeline |!");
        let no_hit = rows("git log", false, all);
        assert_eq!(
            no_hit[0].label,
            "Pane 4 · ops@fleet.example.test:2290 · Customer logs · exit 1 · git log | head"
        );
        assert!(results("pipeline", true, all).is_empty());
        let query = r"^git glg !status ^fleet ^ops@ :2290$ ^pane\ 4$ /srv/build$";
        assert_eq!(results(query, true, all), [(1, false)]);
        assert!(results(query, true, CommandStatus::Succeeded).is_empty());
    }

    #[test]
    fn picker_origin_bounds_each_display_field_and_keeps_the_port_and_pane() {
        let ssh: SshOptions = serde_json::from_value(serde_json::json!({
            "host": "[2001:db8::8]", "port": 2290, "user": "雪".repeat(100), "auth": "none"
        }))
        .unwrap();
        let name = format!("remote\u{202e}{}", "Z".repeat(200));
        let origin = command_picker_origin(17, &Source::Ssh(ssh), &name);
        let want = format!(
            "Pane 17 · {}…@[2001:db8::8]:2290 · remote\\u{{202e}}",
            "雪".repeat(23)
        );
        assert!(origin.starts_with(&want));
        assert!(origin.ends_with('…'));
        assert!(!origin.contains('\u{202e}'));
    }
}
