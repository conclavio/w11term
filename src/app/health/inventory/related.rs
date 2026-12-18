//! Inspect another journal without losing the current log's search, page or return path.
use super::*;

const MENU: &str = "Other journals for this time window";

impl Browser {
    fn journal_anchor(&self) -> Option<&log::Document> {
        // A related journal is a single excursion. Back restores the original
        // document before another one can be opened, bounding retained snapshots.
        if self.return_browser.as_ref().is_some_and(|parent| {
            parent.log.is_some() && parent.inspection.is_none() && parent.timers.is_none()
        }) {
            return None;
        }
        self.selected.as_ref()?;
        self.history.loaded?;
        self.log.as_ref()
    }

    pub(super) fn range_with_journals(
        &self,
        range: LogRange,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let caption = range_caption(range);
        let Some(log) = self.journal_anchor() else {
            return caption.into();
        };
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                caption,
                Border::new()
                    .grid_column(1)
                    .content(View::component::<JournalMenu>(Input {
                        log: log.visit(),
                        current: self.host_journal(),
                        enabled: self.can_filter_journal() && !log.reading_snapshot(),
                        sender: ctx.sender(),
                    })),
            ))
    }

    pub(super) fn open_related_journal(&mut self, visit: &Arc<()>, scope: HostJournal) {
        let Some(range) = self.history.loaded else {
            return;
        };
        let Some(log) = self.journal_anchor() else {
            return;
        };
        if !self.can_filter_journal()
            || self.host_journal() == Some(scope)
            || !log.matches_visit(visit)
            || log.reading_snapshot()
        {
            return;
        }
        // A failed refresh can leave different filters and bounds in the editor.
        let mut child = Self::historical_host_journal(
            scope,
            range,
            "Back to original log",
            self.loaded_filter.clone(),
        );
        let (from, before) = range.bounds();
        child.history.event = log.related_time().filter(|at| (from..before).contains(at));
        let parent = std::mem::replace(self, child);
        self.return_browser = Some(Box::new(parent));
    }
}

#[derive(Clone)]
struct Input {
    log: Arc<()>,
    current: Option<HostJournal>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.log, &other.log)
            && self.current == other.current
            && self.enabled == other.enabled
    }
}

struct JournalMenu;

impl Component for JournalMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.log.clone();
        let current = input.current;
        let scopes = HostJournal::OPTIONS
            .into_iter()
            .filter(move |scope| Some(*scope) != current);
        title_tools::button(MENU)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e823}")
                    .tooltip_with(title_tools::below(MENU)),
            )
            .menu(Menu::new(
                scopes
                    .clone()
                    .enumerate()
                    .map(|(index, scope)| MenuItem::item(index, scope.label())),
                input.sender.callback(move |label: String| {
                    scopes
                        .clone()
                        .find(|scope| scope.label() == label)
                        .map_or(Message::ControlIdle, |scope| {
                            message(Action::RelatedJournal(visit.clone(), scope))
                        })
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Browser {
        let range =
            LogRange::centered_on(chrono::DateTime::UNIX_EPOCH + chrono::Duration::hours(2), 7)
                .unwrap();
        let mut browser = Browser::historical_host_journal(
            HostJournal::Kernel,
            range,
            "Back to Health",
            JournalFilter::default(),
        );
        browser.history.loaded = Some(range);
        browser.log = Some(log::Document::new(log::Snapshot::new("driver timeout")));
        browser
    }

    #[test]
    fn follows_displayed_filters_and_range_even_when_another_request_failed() {
        let mut browser = fixture();
        let at = chrono::DateTime::UNIX_EPOCH + chrono::Duration::hours(2);
        log::Capture::compose("1970-01-01T02:00:01Z late", false, Some(at))
            .install(&mut browser.log);
        let visit = browser.log.as_ref().unwrap().visit();
        let loaded = browser.history.loaded.unwrap();
        browser.history.requested = loaded.next_window();
        browser.history.event = Some(at + chrono::Duration::seconds(7));
        browser.loaded_filter = JournalFilter {
            severity: JournalSeverity::Error,
            boot: Some(
                JournalBootId::from_kernel_id("9bad41f7-3825-4cc5-b7e9-28eba53a1615").unwrap(),
            ),
        };
        browser.open_related_journal(&visit, HostJournal::System);
        let parent = browser.return_browser.as_deref().unwrap();
        assert!(parent.log.as_ref().unwrap().matches_visit(&visit));
        assert!(matches!(browser.host_journal(), Some(HostJournal::System)));
        assert_eq!(browser.history.requested, Some(loaded));
        assert_eq!(browser.history.event, Some(at));
        assert_eq!(
            browser.selected.as_ref().unwrap().0.journal_filter(),
            Some(&parent.loaded_filter)
        );
        browser.log = Some(log::Document::new(log::Snapshot::new("system")));
        browser.history.loaded = Some(loaded);
        let nested = browser.log.as_ref().unwrap().visit();
        browser.open_related_journal(&nested, HostJournal::Kernel);
        assert!(browser.journal_anchor().is_none());
        assert!(matches!(browser.host_journal(), Some(HostJournal::System)));
    }

    #[test]
    fn ignores_timestamps_outside_the_displayed_interval() {
        let mut browser = fixture();
        let exclusive = browser.history.loaded.unwrap().bounds().1;
        log::Capture::compose("", false, Some(exclusive)).install(&mut browser.log);
        let visit = browser.log.as_ref().unwrap().visit();
        browser.open_related_journal(&visit, HostJournal::System);
        assert!(browser.return_browser.is_some());
        assert_eq!(browser.history.event, None);
    }

    #[test]
    fn rejects_stale_same_scope_and_unloaded_log_actions() {
        let mut browser = fixture();
        let stale = browser.log.as_ref().unwrap().visit();
        browser
            .log
            .as_mut()
            .unwrap()
            .replace(log::Snapshot::new("refreshed"));
        browser.open_related_journal(&stale, HostJournal::System);
        let current = browser.log.as_ref().unwrap().visit();
        browser.open_related_journal(&current, HostJournal::Kernel);
        assert!(browser.return_browser.is_none());
        browser.history.update(history::Action::Open(None));
        browser.open_related_journal(&current, HostJournal::System);
        assert!(browser.return_browser.is_none());
        browser.history.update(history::Action::Cancel);
        browser.history.loaded = None;
        browser.open_related_journal(&current, HostJournal::System);
        assert!(browser.return_browser.is_none());
    }
}
