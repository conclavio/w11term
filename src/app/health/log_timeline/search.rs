use super::*;
use anyhow::Context;
use w11term::{
    sftp::TransferCancel,
    ssh::health::{
        log_snapshot::{
            search::{TimeWindow, timeline},
            text::{Query, TimestampFormat},
        },
        parse_log_time,
    },
};

const BATCH_SIZE: usize = PAGE_SIZE * 4;

pub enum Action {
    Edit(Arc<()>),
    Library(Arc<()>, saved_searches::Action),
    Change(Arc<()>, Field),
    Run(Arc<()>),
    Cancel(Arc<()>),
    Completed(Arc<()>, Result<Box<Loaded>, String>),
}

pub enum Field {
    Query(String),
    From(String),
    Before(String),
    Regex(bool),
    MatchCase(bool),
    WholeWord(bool),
}

pub struct Loaded {
    report: Report,
    gaps: Arc<crate::app::log_results::Gaps>,
    next: Option<timeline::Key>,
}

#[derive(Clone)]
struct Draft {
    paths: Vec<PathBuf>,
    linked_report: Option<Arc<Report>>,
    query: Query,
    from: String,
    before: String,
    timestamps: TimestampFormat,
    context_lines: Option<usize>,
}

pub(in crate::app::health) struct Form {
    draft: Draft,
    library: saved_searches::LogLibrary,
    visit: Arc<()>,
    pending: Option<Pending>,
    error: Option<String>,
    saved: Option<Arc<Browser>>,
}

struct Pending {
    batch: Batch,
    reference: Option<timing::Reference>,
    cancel: TransferCancel,
    show_last_page: bool,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Clone)]
pub(super) struct Batch {
    draft: Arc<Draft>,
    offset_base: usize,
    pub(super) saved: Option<Arc<Browser>>,
    cursors: Vec<Option<timeline::Key>>,
    pub(super) next: Option<timeline::Key>,
}

impl Draft {
    fn from_report(report: &Arc<Report>) -> Option<Self> {
        let stored = report.search_settings()?;
        Some(Self {
            paths: report
                .files
                .iter()
                .map(|source| source.path.clone())
                .collect(),
            linked_report: Some(report.clone()),
            query: stored.query(&report.query),
            from: stored.from.clone().unwrap_or_default(),
            before: stored.before.clone().unwrap_or_default(),
            timestamps: stored.timestamps,
            context_lines: stored.context_lines,
        })
    }
}

impl Batch {
    pub(super) fn resume(browser: &Browser) -> Option<Self> {
        let report = &browser.report;
        let (_, cursor) = report.continuation()?;
        Some(Self {
            draft: Arc::new(Draft::from_report(report)?),
            offset_base: report.entry_offset + report.timeline.len(),
            saved: Some(Arc::new(browser.clone())),
            cursors: vec![Some(cursor)],
            next: None,
        })
    }

    fn offset(&self) -> usize {
        self.offset_base
            .saturating_add((self.cursors.len() - 1).saturating_mul(BATCH_SIZE))
    }

    pub(super) fn is_continuation(&self) -> bool {
        self.offset_base > 0
    }

    pub(super) fn return_reference(
        &self,
        current: Option<timing::Reference>,
    ) -> Option<timing::Reference> {
        if self.is_continuation() {
            current
        } else {
            self.saved.as_ref().and_then(|saved| saved.reference)
        }
    }

    pub(super) fn adjacent(&self, forward: bool) -> Option<Self> {
        let mut batch = self.clone();
        if forward {
            batch.cursors.push(Some(self.next?));
        } else if batch.cursors.len() > 1 {
            batch.cursors.pop();
        } else {
            return None;
        }
        Some(batch)
    }

