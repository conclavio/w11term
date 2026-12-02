use super::*;
use crate::app::health::oom::{Evidence, EvidenceHistory};
use w11term::ssh::health::{
    JournalBootId, LogRange,
    saved::history::{SavedHistory, Side, oom::Summary},
};

const TITLE: &str = "Compare OOM kills";
const ACTIONS: [&str; 2] = [
    "Kernel journal for Before OOM",
    "Kernel journal for After OOM",
];
const CAPTURES: [Side; 2] = [Side::Before, Side::After];

pub struct Request {
    visit: Arc<()>,
    position: usize,
    side: Side,
    connection: Connection,
}

pub(super) fn view(
    browser: &Browser,
    session: Option<&Session>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let content = if browser.oom_expanded {
        Grid::new()
            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
            .column_spacing(10.0)
            .keyed_children(
                browser
                    .order
                    .into_iter()
                    .enumerate()
                    .map(|(position, index)| {
                        let side = CAPTURES[index];
                        let capture = browser.model.history(side);
                        let oom = browser.model.oom(side);
                        let journal = session
                            .and_then(|session| target(session, capture, oom))
                            .map_or_else(View::empty, |(connection, _, _)| {
                                journal_button(browser, position, side, connection, enabled, ctx)
                            });
                        let increase = oom.last_increase.map_or_else(View::empty, |increase| {
                            caption(&format!(
                                "Last recorded OOM increase {} · From {} · Observed {}",
                                increase.kills,
                                local_time(increase.from),
                                local_time(increase.observed_at),
                            ))
                            .into()
                        });
                        KeyedView::new(
                            SIDES[position],
                            StackPanel::new()
                                .grid_column(position as i32)
                                .spacing(4.0)
                                .children((
                                    caption(&format!(
                                        "{} · {}",
                                        SIDES[position],
                                        oom.count_label()
                                    )),
                                    caption(&format!(
                                        "First sampled {} · Last sampled {}",
                                        local_time(capture.measured[0].sampled_at),
                                        local_time(capture.sampled_at)
                                    )),
                                    increase,
                                    journal,
                                )),
                        )
                    }),
            )
    } else {
        View::empty()
    };
    let visit = browser.visit.clone();
    Expander::new()
        .automation_name(TITLE)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_expanded(browser.oom_expanded)
        .on_is_expanded_changed(ctx.callback(move |expanded| {
            message(Action::Change(visit.clone(), Change::OomExpanded(expanded)))
        }))
        .slots([
            SlotView::new(ExpanderSlot::Header, caption(TITLE)),
            SlotView::new(ExpanderSlot::Content, content),
        ])
}

fn target(
    session: &Session,
    capture: &SavedHistory,
    oom: &Summary,
) -> Option<(Connection, JournalBootId, LogRange)> {
    let connection = saved_logs::connection(session, capture.endpoint_parts())?;
    let boot = JournalBootId::from_kernel_id(capture.boot_id.as_deref()?)?;
    Some((connection, boot, oom.last_increase?.range()?))
}

fn journal_button(
    browser: &Browser,
    position: usize,
    side: Side,
    connection: Connection,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = browser.visit.clone();
    let label = ACTIONS[position];
    Button::new()
        .automation_name(label)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| {
            message(Action::OpenOomJournal(Request {
                visit: visit.clone(),
                position,
                side,
                connection,
            }))
        }))
        .content(caption(label))
}

impl TerminalApp {
    pub(super) fn open_comparison_oom_journal(&mut self, request: Request) {
        let (Some(saved::ViewState::HistoryComparison(State::Ready(browser))), Some(session)) =
            (&self.health.saved, self.triage_session())
        else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !browser.oom_expanded
            || !Arc::ptr_eq(&request.visit, &browser.visit)
            || CAPTURES[browser.order[request.position]] != request.side
        {
            return;
        }
        let capture = browser.model.history(request.side);
        let Some((connection, boot, range)) =
            target(session, capture, browser.model.oom(request.side))
                .filter(|(connection, _, _)| *connection == request.connection)
        else {
            return;
        };
        let endpoint = capture.endpoint_label();
        let evidence = browser
            .model
            .oom(request.side)
            .last_increase_age
            .map(|age| Evidence {
                history: EvidenceHistory::Comparison(browser.model.archive().clone(), request.side),
                age,
                boot: boot.clone(),
                range,
            });
        self.cancel_peak_service_discovery();
        self.open_saved_health_logs(
            connection,
            endpoint,
            LogDestination::Host(HostJournal::Kernel)
                .browser(range, "Back to history comparison", Some(boot))
                .with_oom_evidence(evidence),
        );
    }
}
