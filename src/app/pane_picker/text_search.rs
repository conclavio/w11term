use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::{mpsc, oneshot, watch};
use w11term::copy_mode::ScreenId;
use w11term::search::{
    MAX_QUERY_BYTES, PaneSearchAnchor, PaneSearchBatch, PaneSearchPreview, PaneSearchQuery,
    PaneSearchTarget, SearchOptions,
};
use w11term::ssh::SshTransport;

mod address;
mod group;
mod match_list;
mod surrounding;
mod watches;
use match_list::MatchList;

// Limit the number of terminal workers scanning history at the same time.
const PARALLEL_PANES: usize = 4;
const PANE_TIMEOUT: Duration = Duration::from_secs(5);
static NEXT_QUERY: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Window,
    Tab,
    Pane,
    Login,
    Address,
    Profile,
    Folder,
}

const SCOPES: [(Scope, &str); 8] = [
    (Scope::All, "All windows"),
    (Scope::Window, "This window"),
    (Scope::Tab, "This tab"),
    (Scope::Pane, "This pane"),
    (Scope::Login, "This SSH login"),
    (Scope::Address, "This SSH address"),
    (Scope::Profile, "This profile"),
    (Scope::Folder, "This folder"),
];

impl Scope {
    fn options(self, app: &TerminalApp) -> Vec<(Scope, &'static str)> {
        let tab = app.tabs.active();
        let ssh = matches!(tab.map(|t| &t.page), Some(Page::Terminal(t)) if matches!(t.source, Source::Ssh(_)));
        let mut choices = self.available(
            ssh,
            tab.and_then(AppTab::profile_name).is_some(),
            tab.is_some_and(here::FolderPanes::available),
        );
        if self != Self::Pane && app.paste_origin().is_none() {
            choices.retain(|(scope, _)| *scope != Self::Pane);
        }
        choices
    }

    fn available(self, ssh: bool, named: bool, folder: bool) -> Vec<(Scope, &'static str)> {
        // Keep an unavailable scope selected until the user changes it.
        // Removing a profile must never silently widen a search.
        SCOPES
            .into_iter()
            .filter(|&(scope, _)| match scope {
                Self::Login | Self::Address => ssh || self == scope,
                Self::Profile => named || self == scope,
                Self::Folder => folder || self == scope,
                _ => true,
            })
            .collect()
    }

    fn index(self, options: &[(Self, &str)]) -> usize {
        options
            .iter()
            .position(|&(scope, _)| scope == self)
            .unwrap()
    }
}

fn live_profile_key(live: &LiveTab) -> Option<(&str, Option<String>)> {
    let name = live.profile_name.as_deref()?;
    let endpoint = match &live.source {
        Source::Ssh(ssh) => Some(profile_query::address(ssh)),
        _ => None,
    };
    Some((name, endpoint))
}

// Keep only a receiver for the original transport. A login that replaces it
// on reconnect cannot inherit a pending search, even if pane IDs are reused.
#[derive(Clone)]
enum SearchRange {
    All,
    Window,
    Tab(TabId),
    Pane(clipboard_paste::Origin),
    Folder(Arc<here::FolderPanes>),
    Address(Arc<address::Panes>),
    Profile {
        name: String,
        endpoint: Option<String>,
    },
    Login {
        origin: u64,
        members: watch::Receiver<Arc<SshTransport>>,
    },
}

impl SearchRange {
    fn includes(
        &self,
        pane: u64,
        local: bool,
        group: TabId,
        profile: Option<(&str, Option<&str>)>,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Window => local,
            Self::Tab(active) => local && group == *active,
            Self::Pane(origin) => local && group == origin.group && pane == origin.pane,
            Self::Profile { name, endpoint } => {
                profile == Some((name.as_str(), endpoint.as_deref()))
            }
            Self::Login { .. } | Self::Address(_) | Self::Folder(_) => self.still_in_scope(pane),
        }
    }

    fn still_in_scope(&self, pane: u64) -> bool {
        match self {
            Self::Pane(origin) => pane == origin.pane,
            Self::Login { origin, members } => {
                let login = members.borrow();
                members.has_changed().is_ok()
                    && login.pane_ids.contains(origin)
                    && login.pane_ids.contains(&pane)
            }
            Self::Folder(panes) => panes.includes(pane),
            Self::Address(panes) => panes.includes(pane),
            _ => true,
        }
    }
}

pub struct ContextAction {
    pane: u64,
    index: usize,
    radius: u8,
    text: String,
    comparison: Option<(pane_text::ReferenceTarget, pane_text::ExcerptAction)>,
}

pub enum Action {
    Close(u64),
    Watch(u64, Option<w11term::events::MatchInterval>),
    WatchResult(u64, String),
    Group(u64),
    Saved(u64),
    Edit(u64, String),
    Selection(
        u64,
        clipboard_paste::Origin,
        Arc<w11term::interaction::FindSelection>,
        String,
    ),
    Option(u64, FindOption, bool),
    Scope(u64, Scope),
    Order(u64, bool),
    Start(u64),
    Ready(u64, Report),
    Stepped(u64, u64, Option<PaneSearchBatch>),
    ToggleList(u64, u64, usize),
    Invalid(u64, String),
    Choose(u64, u64, usize),
    Copy(u64, u64, usize),
    Context(u64, ContextAction),
    ContextSize(u64, u8),
    Revealed(u64, u64, ScreenId, bool),
    RemoteFinished(u64, u64, bool),
    Unavailable(u64),
    Refresh(u64),
}

struct Target {
    pane: u64,
    watch: Option<watches::Candidate>,
    window: u64,
    order: usize,
    caption: String,
    input: mpsc::UnboundedSender<Command>,
}

pub(super) struct Row {
    pane: u64,
    window: u64,
    order: usize,
    caption: String,
    excerpt: String,
    total: usize,
    truncated: bool,
    anchor: PaneSearchAnchor,
}

impl Row {
    fn more_matches(&self, previous: bool) -> bool {
        self.truncated && self.anchor.has_more(previous)
    }

    fn matched_text(&self) -> Option<&str> {
        self.excerpt.get(self.anchor.excerpt_match()?)
    }

    fn content(&self, listing: bool) -> View {
        let runs = match self.anchor.excerpt_match() {
            Some(span) => vec![
                RichTextRun::plain(&self.excerpt[..span.start]),
                RichTextRun {
                    text: self.excerpt[span.clone()].to_owned(),
                    is_bold: true,
                    ..Default::default()
                },
                RichTextRun::plain(&self.excerpt[span.end..]),
            ],
            None => vec![RichTextRun::plain(&self.excerpt)],
        };
        let plus = if self.truncated { "+" } else { "" };
        let position = format!("{} / {}{plus}", self.anchor.index() + 1, self.total);
        let excerpt = RichTextBlock::new()
            .automation_id("pane-search-excerpt")
            .is_text_selection_enabled(false)
            .text_wrapping(TextWrapping::NoWrap)
            .paragraphs(RichText::single_paragraph(
                runs.into_iter()
                    .filter(|r| !r.text.is_empty())
                    .map(RichTextInline::Run),
            ));
        if listing {
            // The header already identifies the pane. Give its text the row.
            return Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(12.0)
                .children((TextBlock::new().text(position), excerpt.grid_column(1)));
        }
        // Reserve space for the excerpt even when the tab title is long.
        Grid::new()
            .columns([
                GridLength::Star(2.0),
                GridLength::Auto,
                GridLength::Star(3.0),
            ])
            .column_spacing(10.0)
            .children((
                TextBlock::new()
                    .text(format!("Pane {} · {}", self.pane, self.caption))
                    .text_trimming(TextTrimming::CharacterEllipsis),
                TextBlock::new().grid_column(1).text(position),
                excerpt.grid_column(2),
            ))
    }

    fn label(&self) -> String {
        let count = if self.total == 1 {
            "1 match".into()
        } else {
            let plus = if self.truncated { "+" } else { "" };
            format!(
                "{} of {}{plus} matches",
                self.anchor.index() + 1,
                self.total
            )
        };
        format!(
            "Pane {} · {} · {count} · {}",
            self.pane, self.caption, self.excerpt
        )
    }
}

