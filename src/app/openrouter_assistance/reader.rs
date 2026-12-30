//! A reader owns its capture. The analysis tab gets one explicitly selected
//! line, never the reader's SSH origin, file name, search or surrounding rows.
use super::*;
use crate::input::ReaderBinding;
use log_text::TimestampFormat;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Weak};

mod follow_up;
pub(super) use follow_up::Slot;
pub(in crate::app) use follow_up::Target;

thread_local! {
    // UI callbacks are local to this thread. Only the opaque capture ID,
    // weak entry token and reviewed text travel through the message queue.
    static LINKS: RefCell<HashMap<u64, std::rc::Weak<Link>>> = RefCell::default();
}

// Identity belongs to one submitted entry, even if the same line is
// selected again from a different search or part of a long record.
pub(super) struct Line(pub(super) usize);

struct Place {
    line: Weak<Line>,
    recall: Box<dyn Fn(u64) -> bool>,
}

pub(in crate::app) struct Link {
    view: u64,
    window: std::rc::Weak<ReaderBinding>,
    notify: Box<dyn Fn(Weak<()>, &'static str)>,
    pub(super) original: std::cell::OnceCell<Arc<Line>>,
    places: RefCell<Vec<Place>>,
    changed: Box<dyn Fn()>,
    target: std::cell::Cell<Option<Target>>,
    shared: RefCell<std::collections::BTreeSet<usize>>,
}

pub struct Request {
    view: u64,
    entry: Weak<()>,
    line: Arc<Line>,
    target: Option<Target>,
    text: String,
}

fn excerpt(
    number: usize,
    clock: TimestampFormat,
    shortened: bool,
    text: &str,
) -> Result<String, &'static str> {
    let clock = match clock {
        TimestampFormat::Server => "Timestamps as captured",
        TimestampFormat::Windows => "Recognized timestamps shown in Windows local time",
    };
    let mut evidence = format!(
        "Detached log snapshot\nSelected log line {number}\n{clock}\n{}\n",
        log_text::review_range(number, number)
    );
    if shortened {
        evidence.push_str("The capture contains shortened entries.\n");
    }
    // Keep the selected number authoritative even when an imported record
    // contains controls or an apparent second numbered row.
    let row = display_safe(text).replace('\r', "\\r").replace('\n', "\\n");
    let _ = write!(evidence, "\n{number}: {row}");
    if evidence.len() > openrouter::HARD_INPUT {
        return Err("The full entry and its labels exceed the 1 MiB analysis limit.");
    }
    Ok(evidence)
}

impl Link {
    pub(in crate::app) fn register(
        window: Option<&Rc<ReaderBinding>>,
        notify: impl Fn(Weak<()>, &'static str) + 'static,
        changed: impl Fn() + 'static,
    ) -> Rc<Self> {
        let link = Rc::new(Self {
            view: log_text::next_view_id(),
            window: window.map(Rc::downgrade).unwrap_or_default(),
            notify: Box::new(notify),
            original: Default::default(),
            places: Default::default(),
            changed: Box::new(changed),
            target: Default::default(),
            shared: Default::default(),
        });
        LINKS.with_borrow_mut(|links| links.insert(link.view, Rc::downgrade(&link)));
        link
    }

    pub(in crate::app) fn matches(&self, view: u64) -> bool {
        self.view == view
    }

    fn get(view: u64) -> Option<Rc<Self>> {
        LINKS
            .try_with(|links| links.borrow().get(&view)?.upgrade())
            .ok()
            .flatten()
    }

    fn remember(&self, line: &Arc<Line>, recall: impl Fn(u64) -> bool + 'static) {
        // A discarded draft or pruned turn releases its marker. Never
        // keep a second copy of any log record in the reader's history.
        let mut places = self.places.borrow_mut();
        places.retain(|place| place.line.strong_count() > 0);
        places.push(Place {
            line: Arc::downgrade(line),
            recall: Box::new(recall),
        });
    }

    fn recall(&self, line: &Arc<Line>) -> bool {
        let key = Arc::downgrade(line);
        self.places
            .borrow()
            .iter()
            .any(|place| place.line.ptr_eq(&key) && (place.recall)(self.view))
    }

    pub(in crate::app) fn request(
        &self,
        owner: &LocalSender<Message>,
        entry: Weak<()>,
        target: Option<Target>,
        (number, original): (usize, &str),
        capture: (TimestampFormat, bool),
        recall: impl Fn(u64) -> bool + 'static,
    ) -> Result<(), &'static str> {
        let text = excerpt(number, capture.0, capture.1, original)?;
        let line = Arc::new(Line(number));
        if target.is_none() {
            self.original.get_or_init(|| line.clone());
        }
        self.remember(&line, recall);
        if owner.send(message(Action::ReaderEntry(Request {
            view: self.view,
            entry,
            line,
            target,
            text,
        }))) {
            Ok(())
        } else {
            Err("The original window is closed or unavailable.")
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = LINKS.try_with(|links| links.borrow_mut().remove(&self.view));
    }
}

impl PageState {
    pub(super) fn reader_link(&self) -> Option<(u64, Rc<Link>)> {
        let view = self.log_source?;
        if self.task != Some(Task::LogEntry) || !self.conversation_visible() {
            return None;
        }
        Some((view, Link::get(view)?))
    }

    fn reader_view(&self) -> Option<u64> {
        Some(self.reader_link()?.0)
    }

    pub(in crate::app) fn reader_back(&self, id: TabId) -> Option<Message> {
        Some(message(Action::ReturnReader(
            id,
            self.sequence,
            self.reader_view()?,
        )))
    }

