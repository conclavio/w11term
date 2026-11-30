use super::*;
use chrono::{DateTime, FixedOffset, Local};
use std::num::NonZeroU32;
use w11term::ssh::health::process_memory::ProcessMemory;

pub(super) const TITLE: &str = "Process memory";
pub(super) const REFRESH: &str = "Refresh process memory";

pub enum Action {
    Open(Arc<()>),
    Back(Arc<()>),
    Refresh(Arc<()>),
    Loaded(Arc<()>, Result<Box<Reading>, String>),
}

pub struct Reading {
    counters: ProcessMemory,
    sampled_at: DateTime<FixedOffset>,
}

struct Pending {
    ticket: Arc<()>,
    _cancel: oneshot::Sender<()>,
}

pub(super) struct Browser {
    visit: Arc<()>,
    owner: Arc<()>,
    source: Connection,
    identity: (NonZeroU32, u64),
    pending: Option<Pending>,
    reading: Option<Box<Reading>>,
    error: Option<String>,
}

fn dispatch(action: Action) -> Message {
    Message::Health(super::Action::ProcessMemory(action))
}

pub(super) fn button(owner: Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
    Button::new()
        .style(ButtonStyle::Subtle)
        .horizontal_alignment(HorizontalAlignment::Left)
        .on_click(ctx.callback(move |_| dispatch(Action::Open(owner.clone()))))
        .content("Inspect process memory")
}

impl Browser {
    pub(super) fn matches_live(&self, panel: &Panel) -> bool {
        panel.process_inspection_source() == Some(self.source)
            && panel.process_inspection_identity(&self.owner) == Some(self.identity)
    }

    pub(super) fn refresh_button(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = self.visit.clone();
        title_tools::button(REFRESH)
            .grid_column(2)
            .is_enabled(self.pending.is_none())
            .on_click(ctx.callback(move |_| dispatch(Action::Refresh(visit.clone()))))
            .content(
                FontIcon::new()
                    .glyph("\u{e72c}")
                    .tooltip_with(title_tools::below(REFRESH)),
            )
    }

    pub(super) fn view(&self, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
        let visit = self.visit.clone();
        let mut views = vec![
            KeyedView::new(
                "back",
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .on_click(ctx.callback(move |_| dispatch(Action::Back(visit.clone()))))
                    .content("Back to process details"),
            ),
            KeyedView::new("identity", caption(&format!("PID {}", self.identity.0))),
        ];
        if self.pending.is_some() {
            views.push(KeyedView::new(
                "loading",
                caption("Reading process memory…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = diagnostics::safe_text(error);
            let message = if self.reading.is_some() {
                format!("Previous reading · {error}")
            } else {
                error
            };
            views.push(KeyedView::new("error", caption(&message)));
        }
        if let Some(reading) = &self.reading {
            views.push(KeyedView::new(
                "sample-time",
                caption(&format!(
                    "Sampled · {}",
                    reading
                        .sampled_at
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M:%S %:z")
                )),
            ));
            views.extend(section(
                "Resident memory",
                reading.counters.resident(),
                "Resident memory counters unavailable",
            ));
            views.extend(section(
                "Proportional and private memory",
                reading.counters.rollup(),
                "Proportional memory unavailable",
            ));
        }
        views
    }
}

fn section(
    title: &'static str,
    counters: impl Iterator<Item = (&'static str, u64)>,
    unavailable: &'static str,
) -> Vec<KeyedView> {
    let mut rows: Vec<_> = counters
        .map(|(label, value)| KeyedView::new(label, detail(label, &bytes(value))))
        .collect();
    if rows.is_empty() {
        rows.push(KeyedView::new(title, caption(unavailable)));
    } else {
        rows.insert(0, KeyedView::new(title, caption(title)));
    }
    rows
}

impl TerminalApp {
    pub(super) fn process_memory_action(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        if let Action::Open(owner) = action {
            if self.health.process_memory.is_none()
                && self.health.handles.is_none()
                && let Some(identity) = self.health.process_inspection_identity(&owner)
                && let Some(source) = self.health.process_inspection_source()
            {
                self.health.process_memory = Some(Browser {
                    visit: Arc::new(()),
                    owner,
                    source,
                    identity,
                    pending: None,
                    reading: None,
                    error: None,
                });
                self.load_process_memory(ctx);
            }
            return;
        }
        let Some(memory) = &mut self.health.process_memory else {
            return;
        };
        match action {
            Action::Back(visit) if Arc::ptr_eq(&memory.visit, &visit) => {
                self.health.process_memory = None
            }
            Action::Refresh(visit)
                if Arc::ptr_eq(&memory.visit, &visit) && memory.pending.is_none() =>
            {
                self.load_process_memory(ctx);
            }
            Action::Loaded(ticket, result)
                if memory
                    .pending
                    .take_if(|pending| Arc::ptr_eq(&pending.ticket, &ticket))
                    .is_some() =>
            {
                match result {
                    Ok(reading) => memory.reading = Some(reading),
                    Err(error) => memory.error = Some(error),
                }
            }
            _ => {}
        }
    }

    fn load_process_memory(&mut self, ctx: &ComponentContext<Self>) {
        let Some(memory) = &self.health.process_memory else {
            return;
        };
        let Connection { pane, generation } = memory.source;
        let (pid, start_ticks) = memory.identity;
        let target = self
            .health_log_session()
            .filter(|session| session.pane_id == pane)
            .context("The selected SSH pane changed")
            .and_then(|session| session.health_target(generation));
        let memory = self.health.process_memory.as_mut().unwrap();
        memory.error = None;
        let target = match target {
            Ok(target) => target,
            Err(error) => {
                memory.error = Some(error.to_string());
                return;
            }
        };
        let (cancel, canceled) = oneshot::channel();
        let ticket = Arc::new(());
        memory.pending = Some(Pending {
            ticket: ticket.clone(),
            _cancel: cancel,
        });
        let rejected = dispatch(Action::Loaded(
            ticket.clone(),
            Err("Process memory worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = target
                    .process_memory_blocking(pid, start_ticks, canceled)
                    .map(|counters| {
                        Box::new(Reading {
                            counters,
                            sampled_at: Local::now().fixed_offset(),
                        })
                    })
                    .map_err(|error| format!("{error:#}"));
                dispatch(Action::Loaded(ticket, result))
            },
            rejected,
        );
    }
}
