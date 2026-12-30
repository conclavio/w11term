use super::{host_groups::FailedLogin, *};
use std::{fmt::Write as _, io::Write as _};
use w11term::events::{NoticeTarget, NotificationChoice, SshAttemptOutcome, SshLoginResult};

mod filter;
mod group_output;
mod navigation;
pub(super) mod output;
mod picker;
mod timestamp;
pub(super) use navigation::{FocusTarget, ReadTarget};

pub(super) const LONG_COMMANDS: &str = "Notify for long commands";
pub(super) use w11term::events::CommandNotification;
pub(super) const COMMAND_RULES: [(CommandNotification, &str); 2] = [
    (CommandNotification::Long, "long-command-notifications"),
    (CommandNotification::Failed, "failed-command-notifications"),
];

pub(super) fn command_rule_label(rule: CommandNotification) -> &'static str {
    match rule {
        CommandNotification::Long => LONG_COMMANDS,
        CommandNotification::Failed => "Notify for failed commands",
    }
}

pub(super) fn command_toggle(label: &str) -> Option<(CommandNotification, bool)> {
    COMMAND_RULES.into_iter().find_map(|(rule, _)| {
        notification_toggle(label, command_rule_label(rule)).map(|enabled| (rule, enabled))
    })
}

pub(super) const SSH_DISCONNECTS: &str = "Notify on SSH disconnect";

fn notice_tab(
    target: NoticeTarget,
    group_for_pane: impl FnOnce(u64) -> Option<TabId>,
) -> Option<TabId> {
    match navigation::source(target) {
        navigation::SourceId::Pane(pane) => group_for_pane(pane),
        navigation::SourceId::Group(tab) => Some(tab),
    }
}

#[derive(Default)]
pub(super) struct UnreadCounts {
    pub(super) tabs: BTreeMap<TabId, usize>,
    pub(super) panes: BTreeMap<u64, usize>,
}

fn unread_counts(
    targets: impl IntoIterator<Item = NoticeTarget>,
    group_for_pane: impl Fn(u64) -> Option<TabId>,
) -> UnreadCounts {
    let mut counts = UnreadCounts::default();
    for target in targets {
        if let Some(tab) = notice_tab(target, |pane| {
            let group = group_for_pane(pane)?;
            *counts.panes.entry(pane).or_default() += 1;
            Some(group)
        }) {
            *counts.tabs.entry(tab).or_default() += 1;
        }
    }
    counts
}

pub(super) fn notification_toggle(label: &str, name: &str) -> Option<bool> {
    match label.strip_prefix(name)? {
        ": Off" => Some(true),
        ": On" => Some(false),
        _ => None,
    }
}

pub(super) fn set_command_notification(
    origin: Option<clipboard_paste::Origin>,
    rule: CommandNotification,
    enabled: bool,
) -> Message {
    origin.map_or(Message::ControlIdle, |origin| {
        Message::Attention(Action::CommandNotification(origin, rule, enabled))
    })
}

pub(super) fn ssh_disconnects(live: &LiveTab) -> Option<bool> {
    matches!(live.source, Source::Ssh(_))
        .then(|| live.session.events.ssh_disconnect_notifications())
}

pub(super) fn ssh_disconnect_item(enabled: bool) -> MenuItem {
    state_menu_item(
        "ssh-disconnect-notifications",
        SSH_DISCONNECTS,
        Some(enabled),
    )
}

