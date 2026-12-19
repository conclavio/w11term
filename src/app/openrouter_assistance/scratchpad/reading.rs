//! Process-free SSH Health readings, retained only in this analysis.
use super::*;
use std::time::Instant;
use tokio::sync::oneshot;
use w11term::ssh::health::{
    ActivityCounters, ActivityInterval, Memory, PressureStalls, ProcessScope,
    memory_activity::Metric,
};

pub(super) struct Request {
    pub(super) ticket: Arc<()>,
    pub(super) source: Source,
    pub(super) timed: bool,
    revision: Arc<()>,
    // Dropping the tab or stopping the request cancels the SSH read.
    _cancel: oneshot::Sender<()>,
}

pub struct Reading {
    text: String,
    timing: String,
    start: Option<Box<ActivityCounters>>,
    counters: Option<Box<ActivityCounters>>,
}

pub(super) fn interval_label(interval: ActivityInterval) -> String {
    let mut line = format!(
        "Local interval · SSH Health over {} s",
        interval.elapsed.as_secs_f64()
    );
    if let Some(total) = interval.cpu {
        let _ = write!(line, " · CPU busy {total}%");
    }
    if let Some((core, busy)) = interval.busiest {
        let _ = write!(line, " · Busiest CPU {core} at {busy}%");
    }
    for metric in Metric::ALL {
        if let Some(rate) = interval.memory.get(metric) {
            let _ = write!(line, " · {} {}", metric.label(), metric.format(rate));
        }
    }
    if let Some(kills) = interval.oom_kills {
        let _ = write!(line, " · OOM kills {kills}");
    }
    for (label, time) in interval.pressure.measurements() {
        let micros = time.as_micros();
        let _ = write!(
            line,
            " · {label} stalls {}.{:03} ms",
            micros / 1000,
            micros % 1000
        );
    }
    if let Some(disk) = interval.disk {
        let usage = disk.usage;
        let _ = write!(
            line,
            " · Busiest block device over {} s · Busy {}% · Read {} B/s · Write {} B/s",
            disk.elapsed.as_secs_f64(),
            usage.busy_percent,
            usage.read_bytes_per_second,
            usage.write_bytes_per_second,
        );
        if usage.timing.has_values() {
            let _ = write!(line, " · {}", usage.timing.summary());
        }
    }
    if let Some(link) = interval.network {
        let _ = write!(
            line,
            " · Highest traffic interface over {} s · RX {} B/s · TX {} B/s",
            link.elapsed.as_secs_f64(),
            link.rx_bytes_per_second,
            link.tx_bytes_per_second,
        );
        if let Some(p) = link.problems {
            let _ = write!(
                line,
                " · RX errors {} · RX drops {} · TX errors {} · TX drops {}",
                p.receive_errors, p.receive_drops, p.transmit_errors, p.transmit_drops,
            );
        }
    }
    line
}

// Whitelist numeric measurements. A single sample gives load averages,
// not a CPU utilization interval. Keep identifying strings out of the entry.
fn evidence(load: [f64; 3], cores: usize, memory: &Memory, pressure: &PressureStalls) -> String {
    let [short, medium, long] = load;
    let logical = if cores == 0 {
        "unavailable".into()
    } else {
        cores.to_string()
    };
    let mut text = format!(
        "SSH Health snapshot\nLogical CPUs · {logical}\nLoad average (1, 5, 15 min) · {short:.2} / {medium:.2} / {long:.2}\nRAM available · {} of {} KiB",
        memory.available / 1024,
        memory.total / 1024
    );
    if memory.swap_total == 0 {
        text.push_str("\nSwap · none reported");
    } else {
        let _ = write!(
            text,
            "\nSwap used · {} of {} KiB",
            memory.swap_total.saturating_sub(memory.swap_free) / 1024,
            memory.swap_total / 1024
        );
    }
    if !pressure.available() {
        text.push_str("\nPressure stall information (PSI) · unavailable");
        return text;
    }
    text.push_str("\nPressure stall information (PSI) · % of time over 10, 60, 300 s");
    for (label, values) in [
        ("CPU some", pressure.cpu_some),
        ("Memory some", pressure.memory.some),
        ("Memory full", pressure.memory.full),
        ("I/O some", pressure.io.some),
        ("I/O full", pressure.io.full),
    ] {
        if let Some([short, medium, long]) = values {
            let _ = write!(text, "\n{label} · {short:.2} / {medium:.2} / {long:.2}");
        } else {
            let _ = write!(text, "\n{label} · unavailable");
        }
    }
    text
}

