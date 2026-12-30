use super::*;
use openrouter::InputLimit;
use openrouter::webui::{self as api, Chat, Server, Title};

mod branches;
mod code;
mod find;
mod refresh;
mod replies;
pub(super) use replies::Snapshot;
mod selection;
mod view;
pub(super) use view::entry;

#[derive(Default)]
pub(super) struct Panel {
    choose_provider: bool,
    exported: Option<Arc<api::CreatedChat>>,
    replies: Option<replies::Batch>,
    server: Option<Server>,
    preferred: Option<String>,
    edit: Option<Draft>,
    confirm: bool,
    query: String,
    list: Option<List>,
    location: Option<refresh::Location>,
    reader: Option<Reader>,
}

impl Panel {
    pub(super) fn changed_limit(&mut self) {
        if let Some(reader) = &mut self.reader {
            // Retire rendered code buttons and queued attach actions. Leave
            // the search, checked messages and excerpts exactly as reviewed.
            reader.cancel_code();
        }
    }
}

#[derive(Default)]
struct Draft {
    ticket: Arc<()>,
    name: String,
    address: String,
    token: Zeroizing<String>,
    key_owner: Arc<()>,
}

impl Draft {
    fn update(&mut self, action: Action) {
        match action {
            Action::Name(ticket, name) if Arc::ptr_eq(&ticket, &self.ticket) => self.name = name,
            Action::Address(ticket, address)
                if Arc::ptr_eq(&ticket, &self.ticket) && self.address != address =>
            {
                // Retire the previous password box and its Save button, even
                // if the user later changes the address back to the same URL.
                self.key_owner = Arc::new(());
                self.token = Zeroizing::default();
                self.address = address;
            }
            Action::Key(owner, token) if Arc::ptr_eq(&owner, &self.key_owner) => self.token = token,
            _ => {}
        }
    }

    fn missing(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some("Add a connection name to continue.")
        } else if self.address.trim().is_empty() {
            Some("Enter the server URL before entering the API key.")
        } else if self.token.is_empty() {
            Some("Enter the API key for this server to continue.")
        } else {
            None
        }
    }

    fn can_save(&self, owner: &Arc<()>) -> bool {
        Arc::ptr_eq(owner, &self.key_owner) && self.missing().is_none()
    }
}

pub struct List {
    rows: Vec<Title>,
    query: String,
    page: usize,
    ticket: Arc<()>,
}

struct Reader {
    browser: Option<branches::Browser>,
    code: Option<code::Prompt>,
    page: usize,
    find: find::Find,
    context: Option<find::Context>,
    find_input: ElementRef<TextBox>,
    review_page: Option<usize>,
    title: String,
    messages: Vec<Quoted>,
    omitted: bool,
    ticket: Arc<()>,
}

struct Quoted {
    user: bool,
    text: String,
    quote: Quote,
    rendered: std::cell::RefCell<Option<code::Rendered>>,
}

enum Quote {
    Omit,
    Whole,
    Excerpt(String),
}

fn reader_text(text: &str) -> String {
    display_safe(text).replace("\r\n", "\n").replace('\r', "\n")
}

impl From<api::Message> for Quoted {
    fn from(item: api::Message) -> Self {
        Self {
            user: item.user,
            text: reader_text(&item.text),
            quote: Quote::Omit,
            rendered: Default::default(),
        }
    }
}

impl Reader {
    const PER_PAGE: usize = 12;

    fn visible(&self) -> std::ops::Range<usize> {
        if self.find.active() {
            return self
                .find
                .current()
                .map_or(0..0, |hit| hit.index()..hit.index() + 1);
        }
        let end = self.messages.len() - self.page * Self::PER_PAGE;
        end.saturating_sub(Self::PER_PAGE)..end
    }

    fn new(title: String, chat: Chat) -> Self {
        Self {
            browser: None,
            code: None,
            page: 0,
            find: Default::default(),
            context: None,
            find_input: Default::default(),
            review_page: None,
            title,
            messages: chat.messages.into_iter().map(Quoted::from).collect(),
            omitted: chat.omitted,
            ticket: Arc::new(()),
        }
    }

