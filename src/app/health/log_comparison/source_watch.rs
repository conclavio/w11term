use super::*;
use crate::app::file_picker;

pub(super) fn button(
    side: &str,
    index: usize,
    visit: &Arc<()>,
    attached: bool,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = Arc::clone(visit);
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .automation_name(format!("Open {side} source watch"))
        .is_enabled(enabled)
        .on_click(
            ctx.callback(move |_| message(Action::OpenSourceWatch(Arc::clone(&visit), index))),
        )
        .content(if attached {
            "Open attached source watch"
        } else {
            "Open source watch…"
        })
}

impl TerminalApp {
    pub(super) fn open_log_source_watch(
        &mut self,
        visit: &Arc<()>,
        index: usize,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.health.open
            || self.health.log_comparison_origin.is_some()
            || self.export.pending.is_some()
        {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(saved::ViewState::LogComparison(State::Ready(browser))) = &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(&browser.visit, visit) || browser.pending.is_some() {
            return;
        }
        let Some(capture) = browser.model.captures.get(index) else {
            return;
        };
        let Some(provenance) = capture.header.watch_round.clone() else {
            return;
        };
        let endpoint = capture.header.endpoint.clone();
        let model = Arc::clone(&browser.model);
        let pending = Pending::new();
        let ticket = Arc::clone(&pending.ticket);
        let expected = Arc::clone(visit);
        let cancel = pending.cancel.clone();
        browser.pending = Some(pending);
        browser.error = None;
        let rejected = message(Action::SourceWatchReady(
            Arc::clone(&expected),
            Arc::clone(&ticket),
            Err("Source watch worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> anyhow::Result<_> {
                    if scope.is_cancelled() || cancel.is_cancelled() {
                        return Ok(None);
                    }
                    if let Some((archive, evidence)) =
                        model.archive_path().zip(model.source_watch_file(index))
                    {
                        return group_saved::JournalWatch::open(
                            archive.to_owned(),
                            Some(evidence),
                            &provenance,
                            &endpoint,
                        )
                        .map(Some);
                    }
                    let Some(selection) =
                        file_picker::pick(owner, file_picker::Purpose::OpenWatchJournalSource)?
                    else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() || cancel.is_cancelled() {
                        return Ok(None);
                    }
                    group_saved::JournalWatch::open(selection.path, None, &provenance, &endpoint)
                        .map(Some)
                })()
                .map_err(|error| format!("{error:#}"));
                message(Action::SourceWatchReady(expected, ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn finish_log_source_watch(
        &mut self,
        visit: &Arc<()>,
        ticket: &Arc<()>,
        result: Result<Option<group_saved::JournalWatch>, String>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(saved::ViewState::LogComparison(State::Ready(browser))) = &mut self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(&browser.visit, visit)
            || !browser
                .pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(&pending.ticket, ticket))
        {
            return;
        }
        browser.pending = None;
        match result {
            Ok(Some(source)) => {
                if let Some(saved::ViewState::LogComparison(State::Ready(browser))) =
                    self.health.saved.take()
                {
                    self.show_journal_source_watch(source, browser, ctx);
                }
            }
            Ok(None) => {}
            Err(error) => browser.error = Some(error),
        }
    }
}