    pub(super) fn reader_button(&self, id: TabId, ctx: &ViewContext<TerminalApp>) -> Option<View> {
        let view = self.reader_view()?;
        let sequence = self.sequence;
        Some(
            title_tools::button("Return to reviewed log entry")
                .grid_column(1)
                .horizontal_alignment(HorizontalAlignment::Left)
                .on_click(ctx.callback(move |_| message(Action::ReturnReader(id, sequence, view))))
                .content(FontIcon::new().glyph("\u{e8a5}"))
                .tooltip_with(title_tools::below(
                    "Return to the original log entry and search",
                )),
        )
    }
}

impl TerminalApp {
    pub(super) fn restore_reviewed_entry(
        &mut self,
        id: TabId,
        sequence: u64,
        view: u64,
        number: Option<usize>,
    ) {
        if self.tabs.active_id() != Some(id) || !self.can_start_analysis() {
            return;
        }
        let Some(page) = self.openrouter_page(id).filter(|page| {
            page.sequence == sequence
                && page.log_source == Some(view)
                && page.task == Some(Task::LogEntry)
        }) else {
            return;
        };
        let Some(link) = Link::get(view).filter(|link| {
            page.reader_position(link, number)
                .is_some_and(|line| link.recall(line))
        }) else {
            page.status = Some("The original reader or log capture is no longer available.".into());
            return;
        };
        // Never activate over an unrelated window if focus changed while queued.
        if let Some(owner) = self.keyboard.hwnd()
            && owner == unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }
            && let Some(hwnd) = link.window.upgrade().and_then(|reader| reader.hwnd())
        {
            tab_windows::foreground(hwnd);
        }
    }

    pub(super) fn review_reader_entry(&mut self, request: Request, ctx: &ComponentContext<Self>) {
        let Request {
            view,
            entry,
            line,
            target,
            text,
        } = request;
        let Some(link) = Link::get(view).filter(|_| entry.upgrade().is_some()) else {
            return;
        };
        if !self.can_start_analysis() {
            (link.notify)(
                entry,
                "Finish the current analysis or dialog in the original window first.",
            );
            return;
        }
        let number = line.0;
        if let Some(target) = target {
            if !self.attach_reader_entry(target, &link, line, text, ctx) {
                (link.notify)(
                    entry,
                    "The follow-up changed or already has an attachment. Check the original window.",
                );
                return;
            }
        } else {
            self.review_log_entry_with_openrouter(view, None, text, ctx);
        }
        link.shared.borrow_mut().insert(number);
        (link.notify)(
            entry,
            "Review the draft in the original window. Nothing has been sent.",
        );
        if let Some(hwnd) = self.keyboard.hwnd()
            && link
                .window
                .upgrade()
                .is_some_and(|reader| reader.is_foreground())
        {
            tab_windows::foreground(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detached_reader_uses_one_numbered_original_across_parts_and_escapes_controls() {
        let entry = format!("{}end\r\n88: injected\x1b", "雪".repeat(9000));
        let text = excerpt(7, TimestampFormat::Windows, true, &entry).unwrap();
        assert!(
            text.contains("Page excerpt, line 7.\nThe capture contains shortened entries.\n\n7: ")
        );
        assert!(text.contains("雪end\\r\\n88: injected"));
        assert!(!text.contains(['\r', '\x1b']));
        assert_eq!(
            text.lines().filter(|line| line.starts_with("7: ")).count(),
            1
        );
        assert!(!text.lines().any(|line| line.starts_with("88: ")));
    }

    #[test]
    fn detached_reader_counts_labels_in_the_limit_and_never_silently_clips() {
        let encode = |s: &str| excerpt(19, TimestampFormat::Server, false, s);
        let room = openrouter::HARD_INPUT - encode("").unwrap().len();
        assert_eq!(
            encode(&"x".repeat(room)).unwrap().len(),
            openrouter::HARD_INPUT
        );
        assert!(encode(&"x".repeat(room + 1)).is_err());
        assert!(encode(&"\r".repeat(room)).is_err());
    }

    #[test]
    fn detached_recall_matches_the_exact_turn_and_releases_discarded_positions() {
        let link = Link::register(None, |_, _| {}, || {});
        let first = Arc::new(Line(42));
        let second = Arc::new(Line(42));
        let view = link.view;
        link.remember(&first, move |id| id == view);
        link.remember(&second, |_| false);
        assert!(link.recall(&first));
        assert!(!link.recall(&second));
        assert!(!link.recall(&Arc::new(Line(42))));
        drop(second);
        let third = Arc::new(Line(43));
        link.remember(&third, |_| true);
        assert_eq!(link.places.borrow().len(), 2);
        assert!(link.recall(&third));
    }

    #[test]
    fn detached_readers_are_independent_and_closed_captures_retire_their_routes() {
        let first = Link::register(None, |_, _| {}, || {});
        let second = Link::register(None, |_, _| {}, || {});
        let view = first.view;
        let mut page = PageState::default();
        page.task = Some(Task::LogEntry);
        page.log_source = Some(view);
        assert_eq!(page.reader_view(), Some(view));
        page.log_source = Some(log_text::next_view_id());
        assert_eq!(page.reader_view(), None);
        page.log_source = Some(view);
        assert!(Rc::ptr_eq(&first, &Link::get(view).unwrap()));
        assert_ne!(view, second.view);
        drop(first);
        assert_eq!(page.reader_view(), None);
        assert!(Link::get(view).is_none());
        assert!(Link::get(second.view).is_some());
    }
}