    // Only on the initial open of a chat or branch. A refresh or limit
    // change must never add more messages to an existing quote.
    fn with_recent(mut self, limit: InputLimit) -> Self {
        let mut remaining = limit.bytes();
        for message in self.messages.iter_mut().rev().take(2) {
            if message.size() > remaining {
                break;
            }
            remaining -= message.size();
            message.quote = Quote::Whole;
        }
        self
    }

    fn selection(&self) -> (usize, usize) {
        self.messages
            .iter()
            .filter(|m| m.included())
            .fold((0, 0), |(n, size), m| (n + 1, size + m.size()))
    }

    fn quoted(&self, limit: InputLimit) -> Option<String> {
        if self.choosing() || !(1..=limit.bytes()).contains(&self.selection().1) {
            return None;
        }
        let mut text = String::new();
        for m in self.messages.iter().filter(|m| m.included()) {
            let _ = write!(text, "{}\n{}\n\n", m.role(), m.body());
        }
        Some(text)
    }
}

impl Quoted {
    fn included(&self) -> bool {
        !matches!(self.quote, Quote::Omit)
    }

    fn body(&self) -> &str {
        match &self.quote {
            Quote::Excerpt(excerpt) => excerpt,
            _ => &self.text,
        }
    }

    fn caption(&self, index: usize) -> String {
        let kind = if matches!(self.quote, Quote::Excerpt(_)) {
            "Excerpt · "
        } else {
            ""
        };
        format!(
            "{} · Message {} · {kind}{} bytes",
            self.role(),
            index + 1,
            self.size()
        )
    }

    fn role(&self) -> &'static str {
        if self.user { "User" } else { "Assistant" }
    }

    fn size(&self) -> usize {
        self.role().len() + self.body().len() + 3
    }
}

pub enum Action {
    Start,
    ChooseProvider,
    Check(Arc<api::CreatedChat>),
    MarkRead(Arc<()>, bool),
    RefreshReplies(Arc<()>),
    UseServer(Server),
    Prefer(Server, Option<String>, String),
    Close,
    Stop,
    Edit,
    Name(Arc<()>, String),
    Address(Arc<()>, String),
    Key(Arc<()>, Zeroizing<String>),
    Save(Arc<()>),
    Forget,
    Confirm,
    Back,
    Query(String),
    Search,
    Page(Arc<()>, usize),
    Read(Arc<()>, usize),
    Browser(Arc<()>),
    Reload(Arc<()>),
    DecideReload(Arc<()>, bool),
    Branch(Arc<()>, branches::Edit),
    Code(code::Edit),
    Include(Arc<()>, usize, bool),
    Find(Arc<()>, find::Edit),
    Selection(Arc<()>, selection::Edit),
    BrowseMessages(Arc<()>, usize),
    Import(Arc<()>),
    Attach(Arc<()>),
}

pub enum Change {
    Connection(Option<api::Profile>),
    Preference(api::Profile),
    Titles(List),
    Chat {
        title: String,
        key: String,
        url: String,
        history: api::Branches,
    },
    Refreshed(Arc<()>, api::Branches),
    Updates(api::Updates),
}

fn event(id: TabId, action: Action) -> Message {
    message(super::Action::WebUi(id, action))
}

impl PageState {
    fn attach_chat(&mut self, ticket: &Arc<()>) {
        if self.quote_target().is_none() {
            return;
        }
        let Some(quote) = self
            .web
            .as_ref()
            .and_then(|panel| panel.reader.as_ref())
            .filter(|reader| Arc::ptr_eq(ticket, &reader.ticket))
            .and_then(|reader| reader.quoted(self.input_limit))
        else {
            return;
        };
        self.stage_excerpt(Attachment::WebChat { web_chat: quote });
    }