    fn load(&self, cancel: &TransferCancel) -> anyhow::Result<Loaded> {
        let draft = &self.draft;
        let after_entry = self.cursors.last().copied().flatten();
        // Only continuation starts after the saved page. An edited query has a
        // return destination too, but needs its own bounds and a fresh cursor.
        let request = if let Some(saved) = &self.saved
            && self.is_continuation()
        {
            let (settings, _) = saved
                .report
                .continuation()
                .context("Invalid saved log search")?;
            settings.request(
                BATCH_SIZE,
                after_entry.context("Missing saved timeline position")?,
            )?
        } else {
            let bound = |value: &str| {
                let value = value.trim();
                (!value.is_empty())
                    .then(|| parse_log_time(value, &Local))
                    .transpose()
            };
            timeline::Request {
                timestamps: draft.timestamps,
                window: TimeWindow {
                    from: bound(&draft.from).context("Invalid From time")?,
                    before: bound(&draft.before).context("Invalid Before time")?,
                },
                limit: BATCH_SIZE,
                context_lines: draft.context_lines,
                after_entry,
                verify_after_entry: draft.linked_report.is_some(),
            }
        };
        let pattern = draft.query.compile().context("Invalid log search")?;
        let page = if let Some(report) = &draft.linked_report {
            timeline::search_linked(report, &request, &pattern, cancel)?
        } else {
            timeline::search(&draft.paths, &request, &pattern, cancel)?
        };
        let next = page.next;
        let report = page.into_report(&draft.query, &request, self.offset());
        Ok(Loaded {
            next,
            gaps: gaps::rank(&report, 0..report.timeline.len()),
            report,
        })
    }
}

fn event(action: Action) -> Message {
    message(super::Action::Search(action))
}

impl Form {
    fn new(draft: Draft) -> Self {
        Self {
            draft,
            library: saved_searches::LogLibrary::default(),
            visit: Arc::new(()),
            pending: None,
            error: None,
            saved: None,
        }
    }

    pub(super) fn back(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(&'static str, Callback<()>)> {
        self.saved.as_ref()?;
        let visit = self.visit.clone();
        Some((
            "Return to saved SSH log timeline",
            ctx.callback(move |_| event(Action::Cancel(visit.clone()))),
        ))
    }

    fn change(&mut self, field: Field) {
        self.error = None;
        match field {
            Field::Query(text) => self.draft.query.text = text,
            Field::From(text) => self.draft.from = text,
            Field::Before(text) => self.draft.before = text,
            Field::Regex(value) => self.draft.query.regex = value,
            Field::MatchCase(value) => self.draft.query.match_case = value,
            Field::WholeWord(value) => self.draft.query.whole_word = value,
        }
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let idle = self.pending.is_none();
        let edit = |field: fn(String) -> Field| {
            let visit = self.visit.clone();
            ctx.callback(move |text| event(Action::Change(visit.clone(), field(text))))
        };
        let check = |field: fn(bool) -> Field| {
            let visit = self.visit.clone();
            ctx.callback(move |value| event(Action::Change(visit.clone(), field(value))))
        };
        let visit = self.visit.clone();
        let cancel = self.visit.clone();
        let ticket = self.visit.clone();
        let library = move |action| event(Action::Library(ticket.clone(), action));
        let filenames = self
            .draft
            .paths
            .iter()
            .map(|path| {
                let name = path.file_name().unwrap_or(path.as_os_str());
                visible(&name.to_string_lossy(), 100)
            })
            .collect::<Vec<_>>()
            .join(" · ");
        StackPanel::new().spacing(6.0).children((
            caption(&format!("{} selected snapshots", self.draft.paths.len())),
            caption(&filenames).text_wrapping(TextWrapping::Wrap),
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.0)
                .children((
                    TextBox::new()
                        .min_width(0.0)
                        .automation_name("SSH log search text")
                        .placeholder_text("Find in selected snapshots")
                        .is_enabled(idle)
                        .text(&self.draft.query.text)
                        .on_text_changed(edit(Field::Query)),
                    if idle {
                        self.library.button(1, ctx, library.clone())
                            .tooltip_with(title_tools::below("Saved searches"))
                    } else {
                        View::empty()
                    },
                )),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(8.0)
                .children((
                    CheckBox::new()
                        .min_width(0.0)
                        .is_checked(self.draft.query.regex)
                        .is_enabled(idle)
                        .on_is_checked_changed(check(Field::Regex))
                        .content("Regex"),
                    CheckBox::new()
                        .min_width(0.0)
                        .is_checked(self.draft.query.match_case)
                        .is_enabled(idle)
                        .on_is_checked_changed(check(Field::MatchCase))
                        .content("Match case"),
                    CheckBox::new()
                        .min_width(0.0)
                        .is_checked(self.draft.query.whole_word)
                        .is_enabled(idle)
                        .on_is_checked_changed(check(Field::WholeWord))
                        .content("Whole word"),
                )),
            self.library.panel(&self.draft.query, ctx, library).unwrap_or_else(View::empty),
            TextBox::new()
                .automation_name("From time")
                .placeholder_text("From time (optional, inclusive)")
                .is_enabled(idle)
                .text(&self.draft.from)
                .on_text_changed(edit(Field::From)),
            TextBox::new()
                .automation_name("Before time")
                .placeholder_text("Before time (optional, exclusive)")
                .is_enabled(idle)
                .text(&self.draft.before)
                .on_text_changed(edit(Field::Before)),
            caption("Only timestamped entries appear. Use YYYY-MM-DD HH:MM:SS in Windows local time, or include an RFC 3339 offset.")
                .text_wrapping(TextWrapping::Wrap),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.0)
                .children((
                    Button::new()
                        .style(ButtonStyle::Accent)
                        .is_enabled(idle && !self.draft.query.text.is_empty())
                        .on_click(ctx.callback(move |_| event(Action::Run(visit.clone()))))
                        .content("Search SSH logs"),
                    if idle {
                        View::empty()
                    } else {
                        Button::new()
                            .on_click(ctx.callback(move |_| event(Action::Cancel(cancel.clone()))))
                            .content("Cancel search")
                    },
                )),
            if let Some(error) = &self.error {
                let text = visible(error, 1400);
                caption(&text).text_wrapping(TextWrapping::Wrap).into()
            } else if !idle {
                caption("Searching saved SSH logs…").into()
            } else {
                View::empty()
            },
        ))
    }
}