pub(super) fn set_ssh_disconnects(pane: Option<u64>, enabled: bool) -> Message {
    pane.map_or(Message::ControlIdle, |pane| {
        Message::Attention(Action::SshDisconnects(pane, enabled))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InboxScope {
    Window,
    Tab(TabId),
    Pane(u64),
}

pub(super) fn open_pane(pane: u64) -> Message {
    Message::Attention(Action::Open(InboxScope::Pane(pane)))
}

pub enum Action {
    Open(InboxScope),
    WatchCommand(bool),
    WatchOutput(output::Offer, output::Choice),
    CommandNotification(clipboard_paste::Origin, CommandNotification, bool),
    SshDisconnects(u64, bool),
    Visit {
        pane: u64,
        sequence: u64,
    },
    VisitTransfer {
        pane: u64,
        sequence: u64,
    },
    ShowSavedDownload(NoticeTarget),
    Notification {
        pane: u64,
        sequence: u64,
        choice: NotificationChoice,
    },
    VisitGroup(NoticeTarget, Option<u64>),
    CopyMessage(InboxScope, u64, NoticeTarget),
    SetUnread {
        scope: InboxScope,
        target: NoticeTarget,
        arrival: u64,
        unread: bool,
    },
    ViewGroupOutput(NoticeTarget),
    BackFromGroupOutput(NoticeTarget),
    ViewCommand {
        arrival: u64,
        pane: u64,
        sequence: u64,
    },
    ViewLoginResults(NoticeTarget),
    BackFromLoginResults(NoticeTarget),
    VisitLoginPane {
        target: NoticeTarget,
        pane: u64,
    },
    ExportLoginReport(NoticeTarget, LoginReportAction),
    ReviewLoginReconnect(NoticeTarget),
    FinishLoginReconnect {
        target: NoticeTarget,
        offered: Arc<[FailedLogin]>,
        reconnect: bool,
    },
    Filter(InboxScope, String),
    UnreadOnly(InboxScope, bool),
    ResetFilters(InboxScope),
    MarkRead(InboxScope, Arc<std::collections::BTreeSet<u64>>),
    Clear,
}

pub enum LoginReportAction {
    Copy,
    Save,
}

pub(super) struct AttentionState {
    visit: Arc<()>,
    scope: InboxScope,
    page: AttentionPage,
    filter: filter::Filter,
    row_menus: RefCell<BTreeMap<u64, Callback<String>>>,
}

#[derive(Clone)]
pub(super) enum HistoryReturn {
    Inbox {
        tab: TabId,
        visit: std::sync::Weak<()>,
    },
    Search {
        origin: TabId,
        arrival: u64,
        target: NoticeTarget,
        query: String,
        preview: bool,
    },
}

impl HistoryReturn {
    pub(super) fn available(&self) -> bool {
        match self {
            Self::Inbox { visit, .. } => visit.strong_count() > 0,
            Self::Search { .. } => true,
        }
    }
}

const MARK_READ: &str = "Mark as read";
const MARK_UNREAD: &str = "Mark as unread";
const COPY_MESSAGE: &str = "Copy message";

impl AttentionState {
    pub(super) fn back_message(&self) -> Option<Message> {
        Some(Message::Attention(match &self.page {
            AttentionPage::Inbox => return None,
            AttentionPage::GroupOutput(view) => Action::BackFromGroupOutput(view.target),
            AttentionPage::Logins { target, .. } => Action::BackFromLoginResults(*target),
            AttentionPage::Reconnect { target, offered } => Action::FinishLoginReconnect {
                target: *target,
                offered: offered.clone(),
                reconnect: false,
            },
        }))
    }

    fn row_menu(
        &self,
        arrival: u64,
        target: NoticeTarget,
        unread: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Menu {
        // Preserve an open flyout when another notice arrives. The callback
        // identifies the alert the user saw, even after the list reorders.
        let scope = self.scope;
        let mut menus = self.row_menus.borrow_mut();
        let binding = menus.entry(arrival).or_insert_with(|| {
            ctx.callback(move |label: String| {
                let unread = match label.as_str() {
                    COPY_MESSAGE => {
                        return Message::Attention(Action::CopyMessage(scope, arrival, target));
                    }
                    MARK_READ => false,
                    MARK_UNREAD => true,
                    _ => return Message::ControlIdle,
                };
                Message::Attention(Action::SetUnread {
                    scope,
                    target,
                    arrival,
                    unread,
                })
            })
        });
        Menu::new(
            vec![
                MenuItem::item("read-status", if unread { MARK_READ } else { MARK_UNREAD }),
                MenuItem::item("copy-message", COPY_MESSAGE),
            ],
            binding.clone(),
        )
    }
}

enum AttentionPage {
    Inbox,
    GroupOutput(group_output::MatchView),
    Logins {
        target: NoticeTarget,
        changed: bool,
    },
    Reconnect {
        target: NoticeTarget,
        offered: Arc<[FailedLogin]>,
    },
}

impl TerminalApp {
    fn notice_pane_group(&self, pane: u64) -> Option<TabId> {
        self.tabs
            .entries()
            .iter()
            .find(|entry| entry.value.pane_id() == Some(pane))
            .map(|entry| entry.group_id())
    }

    pub(super) fn unread_counts(&self) -> UnreadCounts {
        unread_counts(self.inbox.unread_targets(), |pane| {
            self.notice_pane_group(pane)
        })
    }

    fn inbox_includes(&self, scope: InboxScope, target: NoticeTarget) -> bool {
        match scope {
            InboxScope::Window => true,
            InboxScope::Pane(pane) => {
                navigation::source(target) == navigation::SourceId::Pane(pane)
                    && self.tab_for_pane(pane).is_some()
            }
            InboxScope::Tab(group) => {
                self.tabs.group_focus(group).is_some()
                    && notice_tab(target, |pane| self.notice_pane_group(pane)) == Some(group)
            }
        }
    }

    pub(super) fn copy_alert_message(&mut self, arrival: u64, target: NoticeTarget) {
        if !self.clipboard.is_open()
            && let Some(message) = self.inbox.arrival_message(arrival, target)
            && let Err(error) =
                w11term::clipboard::write(&w11term::diagnostic_text::approval_text(&message))
        {
            self.window_error = Some(format!("Could not copy alert message. {error:#}"));
        }
    }

    pub(super) fn handle_attention(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        match action {
            Action::SshDisconnects(pane, enabled) => {
                if let Some(AppTab {
                    page: Page::Terminal(live),
                    ..
                }) = self.tabs.active()
                    && live.session.pane_id == pane
                    && matches!(live.source, Source::Ssh(_))
                {
                    live.session
                        .events
                        .set_ssh_disconnect_notifications(enabled);
                }
                return;
            }
            Action::CommandNotification(origin, rule, enabled) => {
                if self.paste_origin() == Some(origin)
                    && let Some(AppTab {
                        page: Page::Terminal(live),
                        ..
                    }) = self.tabs.active()
                {
                    live.session
                        .events
                        .set_command_notification(origin.connection, rule, enabled);
                }
                return;
            }
            Action::WatchOutput(offer, choice) => {
                self.watch_output(offer, choice);
                return;
            }
            Action::WatchCommand(arm) => {
                if let Some(AppTab {
                    page: Page::Terminal(live),
                    ..
                }) = self.tabs.active()
                {
                    live.session.events.set_command_watch(arm);
                }
                return;
            }
            Action::Open(scope) => {
                if matches!(scope, InboxScope::Tab(group) if self.tabs.group_focus(group).is_none())
                    || matches!(scope, InboxScope::Pane(pane) if self.tab_for_pane(pane).is_none())
                {
                    return;
                }
                let state = AttentionState {
                    visit: Arc::new(()),
                    scope,
                    page: AttentionPage::Inbox,
                    filter: Default::default(),
                    row_menus: Default::default(),
                };
                let existing = self
                    .tabs
                    .entries()
                    .iter()
                    .find(|entry| matches!(entry.value.page, Page::Attention(_)))
                    .map(|entry| entry.id);
                if let Some(id) = existing {
                    if let Some(Page::Attention(page)) =
                        self.tabs.get_mut(id).map(|tab| &mut tab.page)
                    {
                        *page = state;
                    }
                    self.tabs.select(id);
                } else {
                    self.tabs.insert(AppTab {
                        label: "Attention inbox".into(),
                        page: Page::Attention(state),
                    });
                }
            }
            Action::Visit { pane, sequence } => {
                let Some(id) = self.tab_for_pane(pane) else {
                    return;
                };
                let Some(notice) = self.inbox.read_pane_notice(pane, sequence) else {
                    return;
                };
                self.tabs.select(id);
                if let Some((generation, location)) = notice.matched_line
                    && let Some(Page::Terminal(tab)) = self.tabs.get(id).map(|tab| &tab.page)
                {
                    let _ = tab
                        .session
                        .input
                        .send(Command::RevealMatch(generation, location));
                }
                if matches!(self.tabs.get(id), Some(AppTab { page: Page::Terminal(live), .. }) if live.find.open)
                {
                    self.find(true, None, ctx);
                }
            }
            Action::VisitTransfer { pane, sequence } => {
                let Some(id) = self.tab_for_pane(pane) else {
                    return;
                };
                if !self
                    .inbox
                    .mark_target_read(NoticeTarget::SftpTransfer { pane, sequence })
                {
                    return;
                }
                self.tabs.select(id);
                self.file_action(FileAction::ShowTransfer(pane), ctx);
            }
            Action::ShowSavedDownload(target) => {
                if let Some(saved) = self.inbox.read_saved_download(target) {
                    explorer::show_download(saved, ctx);
                }
                return;
            }
            Action::Notification {
                pane,
                sequence,
                choice,
            } => {
                let Some(id) = self.tab_for_pane(pane) else {
                    return;
                };
                let Some(Page::Terminal(tab)) = self.tabs.get(id).map(|tab| &tab.page) else {
                    return;
                };
                let Some(response) = tab.session.events.act_on_notification(sequence, choice)
                else {
                    return;
                };
                let focus = response.focus;
                if !response.wire.is_empty() {
                    let _ = tab.session.input.send(Command::NotificationReply(response));
                }
                if !focus {
                    return;
                }
                self.tabs.select(id);
                if matches!(self.tabs.get(id), Some(AppTab { page: Page::Terminal(live), .. }) if live.find.open)
                {
                    self.find(true, None, ctx);
                }
            }
            Action::CopyMessage(scope, arrival, target) => {
                if self.active_inbox_scope() == Some(scope) && self.inbox_includes(scope, target) {
                    self.copy_alert_message(arrival, target);
                }
                return;
            }
            Action::SetUnread {
                scope,
                target,
                arrival,
                unread,
            } => {
                if self.active_inbox_scope() == Some(scope) && self.inbox_includes(scope, target) {
                    self.inbox.set_arrival_unread(arrival, target, unread);
                }
                return;
            }
            Action::VisitGroup(target, arrival) => match target {
                NoticeTarget::GroupRun { tab, submission }
                | NoticeTarget::GroupCanary { tab, submission }
                | NoticeTarget::GroupOutputMissing { tab, submission }
                | NoticeTarget::GroupOutput {
                    tab, submission, ..
                } if self.group_run_retained(tab, submission)
                    && (matches!(self.active_attention(), Some(AttentionPage::GroupOutput(output))
                        if output.target == target)
                        || arrival.is_some_and(|id| {
                            self.inbox.set_arrival_unread(id, target, false)
                        })) =>
                {
                    self.show_group_run(tab, submission);
                }
                NoticeTarget::GroupLogins { tab, .. }
                    if matches!(
                        self.tabs.get(tab).map(|entry| &entry.page),
                        Some(Page::HostGroup(_))
                    ) && arrival
                        .is_some_and(|id| self.inbox.set_arrival_unread(id, target, false)) =>
                {
                    self.tabs.select(tab);
                }
                NoticeTarget::GroupHealthWatch { tab, watch }
                    if self.group_health_watch_retained(tab, watch)
                        && arrival
                            .is_some_and(|id| self.inbox.set_arrival_unread(id, target, false)) =>
                {
                    self.show_group_health_watch_alert(tab, watch);
                    self.tabs.select(tab);
                }
                _ => return,
            },
            Action::ViewGroupOutput(target) => self.open_group_output_match(target),
            Action::BackFromGroupOutput(target) => {
                if matches!(self.active_attention(), Some(AttentionPage::GroupOutput(output)) if output.target == target)
                {
                    self.set_attention(AttentionPage::Inbox);
                }
                return;
            }
            Action::ViewCommand {
                arrival,
                pane,
                sequence,
            } => {
                let target = NoticeTarget::Pane { pane, sequence };
                if let Some(tab) = self.tabs.active_id()
                    && let Some(Page::Attention(state)) = self.tabs.get(tab).map(|t| &t.page)
                    && self.active_inbox_includes(target)
                    && let Some(link) = self.inbox.arrival_command(arrival, target)
                    && self.open_alert_history(
                        pane,
                        link,
                        HistoryReturn::Inbox {
                            tab,
                            visit: Arc::downgrade(&state.visit),
                        },
                        ctx,
                    )
                {
                    self.inbox.set_arrival_unread(arrival, target, false);
                }
                return;
            }
            Action::ViewLoginResults(target) => {
                if self.active_inbox_includes(target)
                    && self.inbox.group_login_notice(target).is_some()
                    && self.inbox.mark_target_read(target)
                {
                    self.set_attention(AttentionPage::Logins {
                        target,
                        changed: false,
                    });
                }
                return;
            }
            Action::BackFromLoginResults(target) => {
                if self.viewing_login_results(target) {
                    self.set_attention(AttentionPage::Inbox);
                }
                return;
            }
            Action::VisitLoginPane { target, pane } => {
                if self.viewing_login_results(target)
                    && self
                        .inbox
                        .group_login_notice(target)
                        .and_then(|row| row.login_results)
                        .is_some_and(|results| results.iter().any(|result| result.pane == pane))
                    && let Some(id) = self.tab_for_pane(pane)
                {
                    self.tabs.select(id);
                } else {
                    return;
                }
            }
            Action::ExportLoginReport(target, action) => {
                self.export_login_report(target, action, ctx);
                return;
            }
            Action::ReviewLoginReconnect(target) => {
                if self.viewing_login_results(target) {
                    let offered = self.eligible_login_reconnects(target);
                    if offered.is_empty() {
                        self.set_attention(AttentionPage::Logins {
                            target,
                            changed: true,
                        });
                    } else {
                        self.set_attention(AttentionPage::Reconnect {
                            target,
                            offered: offered.into(),
                        });
                    }
                }
                return;
            }
            Action::FinishLoginReconnect {
                target,
                offered,
                reconnect,
            } => {
                if !self.finish_login_reconnect(target, &offered, reconnect) {
                    return;
                }
            }
            Action::Filter(scope, query) => {
                if let Some(filter) = self.inbox_filter_mut(scope) {
                    filter.query = query;
                }
                return;
            }
            Action::UnreadOnly(scope, enabled) => {
                if let Some(filter) = self.inbox_filter_mut(scope) {
                    filter.unread_only = enabled;
                }
                return;
            }
            Action::ResetFilters(scope) => {
                if let Some(filter) = self.inbox_filter_mut(scope) {
                    *filter = Default::default();
                }
                return;
            }
            Action::MarkRead(scope, displayed) => {
                if self.active_inbox_scope() == Some(scope) {
                    self.inbox.mark_notices_read(|row| {
                        displayed.contains(&row.arrival_id())
                            && self.inbox_includes(scope, row.target)
                    });
                }
                return;
            }
            Action::Clear => {
                if self
                    .inbox_filter_mut(InboxScope::Window)
                    .is_some_and(|filter| !filter.active())
                {
                    self.inbox.clear();
                }
                return;
            }
        }
        self.sync_selection(ctx);
        self.activate(ctx);
    }

    pub(super) fn inbox_button(&self, ctx: &ViewContext<Self>) -> View {
        let unread = self.inbox.unread_count();
        let name = format!("Attention inbox, {unread} unread");
        let icon = FontIcon::new().glyph("\u{e7e7}");
        let content: View = if unread == 0 {
            icon.into()
        } else {
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(3.0)
                .children((
                    icon,
                    TextBlock::new()
                        .vertical_alignment(VerticalAlignment::Center)
                        .font_size(11.0)
                        .text(if unread > 9 {
                            "9+".into()
                        } else {
                            unread.to_string()
                        }),
                ))
        };
        title_tools::button(&name)
            .width(title_tools::INBOX_WIDTH)
            .on_click(ctx.callback(|_| Message::Attention(Action::Open(InboxScope::Window))))
            .content(content)
            .tooltip_with(title_tools::below(name))
    }

    pub(super) fn attention_view(&self, state: &AttentionState, ctx: &ViewContext<Self>) -> View {
        match &state.page {
            AttentionPage::Inbox => {}
            AttentionPage::GroupOutput(output) => return self.group_output_match_view(output, ctx),
            AttentionPage::Logins { target, changed } => {
                return self.login_results_view(*target, *changed, ctx);
            }
            AttentionPage::Reconnect { target, offered } => {
                return self.login_reconnect_view(*target, offered, ctx);
            }
        }
        let scope = state.scope;
        let mut rows = self.inbox.rows();
        rows.retain(|row| self.inbox_includes(scope, row.target));
        let total = rows.len();
        let filtered = state.filter.active();
        if filtered {
            let query = command_palette::query::Query::alerts(&state.filter.query);
            rows.retain(|row| {
                (!state.filter.unread_only || row.unread)
                    && (query.is_empty()
                        || query.matches_alert(row, self.alert_source(row.target, &row.source)))
            });
        }
        let visible: std::collections::BTreeSet<_> =
            rows.iter().map(|row| row.arrival_id()).collect();
        state
            .row_menus
            .borrow_mut()
            .retain(|id, _| visible.contains(id));
        let displayed: Arc<std::collections::BTreeSet<_>> = Arc::new(
            rows.iter()
                .filter(|row| row.unread)
                .map(|row| row.arrival_id())
                .collect(),
        );
        let content = if rows.is_empty() {
            TextBlock::new()
                .text(match scope {
                    _ if filtered && total > 0 => "No matching alerts",
                    InboxScope::Window => "No bells or notifications",
                    InboxScope::Tab(_) => "No alerts for this tab",
                    InboxScope::Pane(_) => "No alerts for this pane",
                })
                .into()
        } else {
            let today = chrono::Local::now().date_naive();
            ScrollViewer::new().content(StackPanel::new().spacing(4.0).keyed_children(
                rows.iter().map(|row| {
                    let status = if row.unread { "Unread" } else { "Read" };
                    let arrival = row.arrival_id();
                    let menu = state.row_menu(arrival, row.target, row.unread, ctx);
                    let (pane, sequence, transfer) = match row.target {
                        NoticeTarget::Pane { pane, sequence } => (pane, sequence, false),
                        NoticeTarget::SftpTransfer { pane, sequence } => (pane, sequence, true),
                        target @ (NoticeTarget::GroupRun { tab, .. }
                        | NoticeTarget::GroupCanary { tab, .. }
                        | NoticeTarget::GroupOutput { tab, .. }
                        | NoticeTarget::GroupOutputMissing { tab, .. }
                        | NoticeTarget::GroupLogins { tab, .. }
                        | NoticeTarget::GroupHealthWatch { tab, .. }) => {
                            let (enabled, detail) = match target {
                                NoticeTarget::GroupRun { submission, .. }
                                | NoticeTarget::GroupCanary { submission, .. }
                                | NoticeTarget::GroupOutputMissing { submission, .. }
                                | NoticeTarget::GroupOutput { submission, .. } => {
                                    let enabled = self.group_run_retained(tab, submission);
                                    let expired = if enabled {
                                        ""
                                    } else {
                                        " (results unavailable)"
                                    };
                                    (enabled, format!(" · Run {submission}{expired}"))
                                }
                                NoticeTarget::GroupLogins { .. } => {
                                    let enabled = matches!(
                                        self.tabs.get(tab).map(|entry| &entry.page),
                                        Some(Page::HostGroup(_))
                                    );
                                    let detail = if enabled { "" } else { " (closed)" };
                                    (enabled, detail.into())
                                }
                                NoticeTarget::GroupHealthWatch { watch, .. } => {
                                    let enabled = self.group_health_watch_retained(tab, watch);
                                    let detail = if enabled { "" } else { " (watch results unavailable)" };
                                    (enabled, detail.into())
                                }
                                NoticeTarget::Pane { .. } | NoticeTarget::SftpTransfer { .. } => unreachable!(),
                            };
                            let source = self.alert_source(target, &row.source);
                            let label = format!("{status} · {source}{detail} · {}", row.message);
                            let visit = Button::new()
                                    .is_enabled(enabled)
                                    .on_click(ctx.callback(move |_| {
                                        Message::Attention(Action::VisitGroup(target, Some(arrival)))
                                    }));
                            let visit = timestamp::message(visit, label, row.received_at, today)
                                .button_context_menu(menu);
                            let details = match target {
                                NoticeTarget::GroupLogins { sequence, .. } => Some((
                                    format!("View SSH login results for {source}, notice {sequence}"),
                                    "View login results",
                                    Action::ViewLoginResults as fn(NoticeTarget) -> Action,
                                )),
                                NoticeTarget::GroupOutput { submission, line_id, .. } => Some((
                                    format!("View matching output for {source}, run {submission}, line {line_id}"),
                                    "View matching output",
                                    Action::ViewGroupOutput as fn(NoticeTarget) -> Action,
                                )),
                                _ => None,
                            };
                            let content = if let Some((name, label, action)) = details {
                                Grid::new()
                                    .columns([GridLength::STAR, GridLength::Auto])
                                    .column_spacing(8.0)
                                    .children((
                                        visit,
                                        Button::new()
                                            .grid_column(1)
                                            .style(ButtonStyle::Subtle)
                                            .automation_name(name)
                                            .on_click(ctx.callback(move |_| Message::Attention(action(target))))
                                            .content(label),
                                    ))
                            } else {
                                visit
                            };
                            return KeyedView::new(arrival, content);
                        }
                    };
                    let tab = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id));
                    let source = tab.map_or_else(
                        || format!("{} (closed)", row.source),
                        |tab| tab.label.clone(),
                    );
                    let label = format!("{status} · {source} · Pane {pane} · {}", row.message);
                    let buttons = tab.and_then(|tab| match &tab.page {
                        Page::Terminal(live) if !transfer => live.session.events.notification_buttons(sequence),
                        _ => None,
                    });
                    let kitty = buttons.is_some();
                    let visit = Button::new()
                        .is_enabled(tab.is_some())
                        .on_click(ctx.callback(move |_| {
                            Message::Attention(if transfer {
                                Action::VisitTransfer { pane, sequence }
                            } else if kitty {
                                Action::Notification { pane, sequence, choice: NotificationChoice::Activate(None) }
                            } else {
                                Action::Visit { pane, sequence }
                            })
                        }));
                    let visit = timestamp::message(visit, label, row.received_at, today)
                        .button_context_menu(menu);
                    let command = row.command.filter(|&link| {
                        self.history_frame(pane)
                            .is_some_and(|frame| frame.has_command(link))
                    });
                    let content: View = if let Some(buttons) = buttons {
                        let mut controls = Vec::new();
                        for (index, label) in buttons.iter().enumerate().filter(|(_, label)| !label.is_empty()) {
                            controls.push(KeyedView::new(format!("action-{index}"),
                                Button::new()
                                    .style(ButtonStyle::Subtle)
                                    .automation_name(format!("{label} for Pane {pane}"))
                                    .on_click(ctx.callback(move |_| Message::Attention(Action::Notification {
                                        pane, sequence, choice: NotificationChoice::Activate(Some(index)),
                                    })))
                                    .content(label.clone())));
                        }
                        controls.push(KeyedView::new("dismiss",
                            Button::new()
                                .style(ButtonStyle::Subtle)
                                .automation_name(format!("Dismiss notification for Pane {pane}"))
                                .on_click(ctx.callback(move |_| Message::Attention(Action::Notification {
                                    pane, sequence, choice: NotificationChoice::Dismiss,
                                })))
                                .content("Dismiss")));
                        StackPanel::new().spacing(2.0).children((
                            visit,
                            StackPanel::new().spacing(4.0).keyed_children(controls),
                        ))
                    } else if let Some(saved) = &row.saved_download {
                        let action = explorer::download_label(saved);
                        let target = row.target;
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                visit,
                                Button::new()
                                    .grid_column(1)
                                    .style(ButtonStyle::Subtle)
                                    .automation_name(format!("{action} for {source}, notice {sequence}"))
                                    .on_click(ctx.callback(move |_| {
                                        Message::Attention(Action::ShowSavedDownload(target))
                                    }))
                                    .content(action),
                            ))
                    } else if let Some(command) = command {
                        let saving = self.has_pending_history_save(pane);
                        Grid::new()
                            .columns([GridLength::STAR, GridLength::Auto])
                            .column_spacing(8.0)
                            .children((
                                visit,
                                Button::new()
                                    .grid_column(1)
                                    .style(ButtonStyle::Subtle)
                                    .automation_name(format!(
                                        "View command {} for {source}, pane {pane}",
                                        command.id
                                    ))
                                    .is_enabled(!saving)
                                    .on_click(ctx.callback(move |_| {
                                        Message::Attention(Action::ViewCommand { arrival, pane, sequence })
                                    }))
                                    .content("View command")
                                    .tooltip_with(title_tools::below(if saving {
                                        "Finish saving the command in History first"
                                    } else {
                                        "Open this command and mark the alert read"
                                    })),
                            ))
                    } else {
                        visit
                    };
                    KeyedView::new(arrival, content)
                }),
            ))
        };
        let scoped = |caption: String, mark: &'static str| {
            (
                TextBlock::new()
                    .text(caption)
                    .text_wrapping(TextWrapping::Wrap)
                    .into(),
                mark,
                Button::new()
                    .on_click(
                        ctx.callback(|_| Message::Attention(Action::Open(InboxScope::Window))),
                    )
                    .content("Show all alerts"),
            )
        };
        let (scope_label, mark_read, scope_action) = match scope {
            InboxScope::Window => (
                View::empty(),
                "Mark all read",
                if filtered {
                    Button::new()
                        .on_click(
                            ctx.callback(move |_| Message::Attention(Action::ResetFilters(scope))),
                        )
                        .content("Reset filters")
                } else {
                    Button::new()
                        .is_enabled(!rows.is_empty())
                        .on_click(ctx.callback(|_| Message::Attention(Action::Clear)))
                        .content("Clear inbox")
                },
            ),
            InboxScope::Tab(group) => {
                let follow_titles = self
                    .appearance
                    .read()
                    .unwrap()
                    .interaction
                    .application_tab_titles;
                let caption = self.tabs.group_focus(group).map_or_else(
                    || "The source tab is closed".into(),
                    |entry| format!("Alerts for {}", self.tab_label(entry, follow_titles)),
                );
                scoped(caption, "Mark tab read")
            }
            InboxScope::Pane(pane) => {
                let tab = self.tab_for_pane(pane).and_then(|id| self.tabs.get(id));
                let caption = tab.map_or_else(
                    || "The source pane is closed".into(),
                    |tab| {
                        let name = tab
                            .pane_name()
                            .map_or(tab.label.as_str(), |name| name.as_str());
                        format!(
                            "Alerts for pane {pane} · {}",
                            w11term::diagnostic_text::approval_text_preview(name, 128)
                        )
                    },
                );
                scoped(caption, "Mark pane read")
            }
        };
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::STAR,
            ])
            .children((
                StackPanel::new().spacing(4.0).children((
                    TextBlock::new().text("Attention inbox").font_size(24.0),
                    scope_label,
                )),
                state.filter.controls(scope, ctx),
                StackPanel::new()
                    .grid_row(2)
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(!displayed.is_empty())
                            .on_click(ctx.callback(move |_| {
                                Message::Attention(Action::MarkRead(scope, displayed.clone()))
                            }))
                            .content(if filtered {
                                "Mark matches read"
                            } else {
                                mark_read
                            }),
                        scope_action,
                        TextBlock::new()
                            .vertical_alignment(VerticalAlignment::Center)
                            .text(if filtered {
                                format!("{} of {total} alerts", rows.len())
                            } else {
                                String::new()
                            }),
                    )),
                Border::new().grid_row(3).content(content),
            ))
    }

    fn viewing_login_results(&self, target: NoticeTarget) -> bool {
        matches!(self.active_attention(), Some(AttentionPage::Logins { target: open, .. }) if *open == target)
    }

    fn active_attention(&self) -> Option<&AttentionPage> {
        match &self.tabs.active()?.page {
            Page::Attention(state) => Some(&state.page),
            _ => None,
        }
    }

    fn active_inbox_scope(&self) -> Option<InboxScope> {
        match &self.tabs.active()?.page {
            Page::Attention(state) if matches!(state.page, AttentionPage::Inbox) => {
                Some(state.scope)
            }
            _ => None,
        }
    }

    fn active_inbox_includes(&self, target: NoticeTarget) -> bool {
        self.active_inbox_scope()
            .is_some_and(|scope| self.inbox_includes(scope, target))
    }

    fn set_attention(&mut self, next: AttentionPage) {
        if let Some(id) = self.tabs.active_id()
            && let Some(Page::Attention(page)) = self.tabs.get_mut(id).map(|tab| &mut tab.page)
        {
            page.visit = Arc::new(());
            page.page = next;
        }
    }

    pub(super) fn restore_command_alert(
        &mut self,
        saved: HistoryReturn,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some() {
            return;
        }
        match saved {
            HistoryReturn::Inbox { tab, visit } => {
                if let Some(Page::Attention(state)) = self.tabs.get(tab).map(|t| &t.page)
                    && matches!(state.page, AttentionPage::Inbox)
                    && visit.ptr_eq(&Arc::downgrade(&state.visit))
                    && self.tabs.select(tab)
                {
                    self.sync_selection(ctx);
                    self.activate(ctx);
                }
            }
            HistoryReturn::Search {
                origin,
                arrival,
                target,
                query,
                preview,
            } => {
                if self.tabs.select(origin) {
                    self.sync_selection(ctx);
                    self.activate(ctx);
                }
                self.restore_alert_search(arrival, target, query, preview, ctx);
            }
        }
    }

    fn eligible_login_reconnects(&self, target: NoticeTarget) -> Vec<FailedLogin> {
        let NoticeTarget::GroupLogins { tab, .. } = target else {
            return Vec::new();
        };
        let Some(results) = self
            .inbox
            .group_login_notice(target)
            .and_then(|row| row.login_results)
        else {
            return Vec::new();
        };
        self.report_failed_logins(tab, &results)
    }

    fn finish_login_reconnect(
        &mut self,
        target: NoticeTarget,
        offered: &Arc<[FailedLogin]>,
        reconnect: bool,
    ) -> bool {
        if !matches!(self.active_attention(), Some(AttentionPage::Reconnect { target: open, offered: visible })
            if *open == target && Arc::ptr_eq(offered, visible))
        {
            return false;
        }
        if !reconnect {
            self.set_attention(AttentionPage::Logins {
                target,
                changed: false,
            });
            return false;
        }
        let NoticeTarget::GroupLogins { tab, .. } = target else {
            return false;
        };
        let changed = self.eligible_login_reconnects(target) != offered.as_ref();
        self.set_attention(AttentionPage::Logins { target, changed });
        if changed {
            return false;
        }
        self.restart_report_failed_logins(tab, offered);
        true
    }

    fn export_login_report(
        &mut self,
        target: NoticeTarget,
        action: LoginReportAction,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.viewing_login_results(target) {
            return;
        }
        let NoticeTarget::GroupLogins { sequence, .. } = target else {
            return;
        };
        let Some(notice) = self.inbox.group_login_notice(target) else {
            return;
        };
        let Some(results) = notice.login_results.as_deref() else {
            return;
        };
        let text = login_report_text(&notice.source, &notice.message, results);
        match action {
            LoginReportAction::Copy => {
                self.export.status = Some(match w11term::clipboard::write(&text) {
                    Ok(()) => "Copied SSH login report".into(),
                    Err(error) => format!("Could not copy SSH login report. {error}"),
                });
            }
            LoginReportAction::Save => self.begin_text_export(
                text_export::Subject::SshLoginReport(sequence),
                move |file| file.write_all(text.as_bytes()),
                ctx,
            ),
        }
    }

    fn login_results_view(
        &self,
        target: NoticeTarget,
        changed: bool,
        ctx: &ViewContext<Self>,
    ) -> View {
        let notice = self.inbox.group_login_notice(target);
        let available = notice.is_some();
        let content = notice
            .as_ref()
            .and_then(|notice| notice.login_results.as_deref())
            .map_or_else(
                || {
                    TextBlock::new()
                        .text("These login results have expired")
                        .into()
                },
                |results| {
                    ScrollViewer::new().content(StackPanel::new().spacing(8.0).keyed_children(
                        results.iter().map(|result| {
                            let pane = result.pane;
                            let (status, reason) = login_outcome(&result.outcome);
                            let diagnostic = reason.map_or_else(View::empty, |reason| {
                                TextBlock::new()
                                    .text(reason)
                                    .text_wrapping(TextWrapping::Wrap)
                                    .into()
                            });
                            KeyedView::new(
                                pane,
                                Grid::new()
                                    .columns([GridLength::STAR, GridLength::Auto])
                                    .column_spacing(8.0)
                                    .children((
                                        StackPanel::new().spacing(2.0).children((
                                            TextBlock::new()
                                                .text(format!("{} · {status}", result.host))
                                                .text_wrapping(TextWrapping::Wrap),
                                            diagnostic,
                                        )),
                                        Button::new()
                                            .grid_column(1)
                                            .style(ButtonStyle::Subtle)
                                            .is_enabled(self.tab_for_pane(pane).is_some())
                                            .automation_name(format!("Open SSH login pane {pane}"))
                                            .on_click(ctx.callback(move |_| {
                                                Message::Attention(Action::VisitLoginPane {
                                                    target,
                                                    pane,
                                                })
                                            }))
                                            .content("Open pane"),
                                    )),
                            )
                        }),
                    ))
                },
            );
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new().text("SSH login results").font_size(24.0),
                    notice.as_ref().map_or_else(View::empty, |notice| {
                        TextBlock::new().text(notice.source.as_ref()).into()
                    }),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .is_enabled(available)
                                .on_click(ctx.callback(move |_| {
                                    Message::Attention(Action::ExportLoginReport(
                                        target,
                                        LoginReportAction::Copy,
                                    ))
                                }))
                                .content("Copy login report"),
                            Button::new()
                                .is_enabled(available && self.export.pending.is_none())
                                .on_click(ctx.callback(move |_| {
                                    Message::Attention(Action::ExportLoginReport(
                                        target,
                                        LoginReportAction::Save,
                                    ))
                                }))
                                .content("Save login report…"),
                            Button::new()
                                .on_click(ctx.callback(move |_| {
                                    Message::Attention(Action::BackFromLoginResults(target))
                                }))
                                .content("Back to inbox"),
                        )),
                    if self.eligible_login_reconnects(target).is_empty() {
                        View::empty()
                    } else {
                        Button::new()
                            .on_click(ctx.callback(move |_| {
                                Message::Attention(Action::ReviewLoginReconnect(target))
                            }))
                            .content("Review failed logins")
                    },
                    if changed {
                        TextBlock::new()
                            .text("The failed logins changed. Review the remaining hosts again.")
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    } else {
                        View::empty()
                    },
                )),
                Border::new().grid_row(1).content(content),
            ))
    }

    fn login_reconnect_view(
        &self,
        target: NoticeTarget,
        offered: &Arc<[FailedLogin]>,
        ctx: &ViewContext<Self>,
    ) -> View {
        let confirm = offered.clone();
        let cancel = offered.clone();
        let count = offered.len();
        let hosts = if count == 1 { "host" } else { "hosts" };
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new()
                        .font_size(24.0)
                        .text("Review SSH reconnects"),
                    TextBlock::new().text("Start a fresh SSH login in each listed pane."),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .automation_name("Reconnect reviewed logins")
                                .on_click(ctx.callback(move |_| {
                                    Message::Attention(Action::FinishLoginReconnect {
                                        target,
                                        offered: confirm.clone(),
                                        reconnect: true,
                                    })
                                }))
                                .content(format!("Reconnect {count} {hosts}")),
                            Button::new()
                                .on_click(ctx.callback(move |_| {
                                    Message::Attention(Action::FinishLoginReconnect {
                                        target,
                                        offered: cancel.clone(),
                                        reconnect: false,
                                    })
                                }))
                                .content("Cancel reconnect review"),
                        )),
                )),
                ScrollViewer::new().grid_row(1).content(
                    StackPanel::new()
                        .spacing(6.0)
                        .keyed_children(offered.iter().enumerate().map(|(index, result)| {
                            KeyedView::new(
                                index,
                                TextBlock::new()
                                    .text(&result.host)
                                    .text_wrapping(TextWrapping::Wrap),
                            )
                        })),
                ),
            ))
    }
}