    fn web_job(
        &mut self,
        id: TabId,
        ctx: &ComponentContext<TerminalApp>,
        status: &str,
        network: bool,
        job: impl FnOnce(&dyn Fn() -> bool) -> anyhow::Result<Change> + Send + 'static,
    ) {
        let (ticket, cancel) = self.begin(status, network);
        run(ctx, id, ticket, move |stopped| {
            job(&|| stopped() || cancel.as_ref().is_some_and(|c| c.load(Ordering::Acquire)))
                .map(Outcome::WebUi)
        });
    }

    pub(super) fn finish_web(&mut self, change: Change) {
        match change {
            Change::Preference(profile) => {
                self.sync_preference(&profile);
                if self.server() == Some(&profile.server) {
                    self.status = Some(if let Some(model) = &profile.preferred {
                        format!("Preferred {} model · {model}", profile.server.provider())
                    } else {
                        format!("Cleared the preferred {} model", profile.server.provider())
                    });
                }
            }
            Change::Connection(profile) if self.web.is_some() => {
                self.check_server(profile.as_ref().map(|p| &p.server));
                if let Some(profile) = &profile {
                    self.sync_preference(profile);
                }
                let Some(web) = self.web.as_deref_mut() else {
                    return;
                };
                if web.choose_provider
                    && let Some(profile) = profile
                {
                    self.use_server(profile);
                    return;
                }
                *web = Panel {
                    choose_provider: web.choose_provider,
                    edit: profile.is_none().then(Draft::default),
                    preferred: profile.as_ref().and_then(|p| p.preferred.clone()),
                    server: profile.map(|p| p.server),
                    ..Default::default()
                };
            }
            Change::Connection(_) => (),
            Change::Titles(list) => {
                if let Some(web) = &mut self.web {
                    web.query = list.query.clone();
                    web.list = Some(list);
                }
            }
            Change::Updates(result) => self.receive_replies(result),
            Change::Refreshed(ticket, history) => self.refreshed_chat(ticket, history),
            Change::Chat {
                title,
                key,
                url,
                history,
            } => {
                if let Some(web) = &mut self.web {
                    web.location =
                        Some(refresh::Location::new(key, url, history.version().clone()));
                    web.reader = Reader::from_history(title, history)
                        .map(|reader| reader.with_recent(self.input_limit));
                }
            }
        }
    }

