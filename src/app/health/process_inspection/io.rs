use super::*;
use w11term::ssh::health::process_io::{IoReading, Unit};

impl Browser {
    fn traceable_io(&self) -> Option<&Arc<IoSnapshot>> {
        if self.pending.is_some() || self.error.is_some() || self.watch.stale() {
            return None;
        }
        match &self.reading.as_deref()?.details {
            Details::Io(snapshot) => Some(snapshot),
            _ => None,
        }
    }

    pub(super) fn io_trace_button(
        &self,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<View> {
        let snapshot = Arc::downgrade(self.traceable_io()?);
        app.inspection_capture_source(self)?;
        let visit = self.visit.clone();
        Some(process_tools::button(
            "Trace file I/O",
            "\u{e9d9}",
            true,
            ctx.callback(move |_| dispatch(Action::TraceIo(visit.clone(), snapshot.clone()))),
        ))
    }
}

impl TerminalApp {
    pub(super) fn trace_io(&mut self, visit: &Arc<()>, snapshot: &std::sync::Weak<IoSnapshot>) {
        let Some(view) = &self.health.process_inspection else {
            return;
        };
        if !Arc::ptr_eq(&view.visit, visit)
            || !view
                .traceable_io()
                .is_some_and(|current| snapshot.ptr_eq(&Arc::downgrade(current)))
        {
            return;
        }
        let (pid, started) = view.identity;
        let Some(source) = self.prepare_inspection_capture() else {
            return;
        };
        self.health.pending = None;
        self.health.trace_draft = Some(syscall_view::ProcessDraft::files(source, pid, started));
    }
}

pub(super) fn rows(snapshot: &IoSnapshot) -> Vec<KeyedView> {
    let mut rows = vec![KeyedView::new(
        "io-interval",
        caption(&format!(
            "I/O rates over {:.2} s",
            snapshot.interval.as_secs_f64(),
        )),
    )];
    rows.extend(section(
        "Storage accounting",
        snapshot.storage().map(format_counter),
        "Storage counters unavailable",
    ));
    rows.extend(section(
        "Read and write calls",
        snapshot.calls().map(format_counter),
        "Read and write call counters unavailable",
    ));
    rows
}

fn format_counter(reading: IoReading) -> (&'static str, String) {
    let total = match reading.unit {
        Unit::Bytes => bytes(reading.total),
        Unit::Calls => format!("{} calls", reading.total),
    };
    let rate = match (reading.rate, reading.unit) {
        (None, _) => "Rate unavailable".to_owned(),
        (Some(rate), Unit::Bytes) => format!("{}/s", bytes(rate)),
        (Some(tenths), Unit::Calls) => format!("{}.{} calls/s", tenths / 10, tenths % 10),
    };
    (reading.label, format!("{rate} · {total} total"))
}
