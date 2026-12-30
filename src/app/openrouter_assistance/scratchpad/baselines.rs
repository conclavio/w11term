//! Keep the original readings for a batch without reopening the report.
//! The request retains identities only. Never recover a removed command or
//! replace an original the user already imported and may have redacted.
use super::*;
use std::sync::Weak;

#[derive(Clone)]
pub struct Request {
    owner: Weak<TriageReport>,
    revision: Arc<()>,
    sequence: u64,
    turns: usize,
    source: Source,
    indices: Vec<usize>,
}

impl Request {
    pub(super) fn plan(
        page: &PageState,
        report: &Arc<TriageReport>,
        source: Source,
    ) -> Option<Self> {
        let pad = &page.scratchpad;
        if pad.origin != Some(source)
            || !page.linked_report(report)
            || !page.can_keep_baselines(report, source)
            || !page.can_attach_scratchpad()
        {
            return None;
        }
        let commands = pad
            .results
            .entries
            .iter()
            .filter(|e| e.included && !e.partial() && !e.text.trim().is_empty())
            .filter_map(results::Entry::command)
            .collect::<Vec<_>>();
        // Walk report order once so repeated rechecks need only one copy.
        let indices = (0..report.collection.samples.len())
            .filter(|&index| {
                page.missing_original(report, index)
                    .is_some_and(|probe| commands.iter().any(|c| c.as_ref() == probe))
            })
            .collect::<Vec<_>>();
        (!indices.is_empty()).then(|| Self {
            owner: Arc::downgrade(report),
            revision: pad.revision.clone(),
            sequence: page.sequence,
            turns: page.turns.len(),
            source,
            indices,
        })
    }

    fn fits(&self, page: &PageState) -> bool {
        page.scratchpad.results.entries.len() + self.indices.len() <= results::MAX_CHECKS
    }

    pub(super) fn prepare(
        &self,
        page: &PageState,
        report: &Arc<TriageReport>,
    ) -> Option<Vec<results::Entry>> {
        if !self.owner.ptr_eq(&Arc::downgrade(report))
            || !Arc::ptr_eq(&self.revision, &page.scratchpad.revision)
            || self.sequence != page.sequence
            || self.turns != page.turns.len()
            || !self.fits(page)
            || self.indices != Self::plan(page, report, self.source)?.indices
        {
            return None;
        }
        self.indices
            .iter()
            .map(|&index| results::Entry::report_sample(report, index))
            .collect()
    }
}

impl PageState {
    pub(super) fn originals_control(
        &self,
        app: &TerminalApp,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        idle: bool,
    ) -> Option<View> {
        let report = app.triage.report_source()?;
        let source = app.triage.scratchpad_source(report)?;
        let request = Request::plan(self, report, source)?;
        if app.suggestion_source(Some(source))?.1.read_only.get() {
            return None;
        }
        let count = request.indices.len();
        let fits = request.fits(self);
        let description = if fits {
            let names = request
                .indices
                .iter()
                .map(|&i| report.collection.samples[i].id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!("Original {names} output can reveal text you masked. Copies start unchecked.")
        } else if count == 1 {
            "Remove an earlier result to make room for the original.".to_owned()
        } else {
            format!(
                "Keeping originals needs {count} free slots. Uncheck a reading or remove older results."
            )
        };
        Some(
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(8.0)
                .children((
                    TextBlock::new()
                        .font_size(12.0)
                        .text(description)
                        .vertical_alignment(VerticalAlignment::Center)
                        .text_wrapping(TextWrapping::Wrap),
                    Button::new()
                        .grid_column(1)
                        .automation_name("Keep matching originals")
                        .is_enabled(idle && fits)
                        .on_click(
                            ctx.callback(move |_| event(id, Edit::KeepOriginals(request.clone()))),
                        )
                        .content(if count == 1 {
                            "Keep original".to_owned()
                        } else {
                            format!("Keep {count} originals")
                        }),
                )),
        )
    }

    pub(super) fn keep_originals(&mut self, source: Source, entries: Vec<results::Entry>) {
        let Some(first) = entries.first() else { return };
        let pad = &mut self.scratchpad;
        self.review = None;
        pad.dismiss();
        pad.origin = Some(source);
        pad.editing = None;
        let start = pad.results.entries.len() + 1;
        let label = if entries.len() == 1 {
            format!("Result {start}")
        } else {
            format!("Results {start}–{}", start + entries.len() - 1)
        };
        pad.notice = Some(Notice {
            message: format!(
                "{label} · Kept unchecked. Review the original output before including it."
            ),
            ticket: first.ticket.clone(),
            anchor: Some(ElementRef::new()),
        });
        pad.results.entries.extend(entries);
    }
}

impl TerminalApp {
    pub(super) fn keep_matching_originals(&mut self, id: TabId, request: Request) {
        let Some((page, report)) = self.report_conversation(id, request.sequence, request.turns)
        else {
            return;
        };
        if self.triage.scratchpad_source(report) != Some(request.source) {
            return;
        }
        let Some(entries) = request.prepare(page, report) else {
            return;
        };
        let destination = self.check_destination(request.source, Some(report));
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        match destination {
            Ok(_) => page.keep_originals(request.source, entries),
            Err(message) => page.status = Some(message),
        }
    }
}