    pub(super) fn web_action(
        &mut self,
        id: TabId,
        action: Action,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if let Some(pending) = &self.pending {
            if matches!(action, Action::Stop)
                && self.web.is_some()
                && let Some(cancel) = &pending.cancel
            {
                cancel.store(true, Ordering::Release);
                self.pending = None;
                self.status = Some("Stopped waiting for Open WebUI.".into());
            }
            return;
        }
        if let Action::Code(edit) = action {
            self.code_action(edit);
            return;
        }
        if let Some(reader) = self.web.as_deref_mut().and_then(|web| web.reader.as_mut())
            && reader.code.is_some()
        {
            if matches!(action, Action::Back | Action::Close) {
                reader.cancel_code();
            }
            return;
        }
        if let Action::Prefer(server, expected, model) = action {
            if self.show_settings
                && self.web.is_none()
                && matches!(self.library, library::Panel::Closed)
                && let Some(active) = &self.web_model
                && active.current
                && active.server == server
                && active.preferred == expected
                && active.model == model
                && api::valid_model(&model)
            {
                let preferred = (expected.as_ref() != Some(&model)).then_some(model);
                self.web_job(id, ctx, "Saving the preferred model…", false, move |_| {
                    api::set_preference(&server, expected.as_deref(), preferred.as_deref())?;
                    Ok(Change::Preference(api::Profile { server, preferred }))
                });
            }
            return;
        }
        if let Action::RefreshReplies(ticket) = action {
            self.refresh_replies(id, &ticket, ctx);
            return;
        }
        if let Action::MarkRead(ticket, read) = action {
            self.mark_replies(ticket, read);
            return;
        }
        if let Action::Check(chat) = action {
            let from_banner = self.conversation_visible()
                && self
                    .created_chat
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(&current.link, &chat));
            let retry = self.web.as_ref().is_some_and(|web| {
                web.reader.is_none()
                    && web
                        .exported
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &chat))
            });
            if from_banner || retry {
                self.review = None;
                self.web = Some(Box::new(Panel {
                    exported: Some(chat.clone()),
                    ..Default::default()
                }));
                self.web_job(id, ctx, "Checking for replies…", true, move |stop| {
                    Ok(Change::Updates(chat.updates(stop)?))
                });
            }
            return;
        }
        let choose_provider = matches!(action, Action::ChooseProvider)
            && self.server().is_none_or(|s| s.is_openai())
            && self.show_settings
            && matches!(self.library, library::Panel::Closed);
        if (choose_provider || matches!(action, Action::Start)) && self.web.is_none() && self.loaded
        {
            self.review = None;
            self.web = Some(Box::new(Panel {
                choose_provider,
                ..Default::default()
            }));
            self.web_job(id, ctx, "Reading Open WebUI settings…", false, |_| {
                Ok(Change::Connection(api::profile()?))
            });
            return;
        }
        let Some(web) = self.web.as_deref_mut() else {
            return;
        };
        match action {
            Action::UseServer(server)
                if web.server.as_ref() == Some(&server)
                    && !web.confirm
                    && web.reader.is_none()
                    && web.edit.is_none() =>
            {
                let preferred = web.preferred.clone();
                self.use_server(api::Profile { server, preferred });
            }
            Action::Close => {
                self.web = None;
                self.status = None;
            }
            Action::DecideReload(ticket, replace) => {
                if let Some(location) = &mut web.location
                    && let Some(reader) = &mut web.reader
                    && location.decide(reader, ticket, replace)
                {
                    self.status = None;
                }
            }
            _ if web
                .location
                .as_ref()
                .is_some_and(refresh::Location::confirming) => {}
            Action::Browser(ticket) => self.history_tool(id, ticket, false, ctx),
            Action::Reload(ticket) => self.history_tool(id, ticket, true, ctx),
            Action::Back => {
                if web.reader.is_some() {
                    web.reader = None;
                    web.location = None;
                } else if web.confirm {
                    web.confirm = false;
                } else if web.server.is_some() {
                    web.edit = None;
                }
                self.status = None;
            }
            Action::Branch(ticket, edit) => {
                if let Some(reader) = &mut web.reader {
                    self.review = None;
                    reader.branch_action(&ticket, edit, self.input_limit);
                }
            }
            _ if web.reader.as_ref().is_some_and(Reader::choosing) => (),
            edit @ (Action::Name(..) | Action::Address(..) | Action::Key(..)) => {
                if let Some(draft) = &mut web.edit {
                    draft.update(edit);
                }
            }
            Action::Save(owner) => {
                let Some(draft) = web.edit.as_ref().filter(|draft| draft.can_save(&owner)) else {
                    return;
                };
                let (name, address, token) = (
                    draft.name.clone(),
                    draft.address.clone(),
                    draft.token.clone(),
                );
                let expected = web.server.clone();
                self.web_job(
                    id,
                    ctx,
                    "Protecting the Open WebUI connection…",
                    false,
                    move |_| {
                        Ok(Change::Connection(Some(
                            api::save(expected.as_ref(), &name, &address, &token)?.into(),
                        )))
                    },
                );
            }
            Action::Selection(ticket, edit) => {
                if let Some(reader) = &mut web.reader {
                    reader.review_checked(&ticket, edit);
                }
            }
            Action::Find(ticket, edit) => {
                if let Some(reader) = &mut web.reader
                    && Arc::ptr_eq(&ticket, &reader.ticket)
                    && reader.review_page.is_none()
                {
                    reader.find_message(edit);
                }
            }
            Action::BrowseMessages(ticket, page) => {
                if let Some(reader) = &mut web.reader
                    && Arc::ptr_eq(&ticket, &reader.ticket)
                    && !reader.find.active()
                    && reader.review_page.is_none()
                    && page < reader.messages.len().div_ceil(Reader::PER_PAGE)
                {
                    let visible = reader.visible();
                    for m in &mut reader.messages[visible] {
                        m.rendered.take();
                    }
                    reader.page = page;
                    reader.context = None;
                }
            }
            Action::Include(ticket, index, include) => {
                if let Some(reader) = &mut web.reader
                    && Arc::ptr_eq(&ticket, &reader.ticket)
                    && reader.review_page.is_none()
                    && reader.visible().contains(&index)
                    && let Some(m) = reader.messages.get_mut(index)
                    && m.included() != include
                {
                    m.quote = if include { Quote::Whole } else { Quote::Omit };
                }
            }
            Action::Attach(ticket) => self.attach_chat(&ticket),
            Action::Import(ticket) => {
                let Some(text) = web
                    .reader
                    .as_ref()
                    .filter(|r| Arc::ptr_eq(&ticket, &r.ticket))
                    .and_then(|reader| reader.quoted(self.input_limit))
                else {
                    return;
                };
                self.start_quoted_analysis(text);
            }
            _ if web.reader.is_some() || web.edit.is_some() => (),
            Action::Confirm if web.confirm => {
                let Some(server) = web.server.clone() else {
                    return;
                };
                self.web_job(
                    id,
                    ctx,
                    "Forgetting the Open WebUI connection…",
                    false,
                    move |_| {
                        api::forget(&server)?;
                        Ok(Change::Connection(None))
                    },
                );
            }
            _ if web.confirm => (),
            Action::Forget => {
                web.confirm = true;
                self.status = None;
            }
            Action::Edit => {
                let Some(server) = &web.server else { return };
                web.edit = Some(Draft {
                    name: server.name.clone(),
                    address: server.address.clone(),
                    ..Default::default()
                });
                self.status = None;
            }
            Action::Query(value) => web.query = value,
            Action::Read(ticket, index) => {
                let Some(row) = web
                    .list
                    .as_ref()
                    .filter(|list| Arc::ptr_eq(&ticket, &list.ticket))
                    .and_then(|list| list.rows.get(index))
                else {
                    return;
                };
                let Some(server) = web.server.clone() else {
                    return;
                };
                let (key, title) = (row.id.clone(), row.title.clone());
                self.web_job(
                    id,
                    ctx,
                    "Fetching selected conversation…",
                    true,
                    move |stop| {
                        Ok(Change::Chat {
                            title,
                            url: api::chat_url(&server, &key)?,
                            history: api::open_branches(&server, &key, stop)?,
                            key,
                        })
                    },
                );
            }
            Action::Search | Action::Page(..) => {
                let Some(server) = web.server.clone() else {
                    return;
                };
                let (query, page) = if let Action::Page(ticket, page) = action {
                    let Some(list) = web
                        .list
                        .as_ref()
                        .filter(|l| Arc::ptr_eq(&ticket, &l.ticket))
                    else {
                        return;
                    };
                    (list.query.clone(), page)
                } else {
                    (web.query.trim().to_owned(), 1)
                };
                self.web_job(id, ctx, "Fetching chat titles…", true, move |stop| {
                    let rows = api::titles(&server, &query, page, stop)?;
                    Ok(Change::Titles(List {
                        rows,
                        query,
                        page,
                        ticket: Arc::new(()),
                    }))
                });
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webui_password_and_save_callbacks_belong_to_one_draft_and_address() {
        let mut edit = Draft {
            name: "Lab".into(),
            address: "https://example.org/".into(),
            ..Default::default()
        };
        let ticket = edit.ticket.clone();
        let old = edit.key_owner.clone();
        edit.update(Action::Key(old.clone(), Zeroizing::new("original".into())));
        edit.update(Action::Address(ticket.clone(), edit.address.clone()));
        assert!(edit.can_save(&old));

        edit.update(Action::Address(ticket.clone(), "https://other.org/".into()));
        assert!(edit.token.is_empty());
        edit.update(Action::Key(old.clone(), Zeroizing::new("late".into())));
        assert!(edit.token.is_empty());
        let current = edit.key_owner.clone();
        assert!(!edit.can_save(&current));
        edit.update(Action::Key(current.clone(), Zeroizing::new("fresh".into())));
        edit.update(Action::Key(old.clone(), Zeroizing::default()));
        assert!(!edit.can_save(&old));
        assert!(edit.can_save(&current));

        let mut reopened = Draft::default();
        reopened.update(Action::Address(ticket, "https://other.org/".into()));
        reopened.update(Action::Key(current, Zeroizing::new("previous".into())));
        assert!(reopened.address.is_empty());
        assert!(reopened.token.is_empty());
    }

    #[test]
    fn choosing_the_provider_survives_setup_but_browsing_and_stale_results_cannot_switch() {
        let server: Server = serde_json::from_value(serde_json::json!({
            "name": "Lab", "address": "https://example.org/", "revision": 1
        }))
        .unwrap();
        let mut page = PageState::default();
        page.web = Some(Box::default());
        page.finish_web(Change::Connection(Some(server.clone().into())));
        assert!(page.server().is_none());
        page.web = Some(Box::new(Panel {
            choose_provider: true,
            ..Default::default()
        }));
        page.finish_web(Change::Connection(None));
        assert!(page.server().is_none());
        assert!(page.web.as_ref().unwrap().edit.is_some());
        page.finish_web(Change::Connection(Some(server.clone().into())));
        assert_eq!(page.server(), Some(&server));
        assert!(page.web.is_none());
        page.web_model = None;
        page.finish_web(Change::Connection(Some(server.into())));
        assert!(page.server().is_none());
    }

    #[test]
    fn attaching_to_a_live_analysis_requires_the_current_reader_and_an_empty_slot() {
        let mut page = PageState::default();
        page.pane = Some((3, 7));
        page.question.push_str("compare results");
        page.turns.push(Turn {
            output: None,
            question: "earlier question".into(),
            attachment: None,
            reply: Reply {
                text: "earlier answer".into(),
                model: None,
                truncated: false,
                usage: None,
            },
            formatted: Default::default(),
        });
        let reader = Reader::new(
            "private title".into(),
            Chat {
                messages: vec![api::Message {
                    user: false,
                    text: "first\r\nsecond".into(),
                }],
                omitted: false,
            },
        )
        .with_recent(page.input_limit);
        let ticket = reader.ticket.clone();
        page.web = Some(Box::new(Panel {
            reader: Some(reader),
            ..Default::default()
        }));
        page.attachment = Some(Attachment::Command("in progress".into()));
        page.attach_chat(&ticket);
        assert_eq!(page.attachment.as_deref(), Some("in progress"));
        page.detach();
        page.attach_chat(&Arc::new(()));
        assert!(page.attachment.is_none());
        page.attach_chat(&ticket);
        assert!(page.web.is_none() && page.bound_to(3, 7));
        assert_eq!(page.question, "compare results");
        assert_eq!(page.turns.len(), 1);
        assert_eq!(
            page.attachment.as_deref(),
            Some("Assistant\rfirst\rsecond\r\r")
        );
        assert_eq!(
            page.attachment.as_ref().unwrap().label(),
            "Attached Open WebUI excerpt"
        );
    }

    #[test]
    fn initial_checks_and_quote_include_the_role_and_normalized_utf8_at_each_limit() {
        for limit in InputLimit::CHOICES {
            let overhead = "Assistant\n\n\n".len();
            let body = "α".repeat((limit.bytes() - overhead - 2) / 2);
            let open = |suffix: &str| {
                Reader::new(
                    "test".into(),
                    Chat {
                        messages: vec![
                            api::Message {
                                user: true,
                                text: "previous".into(),
                            },
                            api::Message {
                                user: false,
                                text: format!("{body}\r\nx{suffix}"),
                            },
                        ],
                        omitted: false,
                    },
                )
                .with_recent(limit)
            };
            let exact = open("");
            assert_eq!(exact.selection(), (1, limit.bytes()));
            assert_eq!(exact.quoted(limit).unwrap().len(), limit.bytes());
            let over = open("!");
            assert_eq!(over.selection(), (0, 0));
            assert!(over.quoted(limit).is_none());
        }
    }

    #[test]
    fn changing_limits_keeps_a_reviewed_excerpt_and_never_selects_hidden_messages() {
        let small = InputLimit::CHOICES[0];
        let large = InputLimit::CHOICES[3];
        let mut reader = Reader::new(
            "test".into(),
            Chat {
                messages: vec![
                    api::Message {
                        user: true,
                        text: "private".into(),
                    },
                    api::Message {
                        user: false,
                        text: format!("{}\n1\n2\nneedle", "α".repeat(openrouter::MAX_INPUT / 2)),
                    },
                ],
                omitted: false,
            },
        )
        .with_recent(small);
        assert_eq!(reader.selection().0, 0);
        reader.find_message(find::Edit::Text("needle".into()));
        let hit = reader.find.current().unwrap();
        reader.find_message(find::Edit::Quote(reader.find.revision.clone(), hit));
        let excerpt = reader.quoted(small).unwrap();
        assert!(excerpt.contains("needle") && !excerpt.contains("private"));
        let mut panel = Panel {
            reader: Some(reader),
            ..Default::default()
        };
        panel.changed_limit();
        let reader = panel.reader.as_mut().unwrap();
        assert_eq!(reader.quoted(large).unwrap(), excerpt);
        reader.review_checked(&reader.ticket.clone(), selection::Edit::Whole(1));
        assert!(reader.quoted(small).is_none());
        assert!(reader.quoted(InputLimit::default()).is_none());
        let ticket = reader.ticket.clone();
        let mut page = PageState::default();
        page.task = Some(Task::Viewport);
        page.evidence = "pane".into();
        page.web = Some(Box::new(panel));
        page.attach_chat(&ticket);
        assert!(page.attachment.is_none());
        page.input_limit = large;
        let web = page.web.as_mut().unwrap();
        web.changed_limit();
        let current = web.reader.as_ref().unwrap().ticket.clone();
        page.attach_chat(&ticket);
        assert!(page.attachment.is_none());
        page.attach_chat(&current);
        let actual = page.attachment.as_deref().unwrap();
        assert!(actual.len() > openrouter::MAX_INPUT && actual.contains("needle"));
        assert!(!actual.contains("private"));
    }

    #[test]
    fn selections_across_pages_are_quoted_in_order_with_a_byte_limit() {
        let messages = (0..14)
            .map(|i| api::Message {
                user: i % 2 == 0,
                text: format!("entry-{i}"),
            })
            .collect();
        let mut reader = Reader::new(
            "private".into(),
            Chat {
                messages,
                omitted: false,
            },
        )
        .with_recent(InputLimit::default());
        assert_eq!(reader.visible(), 2..14);
        assert_eq!(reader.selection().0, 2);
        reader.page = 1;
        assert_eq!(reader.visible(), 0..2);
        reader.messages[0].quote = Quote::Whole;
        let quoted = reader.quoted(InputLimit::default()).unwrap();
        assert_eq!(
            quoted,
            "User\nentry-0\n\nUser\nentry-12\n\nAssistant\nentry-13\n\n"
        );
        assert_eq!(reader.selection(), (3, quoted.len()));
        reader.messages[1].text = "α".repeat(openrouter::MAX_INPUT / 2);
        reader.messages[1].quote = Quote::Whole;
        assert!(reader.quoted(InputLimit::default()).is_none());
        for item in &mut reader.messages {
            item.quote = Quote::Omit;
        }
        assert!(reader.quoted(InputLimit::default()).is_none());
    }
}