fn adjacent_hit(index: usize, total: usize, previous: bool) -> Option<usize> {
    if total < 2 || index >= total {
        return None;
    }
    Some(if previous {
        index.checked_sub(1).unwrap_or(total - 1)
    } else {
        (index + 1) % total
    })
}

#[derive(Default)]
pub struct Report {
    rows: Vec<Row>,
    retained: Option<u64>,
    watch: Option<watches::Plan>,
    updating: usize,
    incomplete: usize,
    closed: usize,
}

impl Report {
    fn add(&mut self, target: Target, preview: PaneSearchPreview) {
        if let (Some(plan), Some(candidate)) = (&mut self.watch, target.watch) {
            plan.panes.push(candidate);
        }
        self.updating += usize::from(preview.updating);
        self.incomplete += usize::from(preview.incomplete);
        if preview.occurrence.is_some() {
            self.retained = Some(target.pane);
        }
        if let Some((excerpt, anchor)) = preview.occurrence.or(preview.first) {
            self.rows.push(Row {
                pane: target.pane,
                window: target.window,
                order: target.order,
                caption: target.caption,
                excerpt,
                total: preview.total,
                truncated: preview.truncated,
                anchor,
            });
        }
    }
}

async fn scan(
    targets: Vec<Target>,
    query: PaneSearchQuery,
    range: SearchRange,
    refresh: Option<(u64, Arc<PaneSearchAnchor>)>,
) -> Report {
    let mut report = Report {
        watch: Some(watches::Plan::new(query.clone())),
        ..Default::default()
    };
    let mut remaining = targets.into_iter();
    let mut pending = tokio::task::JoinSet::new();
    loop {
        while pending.len() < PARALLEL_PANES {
            let Some(target) = remaining.next() else {
                break;
            };
            // A queued pane can disconnect or change folders during earlier scans.
            if !range.still_in_scope(target.pane) {
                report.closed += 1;
                continue;
            }
            let (reply, result) = oneshot::channel();
            let command = match &refresh {
                Some((pane, anchor)) if *pane == target.pane => Command::RefreshSearchPreview {
                    anchor: Arc::clone(anchor),
                    reply,
                },
                _ => Command::SearchPreview {
                    query: query.clone(),
                    reply,
                },
            };
            if target.input.send(command).is_ok() {
                pending.spawn(async move {
                    let preview = tokio::time::timeout(PANE_TIMEOUT, result)
                        .await
                        .ok()
                        .and_then(Result::ok);
                    (target, preview)
                });
            } else {
                report.closed += 1;
            }
        }
        match pending.join_next().await {
            Some(Ok((target, Some(preview)))) => report.add(target, preview),
            Some(_) => report.closed += 1,
            None => break,
        }
    }
    // Keyboard order follows the tab strip and split layout even when a later pane replies first.
    report.rows.sort_by_key(|row| row.order);
    report
}

pub(super) fn wait_for_query<T>(
    work: impl Future<Output = T>,
    stop: Option<oneshot::Receiver<()>>,
) -> Option<T> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .ok()?
        .block_on(async {
            if let Some(stop) = stop {
                tokio::select! {
                    biased;
                    _ = stop => None,
                    result = work => Some(result),
                }
            } else {
                Some(work.await)
            }
        })
}

pub(super) async fn reveal_confirmed(
    mut receiver: oneshot::Receiver<bool>,
    timeout: Duration,
) -> bool {
    match tokio::time::timeout(timeout, &mut receiver).await {
        Ok(reply) => reply.unwrap_or(false),
        Err(_) => {
            // A simultaneous successful send has committed local Find.
            receiver.close();
            receiver.try_recv().unwrap_or(false)
        }
    }
}

pub struct RemoteReveal {
    epoch: u64,
    pane: u64,
    range: SearchRange,
    query: String,
    anchor: PaneSearchAnchor,
    options: SearchOptions,
    lease: std::sync::Weak<()>,
    reply: Mutex<Option<oneshot::Sender<bool>>>,
}