impl TerminalApp {
    pub(super) fn collect_health_reading(
        &mut self,
        id: TabId,
        source: Source,
        timed: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let target = self.check_pane(source).and_then(|(_, _, live)| {
            live.session
                .health_target(source.1)
                .map_err(|e| format!("{e:#}"))
        });
        let Some(page) = self.openrouter_page(id) else {
            return;
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => return page.scratchpad.fail(error),
        };
        let Some((ticket, cancel)) = page.begin_health_reading(source, timed) else {
            return;
        };
        let rejected = event(
            id,
            Edit::HealthReady(ticket.clone(), Err("SSH Health worker unavailable.".into())),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let start = Instant::now();
                let result = if timed {
                    target
                        .measure_activity_blocking(cancel)
                        .map(|(after, before)| (after, Some(Box::new(before))))
                } else {
                    target
                        .sample_blocking(ProcessScope::None, cancel)
                        .map(|after| (after, None))
                }
                .map(|(snapshot, first)| Reading {
                    start: first,
                    timing: format!(
                        "Collected {} · Elapsed {}",
                        chrono::Local::now().format("%Y-%m-%d %H:%M:%S %:z"),
                        command_history::elapsed_label(start.elapsed().as_millis() as u64)
                    ),
                    text: evidence(
                        snapshot.load,
                        snapshot.cores.len(),
                        &snapshot.memory,
                        &snapshot.pressure,
                    ),
                    counters: snapshot.into_activity_counters().map(Box::new),
                })
                .map_err(|e| format!("Could not collect SSH Health · {e:#}"));
                event(id, Edit::HealthReady(ticket, result))
            },
            rejected,
        );
    }

    pub(super) fn health_reading_ready(
        &mut self,
        id: TabId,
        ticket: Arc<()>,
        result: Result<Reading, String>,
    ) {
        let Some(source) = self
            .openrouter_page(id)
            .and_then(|page| page.scratchpad.sample.as_ref())
            .filter(|sample| Arc::ptr_eq(&sample.ticket, &ticket))
            .map(|sample| sample.source)
        else {
            return;
        };
        let live = self
            .suggestion_source(Some(source))
            .is_some_and(|(_, tab)| {
                !tab.read_only.get() && tab.session.health_connection_generation() == Some(source.1)
            });
        if let Some(page) = self.openrouter_page(id) {
            page.finish_health_reading(&ticket, live, result);
        }
    }
}

impl PageState {
    pub(super) fn can_measure_health(
        &self,
        ticket: &Arc<()>,
        number: u64,
        revision: &Arc<()>,
    ) -> bool {
        let pad = &self.scratchpad;
        self.pending.is_none()
            && !self.redaction_pending()
            && !pad.results.is_full()
            && pad.finder.is_none()
            && pad.editor_number == number
            && Arc::ptr_eq(&pad.revision, revision)
            && pad
                .editing
                .as_ref()
                .is_some_and(|open| Arc::ptr_eq(open, ticket))
            && pad
                .results
                .entries
                .iter()
                .any(|e| Arc::ptr_eq(ticket, &e.ticket) && e.is_health())
    }

    fn begin_health_reading(
        &mut self,
        source: Source,
        timed: bool,
    ) -> Option<(Arc<()>, oneshot::Receiver<()>)> {
        let pad = &mut self.scratchpad;
        pad.activity = None;
        if pad.origin.is_some_and(|old| old != source) {
            pad.fail(
                "Clear the scratchpad before collecting from a different SSH connection.".into(),
            );
            return None;
        }
        if pad.results.is_full() {
            pad.fail("The scratchpad holds 12 results. Remove one before collecting more.".into());
            return None;
        }
        self.review = None;
        pad.dismiss();
        let (ticket, _) = self.begin("Collecting SSH Health…", false);
        self.status = None;
        let (sender, receiver) = oneshot::channel();
        self.scratchpad.sample = Some(Request {
            ticket: ticket.clone(),
            source,
            timed,
            revision: self.scratchpad.revision.clone(),
            _cancel: sender,
        });
        Some((ticket, receiver))
    }