impl TerminalApp {
    pub(in crate::app) fn open_log_timeline_search(&mut self, paths: Vec<PathBuf>) {
        self.show_log_timeline_form(Draft {
            paths,
            linked_report: None,
            query: Query::default(),
            from: String::new(),
            before: String::new(),
            timestamps: TimestampFormat::Windows,
            context_lines: Some(3),
        });
    }

    fn show_log_timeline_form(&mut self, draft: Draft) {
        self.close_health();
        self.command_reference.close();
        self.set_diagnostics_drawer(None);
        self.health.open = true;
        self.health.saved = Some(saved::ViewState::LogTimeline(State::Search(Box::new(
            Form::new(draft),
        ))));
    }

    pub(super) fn start_log_timeline_search(
        &mut self,
        batch: Batch,
        show_last_page: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let cancel = TransferCancel::default();
        let mut form = Form::new(batch.draft.as_ref().clone());
        form.saved = batch.saved.clone();
        let visit = form.visit.clone();
        form.pending = Some(Pending {
            batch: batch.clone(),
            // Only adjacent batches and continuation start in an open timeline.
            // Running the search form always begins a new measurement scope.
            reference: match self.health.saved.as_ref() {
                Some(saved::ViewState::LogTimeline(State::Ready(browser))) => browser.reference,
                _ => None,
            },
            cancel: cancel.clone(),
            show_last_page,
        });
        self.health.saved = Some(saved::ViewState::LogTimeline(State::Search(Box::new(form))));
        let rejected = event(Action::Completed(
            visit.clone(),
            Err("SSH log search worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                event(Action::Completed(
                    visit,
                    batch
                        .load(&cancel)
                        .map(Box::new)
                        .map_err(|error| format!("{error:#}")),
                ))
            },
            rejected,
        );
    }

    pub(super) fn health_timeline_search_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::LogTimeline(state)) = &mut self.health.saved else {
            return;
        };
        if let Action::Edit(visit) = action {
            if let State::Ready(browser) = state
                && Arc::ptr_eq(&browser.visit, &visit)
                && !browser.sources.busy()
            {
                let (draft, saved) = match &browser.origin {
                    Origin::Search(batch) => (batch.draft.as_ref().clone(), batch.saved.clone()),
                    Origin::Saved(_) => {
                        let Some(draft) = Draft::from_report(&browser.report) else {
                            return;
                        };
                        (draft, Some(Arc::new(browser.as_ref().clone())))
                    }
                };
                let mut form = Form::new(draft);
                form.saved = saved;
                *state = State::Search(Box::new(form));
            }
            return;
        }
        let State::Search(form) = state else {
            return;
        };
        match action {
            Action::Library(visit, action)
                if Arc::ptr_eq(&visit, &form.visit) && form.pending.is_none() =>
            {
                if let Some(query) = form
                    .library
                    .update(action, &form.draft.query, ctx, move |a| {
                        event(Action::Library(visit.clone(), a))
                    })
                {
                    form.draft.query = query;
                    form.error = None;
                }
            }
            Action::Change(visit, field)
                if Arc::ptr_eq(&visit, &form.visit) && form.pending.is_none() =>
            {
                form.change(field);
            }
            Action::Run(visit) if Arc::ptr_eq(&visit, &form.visit) && form.pending.is_none() => {
                let batch = Batch {
                    draft: Arc::new(form.draft.clone()),
                    offset_base: 0,
                    saved: form.saved.clone(),
                    cursors: vec![None],
                    next: None,
                };
                self.start_log_timeline_search(batch, false, ctx);
            }
            Action::Cancel(visit) if Arc::ptr_eq(&visit, &form.visit) => {
                if let Some(saved) = &form.saved {
                    *state = State::Ready(saved.revisit(
                        form.pending.as_ref().map_or(saved.reference, |pending| {
                            pending.batch.return_reference(pending.reference)
                        }),
                        ctx,
                    ));
                } else {
                    form.pending = None;
                    form.visit = Arc::new(());
                }
            }
            Action::Completed(visit, result) if Arc::ptr_eq(&visit, &form.visit) => {
                let Some(pending) = form.pending.take() else {
                    return;
                };
                match result {
                    Ok(loaded) => {
                        let Loaded { report, next, gaps } = *loaded;
                        let mut batch = pending.batch.clone();
                        batch.next = next;
                        let first = if pending.show_last_page {
                            (report.timeline.len().saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE
                        } else {
                            0
                        };
                        *state = State::Ready(Box::new(Browser {
                            visit,
                            report: Arc::new(report),
                            origin: Origin::Search(batch),
                            gaps,
                            first,
                            selected: None,
                            reference: pending.reference,
                            filter: filter::Filter::default(),
                            sources: sources::Sources::default(),
                        }));
                    }
                    Err(error) => form.error = Some(error),
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rerun_complete_timeline_preserves_sources_and_applies_edited_bounds() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("journal.txt");
        std::fs::write(
            &path,
            concat!(
                "w11term SSH log snapshot\nSSH user@test:22\nSystem journal\nRetained live output\nOriginal log timestamps\n\n",
                "2026-11-01T08:30:00Z hit 1\n",
                "2026-11-01T08:30:01Z hit 10\n",
                "2026-11-01T08:30:02Z hit 1\n",
            ),
        )?;
        let report: Arc<Report> = Arc::new(serde_json::from_value(json!({
            "format": "w11term-ssh-log-timeline-v1", "query": "absent",
            "files": [{"path":path}], "match_count":0, "failed_files":0,
            "timeline":[], "next_after_entry":null,
            "search":{"regex":true,"whole_word":true,"match_case":true,
                "timestamps":TimestampFormat::Server,"from":"2026-11-01T08:30:02Z",
                "context_lines":1}
        }))?);
        assert!(report.continuation().is_none());
        let mut draft = Draft::from_report(&report).unwrap();
        assert!(Arc::ptr_eq(draft.linked_report.as_ref().unwrap(), &report));
        assert_eq!(draft.paths, [path]);
        assert!(draft.query.whole_word && draft.query.match_case && draft.query.regex);
        assert_eq!(draft.context_lines, Some(1));
        draft.query.text = "hit 1".into();
        draft.from.clear();
        draft.before = "2026-11-01T08:30:02Z".into();
        let batch = Batch {
            draft: Arc::new(draft),
            offset_base: 0,
            saved: Some(Arc::new(Browser {
                visit: Arc::new(()),
                report,
                origin: Origin::Saved("complete.w11timeline".into()),
                gaps: Default::default(),
                first: 0,
                selected: None,
                reference: None,
                filter: Default::default(),
                sources: Default::default(),
            })),
            cursors: vec![None],
            next: None,
        };
        let rerun = batch.load(&TransferCancel::default())?.report;
        assert_eq!(rerun.failed_files, 0);
        assert_eq!(rerun.match_count, 1);
        assert_eq!(rerun.timeline[0].line.get(), 1);
        assert_eq!(rerun.timeline[0].text, "2026-11-01T08:30:00Z hit 1");
        assert_eq!(batch.saved.as_ref().unwrap().report.query, "absent");
        Ok(())
    }
}