impl RemoteReveal {
    fn pending(&self) -> bool {
        self.lease.strong_count() != 0
            && self
                .reply
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|reply| !reply.is_closed())
    }

    fn complete(&self, accepted: bool) {
        if let Some(reply) = self.reply.lock().unwrap().take() {
            let _ = reply.send(accepted);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ContextOrigin {
    Find,
    List,
}

pub(super) struct Results {
    group: group::Plan,
    watch: Option<watches::Plan>,
    result_notice: Option<String>,
    instance: u64,
    epoch: u64,
    scope: Scope,
    pane_origin: Option<clipboard_paste::Origin>,
    address_origin: Option<Arc<address::Origin>>,
    initial_match: Option<usize>,
    find_page: Option<w11term::search::FindPage>,
    newest_first: bool,
    context_from: Option<ContextOrigin>,
    context_radius: u8,
    reopen_list: Option<u64>,
    range: Option<SearchRange>,
    pub(super) seeded: bool,
    pub(super) rows: Vec<Row>,
    list: Option<MatchList>,
    refresh_pane: Option<u64>,
    refresh_anchor: Option<Arc<PaneSearchAnchor>>,
    pub(super) copy_notice: Option<&'static str>,
    status: String,
    options: SearchOptions,
    task: Option<ComponentTask>,
    stop: Option<oneshot::Sender<()>>,
    remote_lease: Option<Arc<()>>,
    pub(super) revealing: bool,
}

impl Default for Results {
    fn default() -> Self {
        let instance = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        Self {
            instance,
            epoch: instance,
            group: group::Plan::default(),
            watch: None,
            result_notice: None,
            scope: Scope::default(),
            pane_origin: None,
            address_origin: None,
            initial_match: None,
            find_page: None,
            newest_first: false,
            context_from: None,
            context_radius: 2,
            reopen_list: None,
            range: None,
            seeded: false,
            rows: vec![],
            list: None,
            refresh_pane: None,
            refresh_anchor: None,
            copy_notice: None,
            status: String::new(),
            options: SearchOptions::default(),
            task: None,
            stop: None,
            remote_lease: None,
            revealing: false,
        }
    }
}

impl Results {
    fn can_seed_selection(&self) -> bool {
        // Even typing and then deleting the entire query supersedes the selection.
        self.epoch == self.instance && !self.revealing
    }

    pub(super) fn inherit_open_find(&mut self, find: &Find) -> Option<String> {
        if !find.open {
            return None;
        }
        self.options = find.options();
        Some(find.query.clone())
    }

    fn cancel(&mut self) {
        self.group = group::Plan::default();
        self.watch = None;
        self.result_notice = None;
        self.refresh_anchor = None;
        self.list = None;
        self.copy_notice = None;
        self.stop.take();
        self.remote_lease.take();
        self.revealing = false;
        if let Some(task) = self.task.take() {
            task.cancel();
        }
    }

    fn set_report(&mut self, report: Report) -> usize {
        self.group
            .keep_matches(report.rows.iter().map(|row| row.pane));
        self.watch = report.watch;
        self.rows = report.rows;
        self.status = match self.rows.len() {
            0 => "No matching panes".into(),
            1 => "1 matching pane".into(),
            count => format!("{count} matching panes"),
        };
        if report.updating != 0 {
            self.status.push_str(&format!(
                " · {} updating, refresh to search again",
                report.updating
            ));
        }
        if report.closed != 0 {
            self.status
                .push_str(&format!(" · {} unavailable", report.closed));
        }
        if report.incomplete != 0 {
            let unit = if report.incomplete == 1 {
                "pane"
            } else {
                "panes"
            };
            self.status.push_str(&format!(
                " · {} {unit} with lines too long for regex",
                report.incomplete
            ));
        }
        let selection = self
            .refresh_pane
            .take()
            .and_then(|pane| self.rows.iter().position(|row| row.pane == pane));
        if self.refresh_anchor.take().is_some()
            && (selection.is_none() || report.retained.is_none())
        {
            self.result_notice = Some("Previous match unavailable".into());
            if selection.is_none() {
                self.context_from = None;
            }
        }
        selection.unwrap_or(0)
    }

    fn status(&self) -> String {
        let current = self
            .list
            .as_ref()
            .filter(|_| !self.revealing && self.context_from.is_none())
            .map(|list| list.status(self.scope == Scope::Pane));
        let mut status = current.unwrap_or_else(|| self.status.clone());
        if self.newest_first {
            if !status.is_empty() {
                status.push_str(" · ");
            }
            status.push_str("Newest first");
        }
        if let Some(notice) = &self.result_notice {
            status = format!("{notice} · {status}");
        }
        match self.copy_notice {
            Some(notice) => format!("{notice} · {status}"),
            None => status,
        }
    }
}

impl Drop for Results {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Picker {
    fn can_refresh_text(&self) -> bool {
        // The first focused scan and its list fetch are one operation.
        // Restarting between them would replace the seed with hit zero.
        let opening = self.text.seeded
            && self.text.scope == Scope::Pane
            && self.text.task.is_some()
            && self.text_selection().is_none();
        !opening
            && !self.text.revealing
            && !self.query.is_empty()
            && self.query.len() <= MAX_QUERY_BYTES
    }

    pub(super) fn text_choice(&self) -> Option<Action> {
        let row = self.text_selection()?;
        Some(Action::Choose(
            self.text.epoch,
            row.pane,
            row.anchor.index(),
        ))
    }

    fn text_option_rows(app: &TerminalApp) -> (bool, bool) {
        let scale = app
            .text_size
            .as_ref()
            .and_then(text_size::Monitor::current)
            .unwrap_or(1.0);
        let width = app.width.min(812.0);
        (width < 293.0 + 410.0 * scale, width < 68.0 + 340.0 * scale)
    }

    pub(super) fn text_page_size(app: &TerminalApp) -> usize {
        let (stacked, wrap_flags) = Self::text_option_rows(app);
        let extra = 38.0 * (i32::from(stacked) + i32::from(wrap_flags)) as f64;
        ((app.window_height - 205.0 - extra) / 40.0).clamp(1.0, 8.0) as usize
    }

    pub(super) fn text_view(&self, app: &TerminalApp, ctx: &ViewContext<TerminalApp>) -> View {
        let epoch = self.text.epoch;
        let instance = self.text.instance;
        let selected = self.text_selection();
        let listing = self.text.list.is_some();
        let previewing = self.text.context_from.is_some();
        let preview_label = if previewing {
            "Hide surrounding lines"
        } else {
            "Show surrounding lines"
        };
        let list_name = if listing && self.text.scope == Scope::Pane {
            "Close match list"
        } else if listing {
            "Back to matching panes"
        } else {
            "List matches in this pane"
        };
        let offered = selected.map(|row| (row.pane, row.anchor.index()));
        let copy_hint = if selected.is_some_and(|row| row.matched_text().is_none()) {
            "Match too long to copy from preview"
        } else {
            "Copy the highlighted match · Ctrl+Shift+C"
        };
        let query = Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .children((
                TextBox::new()
                    .element_ref(&self.input)
                    .text(&self.query)
                    .is_enabled(!self.text.revealing)
                    .placeholder_text("Find text")
                    .automation_name("Find in all panes")
                    .on_text_changed(
                        ctx.callback(move |text| Message::PaneText(Action::Edit(instance, text))),
                    ),
                title_tools::button(list_name)
                    .grid_column(1)
                    .height(32.0)
                    .width(32.0)
                    .is_enabled(
                        !self.text.revealing
                            && (listing
                                || (self.text.task.is_none()
                                    && selected.is_some_and(|r| r.total > 1))),
                    )
                    .on_click(ctx.callback(move |_| {
                        if listing {
                            Message::Shortcut(Shortcut::PickerTextList)
                        } else {
                            offered.map_or(Message::ControlIdle, |(pane, index)| {
                                Message::PaneText(Action::ToggleList(epoch, pane, index))
                            })
                        }
                    }))
                    .content(FontIcon::new().glyph(if listing { "\u{e72b}" } else { "\u{ea37}" }))
                    .tooltip_with(title_tools::below(format!("{list_name} · Ctrl+Enter"))),
                title_tools::button("Copy pane search match")
                    .grid_column(2)
                    .height(32.0)
                    .width(32.0)
                    .is_enabled(
                        self.text.task.is_none() && selected.and_then(Row::matched_text).is_some(),
                    )
                    .on_click(ctx.callback(move |_| {
                        offered.map_or(Message::ControlIdle, |(pane, index)| {
                            Message::PaneText(Action::Copy(epoch, pane, index))
                        })
                    }))
                    .content(FontIcon::new().glyph("\u{e8c8}"))
                    .tooltip_with(title_tools::below(copy_hint)),
                title_tools::button(preview_label)
                    .grid_column(3)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(!self.text.revealing && (previewing || selected.is_some()))
                    .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerTextContext)))
                    .content(FontIcon::new().glyph(if previewing {
                        "\u{ed1a}"
                    } else {
                        "\u{e7b3}"
                    }))
                    .tooltip_with(title_tools::below(format!("{preview_label} · F4"))),
                title_tools::button("Refresh pane search")
                    .grid_column(4)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(self.can_refresh_text())
                    .on_click(ctx.callback(move |_| Message::PaneText(Action::Refresh(epoch))))
                    .content(FontIcon::new().glyph("\u{e72c}"))
                    .tooltip_with(title_tools::below("Refresh pane search · F5")),
                title_tools::button("Saved searches for pane search")
                    .grid_column(5)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(!self.text.revealing && self.text.task.is_none())
                    .on_click(ctx.callback(move |_| Message::PaneText(Action::Saved(epoch))))
                    .content(FontIcon::new().glyph("\u{e734}"))
                    .tooltip_with(title_tools::below("Save or reuse a search in this scope")),
                Button::new()
                    .grid_column(6)
                    .style(ButtonStyle::Subtle)
                    .is_enabled(!self.text.revealing)
                    .automation_name("Close Find in all panes")
                    .on_click(ctx.callback(move |_| Message::PaneText(Action::Close(instance))))
                    .content("×"),
            ));
        let scopes = self.text.scope.options(app);
        let scope = ComboBox::new()
            .automation_name("Pane search scope")
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(!self.text.revealing)
            .items_source(scopes.iter().map(|&(_, label)| label))
            .selected_index(Some(self.text.scope.index(&scopes)))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|i| scopes.get(i))
                    .map_or(Message::ControlIdle, |&(scope, _)| {
                        Message::PaneText(Action::Scope(instance, scope))
                    })
            }))
            .tooltip_with(title_tools::below("Change search scope · F7"));
        let newest = self.text.newest_first;
        let change_order = if newest {
            "Show oldest matches first"
        } else {
            "Show newest matches first"
        };
        let scope = Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .children((
                scope,
                title_tools::button(change_order)
                    .grid_column(1)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(!self.text.revealing)
                    .on_click(
                        ctx.callback(move |_| Message::PaneText(Action::Order(instance, !newest))),
                    )
                    .content(FontIcon::new().glyph(if newest { "\u{e74a}" } else { "\u{e74b}" }))
                    .tooltip_with(title_tools::below(format!("{change_order} · F8"))),
                Grid::new()
                    .grid_column(2)
                    .children((self.text.watch_menu(ctx),)),
                Grid::new()
                    .grid_column(3)
                    .children((self.text.group_menu(ctx),)),
            ));
        let (stacked, wrap_flags) = Self::text_option_rows(app);
        let flags = Grid::new()
            .grid_column(i32::from(!stacked))
            .grid_row(i32::from(stacked))
            .columns([GridLength::Auto, GridLength::Auto, GridLength::Auto])
            .rows([GridLength::Auto, GridLength::Auto])
            .column_spacing(12.0)
            .children((
                CheckBox::new()
                    .min_width(0.0)
                    .is_enabled(!self.text.revealing)
                    .automation_name("Match case in all panes")
                    .is_checked(self.text.options.sensitive)
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        Message::PaneText(Action::Option(instance, FindOption::Case, checked))
                    }))
                    .content("Match case"),
                CheckBox::new()
                    .grid_column(1)
                    .min_width(0.0)
                    .is_enabled(!self.text.revealing)
                    .automation_name("Regular expression in all panes")
                    .is_checked(self.text.options.regex)
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        Message::PaneText(Action::Option(instance, FindOption::Regex, checked))
                    }))
                    .content("Regex"),
                CheckBox::new()
                    .grid_column(if wrap_flags { 0 } else { 2 })
                    .grid_column_span(if wrap_flags { 2 } else { 1 })
                    .grid_row(i32::from(wrap_flags))
                    .min_width(0.0)
                    .is_enabled(!self.text.revealing)
                    .automation_name("Whole word in all panes")
                    .is_checked(self.text.options.whole_word)
                    .on_is_checked_changed(ctx.callback(move |checked| {
                        Message::PaneText(Action::Option(instance, FindOption::WholeWord, checked))
                    }))
                    .content("Whole word"),
            ));
        let options = Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .rows([GridLength::Auto, GridLength::Auto])
            .column_spacing(12.0)
            .row_spacing(if stacked { 6.0 } else { 0.0 })
            .children((scope, flags));
        let page = Self::text_page_size(app);
        let (rows, current, offset, total) = self.text_page();
        let first = current / page * page;
        let mut results = vec![];
        for (i, row) in rows.iter().enumerate().skip(first).take(page) {
            if previewing && i != current {
                continue;
            }
            let pane = row.pane;
            let index = row.anchor.index();
            let label = row.label();
            let button = Button::new()
                .automation_name(&label)
                .is_enabled(self.text.task.is_none())
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .style(if i == current {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Subtle
                })
                .on_click(
                    ctx.callback(move |_| Message::PaneText(Action::Choose(epoch, pane, index))),
                )
                .content(row.content(listing && !previewing));
            let button = if row.total > 1 {
                button.tooltip_with(title_tools::below(format!(
                    "{label}\nF3 · Next match    Shift+F3 · Previous match"
                )))
            } else {
                button.tooltip_with(title_tools::below(label))
            };
            results.push(KeyedView::new(format!("text-pane-{pane}-{index}"), button));
        }
        if previewing {
            if let Some(row) = selected
                && self.text.task.is_none()
            {
                results.push(self.surrounding_lines(app, row, ctx));
            }
        } else if total > page || rows.len() < total {
            results.push(KeyedView::new(
                "pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(
                                offset + first > 0
                                    || (listing
                                        && selected.is_some_and(|row| row.more_matches(true))),
                            )
                            .automation_name(if listing {
                                "Previous matches"
                            } else {
                                "Previous matching panes"
                            })
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(-1))))
                            .content("Previous")
                            .tooltip_with(title_tools::below("Previous page · Page Up")),
                        Button::new()
                            .is_enabled(
                                offset + (first + page).min(rows.len()) < total
                                    || (listing
                                        && selected.is_some_and(|row| row.more_matches(false))),
                            )
                            .automation_name(if listing {
                                "Next matches"
                            } else {
                                "Next matching panes"
                            })
                            .on_click(ctx.callback(|_| Message::Shortcut(Shortcut::PickerPage(1))))
                            .content("Next")
                            .tooltip_with(title_tools::below("Next page · Page Down")),
                    )),
            ));
        }
        let list = StackPanel::new().spacing(4.0).keyed_children(results);
        let mut message = self.text.status();
        if previewing
            && selected.is_some()
            && !self.text.revealing
            && self.text.copy_notice.is_none()
        {
            message = format!("Surrounding lines · Esc to return · {message}");
        }
        let status = TextBlock::new()
            .automation_id("pane-search-status")
            .text_wrapping(TextWrapping::Wrap)
            .text(&message)
            .automation_name(&message);
        Self::overlay(
            StackPanel::new()
                .spacing(6.0)
                .children((query, options, status, list)),
            (app.width - 32.0).clamp(1.0, 780.0),
        )
    }
}