    fn finish_health_reading(
        &mut self,
        ticket: &Arc<()>,
        live: bool,
        result: Result<Reading, String>,
    ) {
        if !self
            .scratchpad
            .sample
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(&s.ticket, ticket))
            || self
                .pending
                .take_if(|p| Arc::ptr_eq(&p.ticket, ticket))
                .is_none()
        {
            return;
        }
        let source = self.check_source();
        let pad = &mut self.scratchpad;
        let sample = pad.sample.take().unwrap();
        let reading = match result {
            Ok(reading) => reading,
            Err(reason) => return pad.fail(reason),
        };
        if !live
            || source != Some(sample.source)
            || pad.origin.is_some_and(|old| old != sample.source)
            || !Arc::ptr_eq(&sample.revision, &pad.revision)
            || pad.results.is_full()
        {
            return pad.fail(
                "The SSH connection or scratchpad changed. Discarded the Health reading.".into(),
            );
        }
        let mut entry = results::Entry::health(reading.text, reading.timing);
        let available = reading.counters.is_some();
        let measured = pad
            .results
            .measure_health(&mut entry, reading.counters, reading.start);
        pad.notice = Some(Notice {
            message: if measured {
                "SSH Health added with measured activity. Review before including."
            } else if !available {
                "Snapshot added. This host did not supply a boot ID for interval measurements."
            } else if sample.timed {
                "Snapshot added. The two readings did not contain comparable counters."
            } else {
                "SSH Health added. Collect again within 30 seconds for activity between readings."
            }
            .into(),
            ticket: entry.ticket.clone(),
            anchor: Some(ElementRef::new()),
        });
        pad.results.entries.push(entry);
        pad.origin = source;
        pad.invalidate_results();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: Source = (9, 2);

    fn page() -> PageState {
        let mut page = PageState::default();
        page.task = Some(Task::Triage);
        page.scratchpad.triage = Some(SOURCE);
        page.evidence = "report".into();
        page
    }

    fn reading() -> Reading {
        Reading {
            timing: "local time".into(),
            text: "SSH Health snapshot\nRAM available".into(),
            start: None,
            counters: None,
        }
    }

    #[test]
    fn measured_interval_names_only_available_activity_including_zero() {
        let text = interval_label(ActivityInterval {
            elapsed: std::time::Duration::from_millis(5250),
            cpu: Some(25),
            busiest: Some((7, 100)),
            memory: w11term::ssh::health::memory_activity::Rates {
                swap_out_millipages_per_second: Some(0),
                ..Default::default()
            },
            pressure: Default::default(),
            oom_kills: Some(2),
            disk: None,
            network: None,
        });
        assert_eq!(
            text,
            "Local interval · SSH Health over 5.25 s · CPU busy 25% · Busiest CPU 7 at 100% · Swap out 0.000 pages/s · OOM kills 2"
        );
    }

    #[test]
    fn device_activity_labels_use_their_own_windows_and_skip_unknown_counters() {
        use w11term::ssh::health::{BlockIoTiming, BlockIoUsage, DiskActivity, InterfaceActivity};
        let text = interval_label(ActivityInterval {
            elapsed: std::time::Duration::from_secs(5),
            cpu: None,
            busiest: None,
            memory: Default::default(),
            pressure: Default::default(),
            oom_kills: None,
            disk: Some(DiskActivity {
                elapsed: std::time::Duration::from_secs(4),
                usage: BlockIoUsage {
                    busy_percent: 80,
                    read_bytes_per_second: 0,
                    write_bytes_per_second: 7500,
                    timing: BlockIoTiming {
                        write_wait_micros: Some(3456),
                        ..Default::default()
                    },
                },
            }),
            network: Some(InterfaceActivity {
                elapsed: std::time::Duration::from_millis(5050),
                rx_bytes_per_second: 0,
                tx_bytes_per_second: 12,
                problems: None,
            }),
        });
        assert!(
            text.contains("Busiest block device over 4 s · Busy 80% · Read 0 B/s · Write 7500 B/s")
        );
        assert!(text.contains("Write wait 3.456 ms"));
        assert!(text.contains("Highest traffic interface over 5.05 s · RX 0 B/s · TX 12 B/s"));
        assert!(!text.contains("drops"));
    }