fn login_outcome(outcome: &SshAttemptOutcome) -> (&'static str, Option<&str>) {
    match outcome {
        SshAttemptOutcome::Connected => ("Connected", None),
        SshAttemptOutcome::Failed(reason) => (
            "Failed",
            Some(reason.as_ref()).filter(|reason| !reason.is_empty()),
        ),
        SshAttemptOutcome::Stopped => ("Stopped", None),
        SshAttemptOutcome::Closed => ("Closed", None),
    }
}

fn login_report_text(source: &str, summary: &str, results: &[SshLoginResult]) -> String {
    let mut text = format!("SSH login results\n{source}\n{summary}\n\n");
    for result in results {
        let (status, reason) = login_outcome(&result.outcome);
        writeln!(text, "{} · {status}", result.host).expect("String writes cannot fail");
        if let Some(reason) = reason {
            writeln!(text, "  {reason}").expect("String writes cannot fail");
        }
    }
    text
}

pub(super) fn flash_background_window(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::WindowsAndMessaging::{
        FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GA_ROOTOWNER, GetAncestor, GetForegroundWindow,
    };
    unsafe {
        let foreground = GetForegroundWindow();
        if !foreground.is_invalid()
            && foreground != hwnd
            && GetAncestor(foreground, GA_ROOTOWNER) != hwnd
        {
            let _ = FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY,
                uCount: 3,
                dwTimeout: 0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_back_cancels_only_the_visible_offer_before_returning_to_alerts() {
        let target = NoticeTarget::GroupLogins {
            tab: 40,
            sequence: 23,
        };
        let offered: Arc<[FailedLogin]> = Arc::from([]);
        let mut state = AttentionState {
            visit: Arc::new(()),
            scope: InboxScope::Window,
            page: AttentionPage::Reconnect {
                target,
                offered: offered.clone(),
            },
            filter: Default::default(),
            row_menus: Default::default(),
        };
        assert!(matches!(
            state.back_message(),
            Some(Message::Attention(Action::FinishLoginReconnect {
                target: seen, offered: visible, reconnect: false,
            })) if seen == target && Arc::ptr_eq(&visible, &offered)
        ));
        state.page = AttentionPage::Logins {
            target,
            changed: true,
        };
        assert!(matches!(
            state.back_message(),
            Some(Message::Attention(Action::BackFromLoginResults(seen))) if seen == target
        ));
        state.page = AttentionPage::Inbox;
        assert!(state.back_message().is_none());
    }

    #[test]
    fn unread_counts_follow_live_panes_and_keep_group_notices_with_their_run() {
        let targets = [
            NoticeTarget::Pane {
                pane: 1,
                sequence: 10,
            },
            NoticeTarget::SftpTransfer {
                pane: 2,
                sequence: 11,
            },
            NoticeTarget::Pane {
                pane: 3,
                sequence: 12,
            },
            NoticeTarget::GroupOutput {
                tab: 40,
                submission: 7,
                pane: 1,
                line_id: 13,
            },
        ];
        let counts = unread_counts(targets, |pane| (pane <= 2).then_some(20));
        assert_eq!(counts.tabs, BTreeMap::from([(20, 2), (40, 1)]));
        assert_eq!(counts.panes, BTreeMap::from([(1, 1), (2, 1)]));
        let moved = unread_counts(targets, |pane| match pane {
            1 => Some(30),
            2 => Some(20),
            _ => None,
        });
        assert_eq!(moved.tabs, BTreeMap::from([(20, 1), (30, 1), (40, 1)]));
        assert_eq!(moved.panes, counts.panes);
    }
}