impl TerminalApp {
    pub(super) fn seed_text_picker_from_selection(
        &self,
        selection: w11term::interaction::FindSelection,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.mode == Mode::Text) else {
            return;
        };
        let Some(origin) = self.paste_origin() else {
            return;
        };
        let Some(Page::Terminal(tab)) = self.tabs.active().map(|t| &t.page) else {
            return;
        };
        let epoch = picker.text.epoch;
        tab.read_find_selection(selection, ctx, move |target, seed| {
            Message::PaneText(Action::Selection(epoch, origin, target, seed))
        });
    }

    pub(in crate::app) fn copy_text_match(
        &mut self,
        offered: Option<(u64, usize)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Text && p.text.task.is_none())
        else {
            return;
        };
        let Some(row) = picker.text_selection() else {
            return;
        };
        if offered.is_some_and(|hit| hit != (row.pane, row.anchor.index())) {
            return;
        }
        // Use the displayed snapshot, including its original case. No fresh
        // terminal read can substitute a value that the user did not see.
        picker.text.copy_notice = Some(match row.matched_text() {
            Some(text) if w11term::clipboard::write(text).is_ok() => "Match copied",
            Some(_) => "Could not copy match",
            None => "Match too long to copy from preview",
        });
        self.announce_text_selection();
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn step_text_search(
        &mut self,
        previous: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == Mode::Text && p.text.task.is_none())
        else {
            return;
        };
        let Some(row) = picker.text_selection() else {
            return;
        };
        let Some(index) = adjacent_hit(row.anchor.index(), row.total, previous) else {
            return;
        };
        let wrap = if previous {
            index == row.total - 1
        } else {
            index == 0
        };
        if wrap && row.truncated {
            self.preview_text_page(PaneSearchTarget::Beyond { previous }, ctx);
        } else {
            self.preview_text_at(index, ctx);
        }
    }

    fn preview_text_at(&mut self, index: usize, ctx: &ComponentContext<Self>) {
        self.preview_text_page(PaneSearchTarget::Index(index), ctx);
    }

    fn preview_text_page(&mut self, target: PaneSearchTarget, ctx: &ComponentContext<Self>) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|p| p.mode == Mode::Text && p.text.task.is_none())
        else {
            return;
        };
        picker.text.copy_notice = None;
        if let PaneSearchTarget::Index(index) = target
            && let Some(list) = &mut picker.text.list
            && list.select(index)
        {
            self.announce_text_selection();
            return;
        }
        // After the first fetch the list may have moved beyond the
        // overview's search window. Keep the overview intact for Esc.
        let Some(row) = picker
            .text_selection()
            .or_else(|| picker.text.rows.get(picker.selected))
        else {
            return;
        };
        let listing = picker.text.list.is_some();
        let pane = row.pane;
        let anchor = row.anchor.clone();
        let window = row.window;
        let total = row.total;
        let Some(range) = picker.text.range.clone() else {
            return;
        };
        let local = window == self.registry.window_id();
        if !range.still_in_scope(pane)
            || (local && self.scoped_text_target(pane, &range, true).is_none())
        {
            self.stale_text_result(pane);
            return;
        }
        let Some(input) = self.registry.pane_input_in_window(window, pane) else {
            self.stale_text_result(pane);
            return;
        };
        let epoch = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        let page = if listing {
            Picker::text_page_size(self)
        } else {
            1
        };
        let (stop, cancelled) = oneshot::channel();
        let (reply, receiver) = oneshot::channel();
        let task = ctx.spawn_background_with_rejection(
            move |_| {
                let result = wait_for_query(
                    async move {
                        tokio::time::timeout(PANE_TIMEOUT, receiver)
                            .await
                            .ok()?
                            .ok()?
                    },
                    Some(cancelled),
                )
                .flatten();
                Message::PaneText(Action::Stepped(epoch, pane, result))
            },
            Message::PaneText(Action::Stepped(epoch, pane, None)),
        );
        if task.status() != ComponentTaskStatus::Rejected {
            let _ = input.send(Command::SearchPreviewPage {
                anchor,
                target,
                total,
                size: page,
                reply,
            });
        }
        let state = &mut self.picker.as_mut().unwrap().text;
        state.epoch = epoch;
        state.stop = Some(stop);
        state.task = Some(task);
    }

    pub(in crate::app) fn refresh_text_search(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = self.picker.as_ref().filter(|p| p.mode == Mode::Text) {
            self.pane_text_action(Action::Refresh(picker.text.epoch), ctx);
        }
    }

    pub(in crate::app) fn cycle_text_scope(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.mode == Mode::Text) else {
            return;
        };
        let scopes = picker.text.scope.options(self);
        let next = scopes[(picker.text.scope.index(&scopes) + 1) % scopes.len()].0;
        self.pane_text_action(Action::Scope(picker.text.instance, next), ctx);
    }

    pub(in crate::app) fn toggle_text_order(&mut self, ctx: &ComponentContext<Self>) {
        if let Some(picker) = self.picker.as_ref().filter(|p| p.mode == Mode::Text) {
            self.pane_text_action(
                Action::Order(picker.text.instance, !picker.text.newest_first),
                ctx,
            );
        }
    }

    pub(in crate::app) fn announce_text_selection(&self) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|picker| picker.mode == Mode::Text)
        else {
            return;
        };
        let announcement = match picker.text_selection() {
            Some(row) if picker.text.list.is_some() => {
                format!("{}. {}", picker.text.status(), row.label())
            }
            Some(row) => format!(
                "{}. {} of {}. {}",
                picker.text.status(),
                picker.selected + 1,
                picker.text.rows.len(),
                row.label()
            ),
            None => picker.text.status(),
        };
        use windows::Win32::UI::Accessibility::{
            NotificationKind_Other, NotificationProcessing_MostRecent, UiaClientsAreListening,
            UiaHostProviderFromHwnd, UiaRaiseNotificationEvent,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        use windows::core::BSTR;
        if let Some(hwnd) = self.keyboard.hwnd() {
            unsafe {
                if GetForegroundWindow() == hwnd
                    && UiaClientsAreListening().as_bool()
                    && let Ok(provider) = UiaHostProviderFromHwnd(hwnd)
                {
                    let _ = UiaRaiseNotificationEvent(
                        &provider,
                        NotificationKind_Other,
                        NotificationProcessing_MostRecent,
                        &BSTR::from(announcement.as_str()),
                        &BSTR::from("w11term.find-all-panes"),
                    );
                }
            }
        }
    }

    pub(super) fn edit_text_query(&mut self, query: String, ctx: &ComponentContext<Self>) {
        self.start_text_query(query, None, ctx);
    }

    fn start_text_query(
        &mut self,
        mut query: String,
        refresh_pane: Option<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        if picker.text.revealing {
            return;
        }
        picker.text.cancel();
        picker.text.range = None;
        picker.text.seeded = false;
        picker.text.rows.clear();
        picker.text.initial_match = None;
        picker.text.find_page = None;
        picker.text.reopen_list = None;
        picker.text.refresh_pane = refresh_pane;
        picker.selected = 0;
        // Preserve the overflow indication, including when the boundary splits a UTF-8 scalar.
        Find::limit_query(&mut query, true);
        picker.query = query;
        let epoch = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        picker.text.epoch = epoch;
        if picker.query.is_empty() {
            picker.text.status.clear();
            return;
        }
        if picker.query.len() > MAX_QUERY_BYTES {
            picker.text.status = format!("Search text exceeds {MAX_QUERY_BYTES} UTF-8 bytes");
            return;
        }
        picker.text.status = "Searching…".into();
        picker.text.task = Some(ctx.spawn_background_with_rejection(
            move |_| {
                std::thread::sleep(Duration::from_millis(120));
                Message::PaneText(Action::Start(epoch))
            },
            Message::PaneText(Action::Unavailable(epoch)),
        ));
    }

    pub(in crate::app) fn pane_text_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let comparison_blocked = matches!(&action, Action::Context(_, request) if request.comparison.is_some())
            && (!self.can_open_window_dialog()
                || self.export.pending.is_some()
                || self.switcher.is_some());
        let origin = self.paste_origin();
        let Some(picker) = self.picker.as_mut().filter(|p| p.mode == Mode::Text) else {
            return;
        };
        let epoch = picker.text.epoch;
        let current = match &action {
            Action::Close(instance)
            | Action::Edit(instance, _)
            | Action::Option(instance, ..)
            | Action::Order(instance, _)
            | Action::Scope(instance, _) => *instance == picker.text.instance,
            Action::Selection(e, ..)
            | Action::Watch(e, _)
            | Action::WatchResult(e, _)
            | Action::Group(e)
            | Action::Saved(e)
            | Action::Start(e)
            | Action::Invalid(e, _)
            | Action::Refresh(e)
            | Action::Unavailable(e)
            | Action::Ready(e, _)
            | Action::Stepped(e, ..)
            | Action::Choose(e, ..)
            | Action::ToggleList(e, ..)
            | Action::Copy(e, ..)
            | Action::Context(e, _)
            | Action::ContextSize(e, _)
            | Action::Revealed(e, ..)
            | Action::RemoteFinished(e, ..) => *e == epoch,
        };
        if !current {
            return;
        }
        // Keep edits, refreshes and delayed results scoped to the same split
        // and login that opened the list, even if the connection is replaced.
        let stale_origin = match picker.text.scope {
            Scope::Pane => {
                (origin.is_none() || origin != picker.text.pane_origin)
                    && !matches!(action, Action::Revealed(..))
            }
            Scope::Address => picker
                .text
                .address_origin
                .as_deref()
                .is_none_or(|expected| {
                    self.tabs
                        .active()
                        .and_then(address::Origin::capture)
                        .as_ref()
                        != Some(expected)
                }),
            _ => false,
        };
        if stale_origin && !matches!(action, Action::Close(_) | Action::Scope(..)) {
            picker.text.cancel();
            picker.text.rows.clear();
            picker.text.status = "Original pane unavailable. Close search or change scope.".into();
            return;
        }
        match action {
            Action::Close(_) => self.close_picker(ctx),
            Action::Watch(_, interval) => self.watch_pane_search(interval, ctx),
            Action::Group(_) => self.group_search_results(ctx),
            Action::WatchResult(_, notice) => {
                picker.text.result_notice = Some(notice);
                self.announce_text_selection();
            }
            Action::Saved(_) => {
                if picker.text.revealing || picker.text.task.is_some() {
                    return;
                }
                let current = w11term::search::saved::Query {
                    query: picker.query.clone(),
                    options: picker.text.options,
                };
                let Some(picker) = self.picker.take() else {
                    return;
                };
                let prior = TextReturn {
                    active: self.tabs.active_id(),
                    origin,
                    picker,
                };
                self.open_saved_pane_search(prior, current, ctx);
            }
            Action::ToggleList(_, pane, index) => self.toggle_match_list(Some((pane, index)), ctx),
            Action::Selection(_, origin, target, seed) => {
                if picker.text.can_seed_selection()
                    && self.paste_origin() == Some(origin)
                    && let Some(Page::Terminal(tab)) = self.tabs.active().map(|t| &t.page)
                    && tab.find_available()
                    && target.current(&tab.session.frames.load())
                {
                    // A terminal selection is literal, independent of the closed Find bar.
                    self.edit_text_query(seed, ctx);
                    self.picker.as_mut().unwrap().text.seeded = true;
                }
            }
            Action::Edit(_, query) => {
                if query != picker.query {
                    picker.text.context_from = None;
                    self.edit_text_query(query, ctx);
                }
            }
            Action::Scope(_, scope) => {
                if !picker.text.revealing && scope != picker.text.scope {
                    picker.text.scope = scope;
                    picker.text.pane_origin = origin;
                    picker.text.address_origin = if scope == Scope::Address {
                        self.tabs
                            .active()
                            .and_then(address::Origin::capture)
                            .map(Arc::new)
                    } else {
                        None
                    };
                    let query = picker.query.clone();
                    self.edit_text_query(query, ctx);
                    self.focus_picker_input(0, ctx);
                }
            }
            Action::Order(_, newest) => {
                if !picker.text.revealing && newest != picker.text.newest_first {
                    picker.text.newest_first = newest;
                    let pane = picker
                        .text
                        .rows
                        .get(picker.selected)
                        .map(|row| row.pane)
                        .or(picker.text.refresh_pane);
                    let reopen = if picker.text.list.is_some() {
                        pane
                    } else {
                        picker.text.reopen_list
                    };
                    let query = picker.query.clone();
                    self.start_text_query(query, pane, ctx);
                    self.picker.as_mut().unwrap().text.reopen_list = reopen;
                    self.focus_picker_input(0, ctx);
                }
            }
            Action::Option(_, choice, checked) => {
                let option = match choice {
                    FindOption::Case => &mut picker.text.options.sensitive,
                    FindOption::Regex => &mut picker.text.options.regex,
                    FindOption::WholeWord => &mut picker.text.options.whole_word,
                };
                if !picker.text.revealing && *option != checked {
                    *option = checked;
                    let query = picker.query.clone();
                    self.edit_text_query(query, ctx);
                    self.focus_picker_input(0, ctx);
                }
            }
            Action::Refresh(_) => {
                if !picker.can_refresh_text() {
                    return;
                }
                // The selected list hit can be many pages from its overview.
                // Keep its coordinates through repeated F5s, never its excerpt.
                let row = picker
                    .text_selection()
                    .or_else(|| picker.text.rows.get(picker.selected));
                let pane = row.map(|row| row.pane).or(picker.text.refresh_pane);
                let anchor = row
                    .map(|row| Arc::new(row.anchor.clone()))
                    .or_else(|| picker.text.refresh_anchor.clone());
                let reopen = if picker.text.list.is_some() {
                    pane
                } else {
                    picker.text.reopen_list
                };
                let query = picker.query.clone();
                self.start_text_query(query, pane, ctx);
                let state = &mut self.picker.as_mut().unwrap().text;
                state.refresh_anchor = anchor;
                state.reopen_list = reopen;
                self.focus_picker_input(0, ctx);
            }
            Action::Start(_) => {
                let query = picker.query.clone();
                let options = picker.text.options;
                let newest_first = picker.text.newest_first;
                let find_page = picker
                    .text
                    .find_page
                    .filter(|_| picker.text.scope == Scope::Pane);
                let range = match picker.text.scope {
                    Scope::All => SearchRange::All,
                    Scope::Window => SearchRange::Window,
                    Scope::Pane => {
                        let Some(origin) = picker.text.pane_origin else {
                            return;
                        };
                        SearchRange::Pane(origin)
                    }
                    Scope::Address => {
                        let Some(origin) = picker.text.address_origin.clone() else {
                            return;
                        };
                        SearchRange::Address(Arc::new(address::Panes::capture(self, origin)))
                    }
                    Scope::Folder => {
                        let Some(panes) = here::FolderPanes::capture(self) else {
                            self.picker.as_mut().unwrap().text.status =
                                "No current folder reported. Refresh or choose another scope."
                                    .into();
                            self.announce_text_selection();
                            return;
                        };
                        SearchRange::Folder(Arc::new(panes))
                    }
                    Scope::Tab => {
                        let Some(group) = self.tabs.active_group_id() else {
                            picker.text.status = "No active tab to search.".into();
                            self.announce_text_selection();
                            return;
                        };
                        SearchRange::Tab(group)
                    }
                    Scope::Profile => {
                        let Some((name, endpoint)) =
                            self.tabs.active().and_then(|tab| match &tab.page {
                                Page::Terminal(live) => live_profile_key(live),
                                _ => None,
                            })
                        else {
                            picker.text.status =
                                "The active pane has no profile. Choose another scope.".into();
                            self.announce_text_selection();
                            return;
                        };
                        SearchRange::Profile {
                            name: name.to_owned(),
                            endpoint,
                        }
                    }
                    Scope::Login => {
                        let Some((origin, members)) = self.tabs.active().and_then(|tab| {
                            let Page::Terminal(live) = &tab.page else {
                                return None;
                            };
                            Some((
                                live.session.pane_id,
                                live.session.ssh_connection()?.transport_changes(),
                            ))
                        }) else {
                            picker.text.status =
                                "SSH is disconnected. Refresh after reconnecting.".into();
                            self.announce_text_selection();
                            return;
                        };
                        SearchRange::Login { origin, members }
                    }
                };
                let current_window = self.registry.window_id();
                let targets = self
                    .picker_choices(Mode::Text, "")
                    .into_iter()
                    // Exclude unrelated panes before sending any scrollback scans.
                    .filter(|choice| {
                        range.includes(
                            choice.pane,
                            choice.window.is_none(),
                            choice.group,
                            choice.profile_key(),
                        )
                    })
                    .enumerate()
                    .filter_map(|(order, choice)| {
                        let window = choice.window.unwrap_or(current_window);
                        Some(Target {
                            pane: choice.pane,
                            watch: watches::Candidate::capture(&choice, window),
                            window,
                            order,
                            caption: choice.caption(),
                            input: self.registry.pane_input_in_window(window, choice.pane)?,
                        })
                    })
                    .collect();
                let (stop, cancelled) = oneshot::channel();
                let group = group::Plan::capture(self);
                let state = &mut self.picker.as_mut().unwrap().text;
                state.group = group;
                let refresh = state.refresh_pane.zip(state.refresh_anchor.clone());
                state.range = Some(range.clone());
                state.stop = Some(stop);
                state.task = Some(ctx.spawn_background_with_rejection(
                    move |_| {
                        let query = match PaneSearchQuery::with_options(query, options) {
                            Ok(query) => query
                                .with_newest_first(newest_first)
                                .with_find_page(find_page),
                            Err(error) => return Message::PaneText(Action::Invalid(epoch, error)),
                        };
                        Message::PaneText(
                            match wait_for_query(
                                scan(targets, query, range, refresh),
                                Some(cancelled),
                            ) {
                                Some(report) => Action::Ready(epoch, report),
                                None => Action::Unavailable(epoch),
                            },
                        )
                    },
                    Message::PaneText(Action::Unavailable(epoch)),
                ));
            }
            Action::Ready(_, mut report) => {
                picker.text.task.take();
                picker.text.stop.take();
                if let Some(range) = &picker.text.range {
                    let count = report.rows.len();
                    if let Some(plan) = &mut report.watch {
                        plan.panes.retain(|p| range.still_in_scope(p.pane));
                    }
                    report.rows.retain(|row| range.still_in_scope(row.pane));
                    report.closed += count - report.rows.len();
                }
                picker.selected = picker.text.set_report(report);
                let reopen = picker.text.reopen_list.take();
                if let Some(row) = picker.text.rows.get(picker.selected)
                    && (picker.text.scope == Scope::Pane || reopen == Some(row.pane))
                    && row.total > 1
                {
                    let index = picker
                        .text
                        .initial_match
                        .take()
                        .unwrap_or_else(|| row.anchor.index())
                        .min(row.total - 1);
                    picker.text.list = Some(MatchList::default());
                    self.preview_text_at(index, ctx);
                    return;
                }
                self.announce_text_selection();
            }
            Action::Invalid(_, error) => {
                picker.text.cancel();
                picker.text.status =
                    format!("Invalid regex — {error}. Edit the pattern or turn off Regex.");
                self.announce_text_selection();
            }
            Action::Unavailable(_) => {
                picker.text.cancel();
                picker.text.status = "Search is unavailable. Refresh to try again.".into();
                self.announce_text_selection();
                self.focus_picker_input(0, ctx);
            }
            Action::Stepped(_, pane, result) => {
                picker.text.task.take();
                picker.text.stop.take();
                if let Some(PaneSearchBatch { index, mut hits }) = result
                    && picker
                        .text
                        .range
                        .as_ref()
                        .is_some_and(|r| r.still_in_scope(pane))
                    && let Some(row) = picker.text.rows.iter_mut().find(|row| row.pane == pane)
                {
                    if let Some(list) = &mut picker.text.list {
                        if !list.load(row, hits, index) {
                            self.stale_text_result(pane);
                            return;
                        }
                    } else if let Some(hit) = hits.pop() {
                        (row.excerpt, row.anchor) = hit;
                    }
                    self.announce_text_selection();
                } else {
                    self.stale_text_result(pane);
                }
            }
            Action::Copy(_, pane, index) => self.copy_text_match(Some((pane, index)), ctx),
            Action::ContextSize(_, radius) => self.resize_text_context(Some(radius), ctx),
            Action::Context(
                _,
                ContextAction {
                    pane,
                    index,
                    radius,
                    text,
                    comparison,
                },
            ) => {
                if picker.text.context_from.is_none()
                    || picker.text.context_radius != radius
                    || picker.text.task.is_some()
                    || picker.text.revealing
                    || !picker
                        .text_selection()
                        .is_some_and(|row| row.pane == pane && row.anchor.index() == index)
                {
                    return;
                }
                let notice = match comparison {
                    None if w11term::clipboard::write(&text).is_ok() => "Surrounding lines copied",
                    None => "Could not copy surrounding lines",
                    Some(_) if comparison_blocked => "Finish the active review or dialog first.",
                    Some((target, operation)) => {
                        let label = format!("Search context · Pane {pane} · Match {}", index + 1);
                        match self
                            .pane_text
                            .apply_excerpt(Some(target), operation, label, text)
                        {
                            Err(reason) => reason,
                            Ok(pane_text::ExcerptResult::Pinned(status)) => {
                                self.export.status = Some(status);
                                "Surrounding lines pinned"
                            }
                            Ok(pane_text::ExcerptResult::Compare(read)) => {
                                picker.text.copy_notice = None;
                                let Some(picker) = self.picker.take() else {
                                    return;
                                };
                                self.keyboard.set_picker(None);
                                let prior = Box::new(TextReturn {
                                    active: self.tabs.active_id(),
                                    origin,
                                    picker,
                                });
                                self.inspect_search_context(prior, read, ctx);
                                return;
                            }
                        }
                    }
                };
                picker.text.copy_notice = Some(notice);
                self.announce_text_selection();
                self.focus_picker_input(0, ctx);
            }
            Action::Choose(_, pane, index) => {
                if picker.text.task.is_some() {
                    return;
                }
                picker.text.copy_notice = None;
                let Some(range) = picker.text.range.clone() else {
                    return;
                };
                let query = picker.query.clone();
                let Some(row) = picker.choose_text_row(pane, index) else {
                    return;
                };
                let anchor = row.anchor.clone();
                let window = row.window;
                let source = self.registry.window_id();
                if window != source {
                    let lease = Arc::new(());
                    let (stop, cancelled) = oneshot::channel();
                    let (reply, receiver) = oneshot::channel();
                    let request = Arc::new(RemoteReveal {
                        epoch,
                        pane,
                        range,
                        query,
                        anchor,
                        options: picker.text.options,
                        lease: Arc::downgrade(&lease),
                        reply: Mutex::new(Some(reply)),
                    });
                    let task = ctx.spawn_background_with_rejection(
                        move |_| {
                            let accepted = wait_for_query(
                                reveal_confirmed(receiver, PANE_TIMEOUT + Duration::from_secs(2)),
                                Some(cancelled),
                            )
                            .unwrap_or(false);
                            Message::PaneText(Action::RemoteFinished(epoch, pane, accepted))
                        },
                        Message::PaneText(Action::RemoteFinished(epoch, pane, false)),
                    );
                    if task.status() != ComponentTaskStatus::Rejected {
                        // An unavailable destination drops the reply sender.
                        tab_windows::send_to_window(window, Message::StartRemoteText(request));
                    }
                    picker.text.stop = Some(stop);
                    picker.text.remote_lease = Some(lease);
                    picker.text.revealing = true;
                    picker.text.status = "Opening match…".into();
                    picker.text.task = Some(task);
                    return;
                }
                let Some((input, screen)) =
                    self.scoped_text_target(pane, &range, true)
                        .map(|(_, live)| {
                            (
                                live.session.input.clone(),
                                ScreenId::from(live.session.frames.load().as_ref()),
                            )
                        })
                else {
                    self.stale_text_result(pane);
                    self.focus_picker_input(0, ctx);
                    return;
                };
                let (reply, receiver) = oneshot::channel();
                let (stop, cancelled) = oneshot::channel();
                let task = ctx.spawn_background_with_rejection(
                    move |_| {
                        let accepted = wait_for_query(
                            reveal_confirmed(receiver, PANE_TIMEOUT),
                            Some(cancelled),
                        )
                        .unwrap_or(false);
                        Message::PaneText(Action::Revealed(epoch, pane, screen, accepted))
                    },
                    Message::PaneText(Action::Unavailable(epoch)),
                );
                if task.status() != ComponentTaskStatus::Rejected {
                    let _ = input.send(Command::SearchReveal {
                        query,
                        anchor,
                        reply,
                    });
                }
                let state = &mut self.picker.as_mut().unwrap().text;
                state.stop = Some(stop);
                state.revealing = true;
                state.status = "Opening match…".into();
                state.task = Some(task);
            }
            Action::Revealed(_, pane, screen, accepted) => {
                picker.text.revealing = false;
                picker.text.stop.take();
                picker.text.task.take();
                let query = picker.query.clone();
                let options = picker.text.options;
                let Some(range) = picker.text.range.clone() else {
                    return;
                };
                let Some(id) = self
                    .scoped_text_target(pane, &range, true)
                    .filter(|(_, live)| {
                        ScreenId::from(live.session.frames.load().as_ref()) == screen
                    })
                    .map(|(id, _)| id)
                    .filter(|_| accepted)
                else {
                    self.stale_text_result(pane);
                    self.focus_picker_input(0, ctx);
                    return;
                };
                self.open_text_match(id, query, options, ctx);
            }
            Action::RemoteFinished(_, pane, accepted) => {
                if picker.text.remote_lease.is_none() {
                    return;
                }
                picker.text.cancel();
                if accepted {
                    self.picker.take();
                    self.keyboard.set_picker(None);
                    self.sync_ime_surface();
                } else {
                    self.stale_text_result(pane);
                    self.focus_picker_input(0, ctx);
                }
            }
        }
    }

    pub(super) fn restore_saved_pane_search(
        &mut self,
        prior: TextReturn,
        search: Option<w11term::search::saved::Query>,
        ctx: &ComponentContext<Self>,
    ) {
        self.keyboard.set_picker(None);
        self.resume_text_picker(prior, ctx);
        let Some(picker) = &mut self.picker else {
            self.activate(ctx);
            return;
        };
        if let Some(search) = search {
            // A saved query never changes scope, the originating login or sort order.
            picker.text.context_from = None;
            picker.text.options = search.options;
            self.edit_text_query(search.query, ctx);
        }
    }

    fn open_text_match(
        &mut self,
        id: TabId,
        query: String,
        options: SearchOptions,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::Terminal(live)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) else {
            return;
        };
        live.find.epoch += 1;
        live.find.open = true;
        live.find.history.reset(false);
        live.find.query = query;
        live.find.sensitive = options.sensitive;
        live.find.regex = options.regex;
        live.find.whole_word = options.whole_word;
        live.find.pending = false;
        self.tabs.select(id);
        self.sync_selection(ctx);
        self.activate(ctx);
    }

    fn remote_text_target(&self, request: &RemoteReveal) -> Option<(TabId, &LiveTab)> {
        if !request.pending()
            || self.picker.is_some()
            || self.incoming.is_some()
            || self.existing_destination_blocked()
        {
            return None;
        }
        self.scoped_text_target(request.pane, &request.range, false)
    }

    pub(in crate::app) fn start_remote_text(
        &mut self,
        request: Arc<RemoteReveal>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.remote_text_reveal.is_some() {
            request.complete(false);
            return;
        }
        let Some((_, live)) = self.remote_text_target(&request) else {
            request.complete(false);
            return;
        };
        let screen = ScreenId::from(live.session.frames.load().as_ref());
        let input = live.session.input.clone();
        let (reply, receiver) = oneshot::channel();
        let rejected = Message::FinishRemoteText(request.clone(), None);
        let pending = request.clone();
        self.remote_text_reveal = Some(request.epoch);
        let task = ctx.spawn_background_with_rejection(
            move |_| {
                let accepted =
                    wait_for_query(reveal_confirmed(receiver, PANE_TIMEOUT), None).unwrap_or(false);
                Message::FinishRemoteText(pending, accepted.then_some(screen))
            },
            rejected,
        );
        if task.status() != ComponentTaskStatus::Rejected {
            let _ = input.send(Command::SearchReveal {
                query: request.query.clone(),
                anchor: request.anchor.clone(),
                reply,
            });
        }
    }

    pub(in crate::app) fn finish_remote_text(
        &mut self,
        request: Arc<RemoteReveal>,
        screen: Option<ScreenId>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.remote_text_reveal != Some(request.epoch) {
            return;
        }
        self.remote_text_reveal = None;
        let target = screen.and_then(|screen| {
            let (id, live) = self.remote_text_target(&request)?;
            (ScreenId::from(live.session.frames.load().as_ref()) == screen).then_some(id)
        });
        let accepted = if let Some((id, hwnd)) = target.zip(self.keyboard.hwnd()) {
            self.open_text_match(id, request.query.clone(), request.options, ctx);
            tab_windows::foreground(hwnd);
            true
        } else {
            false
        };
        request.complete(accepted);
    }

    fn scoped_text_target(
        &self,
        pane: u64,
        range: &SearchRange,
        local: bool,
    ) -> Option<(TabId, &LiveTab)> {
        let (id, live) = self.search_target(pane)?;
        if let SearchRange::Pane(expected) = range
            && self.paste_origin() != Some(*expected)
        {
            return None;
        }
        if let SearchRange::Address(panes) = range
            && !panes.matches_target(
                pane,
                &live.source,
                live.session.frames.load().connection_generation,
            )
        {
            return None;
        }
        // Splits can move and profiles can be renamed while a result is on screen.
        let key = live_profile_key(live);
        range
            .includes(
                pane,
                local,
                self.tabs.group_id(id)?,
                key.as_ref()
                    .map(|(name, endpoint)| (*name, endpoint.as_deref())),
            )
            .then_some((id, live))
    }

    pub(super) fn search_target(&self, pane: u64) -> Option<(TabId, &LiveTab)> {
        let id = self.tab_for_pane(pane)?;
        let Page::Terminal(live) = &self.tabs.get(id)?.page else {
            return None;
        };
        let transferring = self.outgoing.as_ref().is_some_and(|transfer| {
            self.tabs
                .group_id(id)
                .is_some_and(|group| transfer.includes_group(group))
        });
        (!transferring
            && !live.device_busy
            && !live.browsing_sessions()
            && live.session.prompts.current().is_none())
        .then_some((id, live))
    }

    fn stale_text_result(&mut self, pane: u64) {
        let picker = self.picker.as_mut().unwrap();
        picker.text.context_from = None;
        picker.text.list = None;
        picker.text.rows.retain(|row| row.pane != pane);
        picker.text.group = group::Plan::default();
        picker.move_by(0);
        picker.text.status =
            "The match changed or the pane is unavailable. Refresh to search again.".into();
        self.announce_text_selection();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrence_navigation_wraps_inside_one_pane() {
        assert_eq!(adjacent_hit(0, 0, false), None);
        assert_eq!(adjacent_hit(0, 1, true), None);
        assert_eq!(adjacent_hit(0, 3, true), Some(2));
        assert_eq!(adjacent_hit(2, 3, false), Some(0));
        assert_eq!(adjacent_hit(1, 3, true), Some(0));
        assert_eq!(adjacent_hit(1, 3, false), Some(2));
    }

    #[test]
    fn a_late_selection_cannot_replace_an_edit_a_clear_or_a_new_scope() {
        let mut search = Results::default();
        assert!(search.can_seed_selection());
        search.revealing = true;
        assert!(!search.can_seed_selection());
        search.revealing = false;
        search.epoch = NEXT_QUERY.fetch_add(1, Ordering::Relaxed);
        assert!(!search.can_seed_selection());
    }

    #[test]
    fn widening_find_uses_only_visible_options_and_the_latest_edit() {
        let mut find = Find {
            query: "fleet[.]雪".into(),
            sensitive: true,
            regex: true,
            whole_word: true,
            pending: true,
            ..Default::default()
        };
        let mut search = Results::default();
        assert_eq!(search.inherit_open_find(&find), None);
        assert_eq!(search.options, SearchOptions::default());
        find.open = true;
        assert_eq!(
            search.inherit_open_find(&find).as_deref(),
            Some("fleet[.]雪")
        );
        assert_eq!(search.options, find.options());
        assert!(find.pending);
    }

    #[test]
    fn text_scope_treats_tab_numbers_as_local_to_the_window() {
        for (range, expected) in [
            (SearchRange::All, [true, true, true]),
            (SearchRange::Window, [true, true, false]),
            (SearchRange::Tab(4), [true, false, false]),
        ] {
            assert_eq!(
                [
                    range.includes(7, true, 4, None),
                    range.includes(7, true, 5, None),
                    range.includes(7, false, 4, None),
                ],
                expected
            );
        }
    }

    #[test]
    fn profile_scope_requires_a_matching_name_backend_and_ssh_address() {
        let range = SearchRange::Profile {
            name: "Prod | SSH".into(),
            endpoint: Some("qa@host:22".into()),
        };
        for local in [true, false] {
            let accepts = |key| range.includes(8, local, 7, key);
            assert!(accepts(Some(("Prod | SSH", Some("qa@host:22")))));
            assert!(!accepts(Some(("Prod", Some("qa@host:22")))));
            assert!(!accepts(Some(("Prod | SSH", Some("qa@host:2222")))));
            assert!(!accepts(Some(("Prod | SSH", None))));
            assert!(!accepts(None));
        }
        let local = SearchRange::Profile {
            name: "pwsh".into(),
            endpoint: None,
        };
        assert!(local.includes(8, false, 2, Some(("pwsh", None))));
        assert!(!local.includes(8, true, 2, Some(("pwsh", Some("qa@host:22")))));
    }

    #[test]
    fn pane_scope_excludes_siblings_other_tabs_and_other_windows() {
        let range = SearchRange::Pane(clipboard_paste::Origin {
            pane: 7,
            group: 4,
            connection: 1,
        });
        assert!(range.includes(7, true, 4, None));
        assert!(!range.includes(8, true, 4, None));
        assert!(!range.includes(7, true, 5, None));
        assert!(!range.includes(7, false, 4, None));
        assert!(!range.still_in_scope(8));
    }

    #[test]
    fn search_scope_order_tracks_the_active_source_and_keeps_the_selected_scope() {
        assert_eq!(Scope::All.available(false, false, false), SCOPES[..4]);
        assert_eq!(Scope::All.available(true, false, false), SCOPES[..6]);
        assert_eq!(Scope::All.available(true, true, false), SCOPES[..7]);
        assert_eq!(Scope::All.available(true, true, true), SCOPES);
        let retained = Scope::Address.available(false, false, false);
        assert_eq!(retained[4], (Scope::Address, "This SSH address"));
        assert_eq!(retained.len(), 5);
        let local = Scope::All.available(false, true, false);
        assert_eq!(Scope::Profile.index(&local), 4);
        assert_eq!(Scope::Profile.available(false, false, false), local);
        let reported = Scope::All.available(false, false, true);
        assert_eq!(Scope::Folder.index(&reported), 4);
        assert_eq!(Scope::Folder.available(false, false, false), reported);
    }

    #[test]
    fn login_search_rechecks_both_panes_and_stops_with_the_transport() {
        let (tx, members) = watch::channel(Arc::new(SshTransport {
            id: 90,
            pane_ids: [1, 2].into(),
        }));
        let range = SearchRange::Login { origin: 1, members };
        assert!(range.includes(2, false, 5, None));
        assert!(!range.includes(3, true, 5, None));
        tx.send_modify(|login| Arc::make_mut(login).pane_ids = [1, 3].into());
        assert!(!range.includes(2, true, 5, None));
        tx.send_modify(|login| Arc::make_mut(login).pane_ids = [2, 3].into());
        assert!(!range.includes(2, false, 5, None));
        tx.send_modify(|login| Arc::make_mut(login).pane_ids = [1, 2].into());
        drop(tx);
        assert!(!range.includes(2, true, 5, None));
    }

    #[tokio::test(start_paused = true)]
    async fn stalled_panes_release_their_requests_and_allow_the_remaining_pane_to_report() {
        let (input, mut commands) = mpsc::unbounded_channel();
        let targets = (0..=PARALLEL_PANES)
            .map(|order| Target {
                pane: order as u64,
                watch: None,
                window: 1,
                order,
                caption: String::new(),
                input: input.clone(),
            })
            .collect();
        let scanning =
            tokio::spawn(
                async move { scan(targets, "needle".into(), SearchRange::All, None).await },
            );
        let mut stalled = vec![];
        for _ in 0..PARALLEL_PANES {
            let Some(Command::SearchPreview { reply, .. }) = commands.recv().await else {
                panic!("expected a scrollback preview");
            };
            stalled.push(reply);
        }
        assert!(commands.try_recv().is_err());
        tokio::time::advance(PANE_TIMEOUT).await;
        let Some(Command::SearchPreview { reply, .. }) = commands.recv().await else {
            panic!("the next pane should be searched after a worker times out");
        };
        assert!(stalled.iter().all(oneshot::Sender::is_closed));
        reply
            .send(PaneSearchPreview {
                updating: true,
                ..Default::default()
            })
            .unwrap();
        let report = scanning.await.unwrap();
        assert_eq!(report.closed, PARALLEL_PANES);
        assert_eq!(report.updating, 1);
    }
}