    #[test]
    fn health_distinguishes_absent_data_from_zero_and_reports_units() {
        let mut memory = Memory {
            total: 8192 * 1024,
            available: 4096 * 1024,
            free: 0,
            cache: 0,
            buffers: 0,
            swap_total: 0,
            swap_free: 0,
        };
        let mut pressure = PressureStalls::default();
        let load = [1.2, 0.36, 0.1];
        let text = evidence(load, 0, &memory, &pressure);
        assert!(text.contains("Logical CPUs · unavailable"));
        assert!(text.contains("RAM available · 4096 of 8192 KiB"));
        assert!(text.contains("Swap · none reported"));
        assert!(text.contains("(PSI) · unavailable"));
        memory.swap_total = 2048 * 1024;
        memory.swap_free = 1024 * 1024;
        pressure.cpu_some = Some([0.0, 3.5, 0.0]);
        let text = evidence(load, 8, &memory, &pressure);
        assert!(text.contains("Logical CPUs · 8"));
        assert!(text.contains("1.20 / 0.36 / 0.10"));
        assert!(text.contains("Swap used · 1024 of 2048 KiB"));
        assert!(text.contains("CPU some · 0.00 / 3.50 / 0.00"));
        assert!(text.contains("Memory some · unavailable"));
    }

    #[test]
    fn only_the_current_health_editor_can_request_a_timed_sample() {
        let mut page = page();
        let (ticket, _rx) = page.begin_health_reading(SOURCE, false).unwrap();
        page.finish_health_reading(&ticket, true, Ok(reading()));
        let pad = &mut page.scratchpad;
        assert!(pad.notice.as_ref().unwrap().message.contains("boot ID"));
        let key = pad.results.entries[0].ticket.clone();
        let revision = pad.revision.clone();
        let editor = pad.editor_number;
        pad.editing = Some(key.clone());
        assert!(page.can_measure_health(&key, editor, &revision));
        assert!(!page.can_measure_health(&key, editor + 1, &revision));
        assert!(!page.can_measure_health(&key, editor, &Arc::new(())));
        let (request, mut rx) = page.begin_health_reading(SOURCE, true).unwrap();
        assert!(!page.can_measure_health(&key, editor, &revision));
        assert!(page.scratchpad.sample.as_ref().unwrap().timed);
        page.finish_health_reading(&request, true, Err("Stopped".into()));
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Closed));
        page.finish_health_reading(&request, true, Ok(reading()));
        assert_eq!(page.scratchpad.results.entries.len(), 1);
    }

    #[test]
    fn health_is_editable_and_comparable_but_never_runnable() {
        let mut page = page();
        for _ in 0..2 {
            let (ticket, _rx) = page.begin_health_reading(SOURCE, false).unwrap();
            page.finish_health_reading(&ticket, true, Ok(reading()));
        }
        assert!(page.attachment.is_none());
        assert_eq!(page.scratchpad.origin, Some(SOURCE));
        assert!(page.begin_health_reading((9, 3), false).is_none());
        let results = &mut page.scratchpad.results;
        let ticket = results.entries[0].ticket.clone();
        results.edit(&ticket, "Command · uptime\rchanged".into());
        assert_eq!(results.entries[0].heading(), "SSH Health snapshot");
        assert!(!results.entries[0].can_recheck());
        assert!(results.pairs().is_some());
        let staged = results.combined(16384).unwrap();
        assert!(staged.contains("changed"));
        assert!(!staged.contains("local time"));
        assert!(results.select_group(results::Group::Latest));
        assert!(!results.entries[0].included && results.entries[1].included);
        assert!(results.select_group(results::Group::LatestPairs));
        assert!(page.repeat_count().is_none());
    }

    #[test]
    fn stopped_late_or_stale_samples_cannot_populate_a_changed_scratchpad() {
        let mut page = page();
        let (old, mut receiver) = page.begin_health_reading(SOURCE, false).unwrap();
        page.finish_health_reading(&old, true, Err("stopped".into()));
        assert!(matches!(
            receiver.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        let (ticket, _rx) = page.begin_health_reading(SOURCE, false).unwrap();
        page.finish_health_reading(&old, true, Ok(reading()));
        assert!(page.scratchpad.busy() && page.pending.is_some());
        page.finish_health_reading(&ticket, false, Ok(reading()));
        assert!(!page.scratchpad.busy() && page.pending.is_none());
        let (ticket, _rx) = page.begin_health_reading(SOURCE, false).unwrap();
        page.scratchpad.invalidate_results();
        page.finish_health_reading(&ticket, true, Ok(reading()));
        assert!(page.scratchpad.results.entries.is_empty());
        assert!(page.scratchpad.origin.is_none());
    }
}
