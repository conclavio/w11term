//! Bind the log, storage and process actions to the same frozen observation.
use super::*;
use std::sync::Weak;
use w11term::ssh::health::{DiskUnit, JournalBootId, LogRange};

#[derive(Clone)]
enum Destination {
    Logs(LogDestination),
    Processes,
    Disk,
    Packets,
    FinishCapture,
    CompareIntervals,
    Rearm,
}

#[derive(Clone)]
pub struct Request {
    source: Connection,
    sample: Weak<Snapshot>,
    destination: Destination,
}

impl Request {
    pub(super) fn capture(source: Connection, sample: Weak<Snapshot>, active: bool) -> Self {
        Self {
            source,
            sample,
            destination: if active {
                Destination::FinishCapture
            } else {
                Destination::CompareIntervals
            },
        }
    }
}

impl TerminalApp {
    pub(in crate::app::health) fn inspect_spike(
        &mut self,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(reading) = &self.health.reading else {
            return;
        };
        if self.health.section() != Some(Section::Overview)
            || self.health.connection != Some(request.source)
            || !request.sample.ptr_eq(&Arc::downgrade(&reading.snapshot))
            || self.triage_session().is_none_or(|session| {
                session.pane_id != request.source.pane
                    || session.health_connection_generation() != Some(request.source.generation)
            })
        {
            return;
        }
        if matches!(request.destination, Destination::FinishCapture) {
            self.health.finish_capture();
            return;
        }
        if !self.health.sampling.paused() || !matches!(self.health.spike, Watch::Held(_)) {
            return;
        }
        if matches!(request.destination, Destination::CompareIntervals) {
            let Connection { pane, generation } = request.source;
            self.inspect_spike_intervals(flame_graph::Connection { pane, generation }, ctx);
            return;
        }
        if matches!(request.destination, Destination::Rearm) {
            self.health.rearm_spike();
            return;
        }
        if matches!(request.destination, Destination::Disk) {
            self.scan_health_spike(request.source, ctx);
            return;
        }
        if matches!(request.destination, Destination::Packets) {
            if let Watch::Held(trigger) = self.health.spike
                && let Some(id) = trigger.interface(&reading.snapshot)
                && let Some((name, index)) = network::capture_target(&id)
            {
                let Connection { pane, generation } = request.source;
                self.open_health_packet_capture(
                    flame_graph::Connection { pane, generation },
                    name.into(),
                    index,
                );
            }
            return;
        }
        let Destination::Logs(log) = request.destination else {
            if let Watch::Held(trigger) = self.health.spike
                && let Processes::Sample(sample) = &reading.snapshot.processes
            {
                self.health.open_processes(Some(process_order(
                    trigger.hit,
                    sample.readable_storage().is_some(),
                )));
            }
            return;
        };
        // Center the request on the Windows observation, even if the user
        // returned to the frozen reading much later from another pane.
        let Some(range) = LogRange::around_sample(reading.timestamp) else {
            return;
        };
        let boot = reading
            .snapshot
            .boot_id
            .as_deref()
            .and_then(JournalBootId::from_kernel_id);
        let browser = log
            .interval_browser(range, "Back to SSH Health", boot)
            .with_event(Some(reading.timestamp.to_utc()));
        self.open_health_inventory(browser);
    }
}

fn process_order(hit: Hit, storage: bool) -> process_list::Order {
    use process_list::Order;
    match hit {
        Hit::Ram { .. }
        | Hit::RamAvailable { .. }
        | Hit::SwapIn { .. }
        | Hit::SwapOut { .. }
        | Hit::MajorPageFaults { .. }
        | Hit::Swap { .. }
        | Hit::Oom { .. }
        | Hit::Pressure {
            series: PressureSeries::MemorySome | PressureSeries::MemoryFull,
            ..
        } => Order::Memory,
        Hit::DeviceBusy { .. }
        | Hit::DeviceReadWait { .. }
        | Hit::DeviceWriteWait { .. }
        | Hit::Root { .. }
        | Hit::RootInodes { .. }
        | Hit::Mount { .. }
        | Hit::MountInodes { .. }
        | Hit::MountFree { .. }
        | Hit::MountFreeInodes { .. }
        | Hit::Pressure {
            series: PressureSeries::IoSome | PressureSeries::IoFull,
            ..
        } if storage => Order::Storage,
        _ => Order::Cpu,
    }
}

#[derive(Clone)]
pub(super) struct Input {
    pub(super) source: Connection,
    pub(super) sample: Weak<Snapshot>,
    pub(super) hit: Hit,
    pub(super) interface: Option<network::InterfaceId>,
    pub(super) device: Option<Vec<u8>>,
    pub(super) capture_idle: bool,
    pub(super) can_rearm: bool,
    pub(super) sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.hit == other.hit
            && self.interface == other.interface
            && self.device == other.device
            && self.capture_idle == other.capture_idle
            && self.can_rearm == other.can_rearm
            && self.sample.ptr_eq(&other.sample)
    }
}

// Avoid rebuilding the flyout on every timer tick.
pub(super) struct Actions;

impl Component for Actions {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let Input {
            source,
            sample,
            hit,
            interface,
            device,
            capture_idle,
            can_rearm,
            sender,
        } = input.clone();
        let tip = "Open five minutes of logs around the spike · Time observed on Windows";
        let has_processes = sample
            .upgrade()
            .is_some_and(|s| matches!(s.processes, Processes::Sample(_)));
        let log_sample = sample.clone();
        let snapshot = sample.upgrade();
        let scan = snapshot.as_ref().and_then(|s| s.spike_mount(hit));
        let mut summary = if let Some(name) = device
            .as_deref()
            .or_else(|| interface.as_ref().map(|id| id.name.as_ref()))
        {
            format!(
                "Paused · {} · {}",
                packets::display(name),
                hit.description()
            )
        } else {
            format!("Paused · {}", hit.description())
        };
        if matches!(
            hit,
            Hit::Mount { .. }
                | Hit::MountInodes { .. }
                | Hit::MountFree { .. }
                | Hit::MountFreeInodes { .. }
        ) && let Some((mount, _)) = scan
        {
            summary.push_str(&format!(" · {}", mount_path(mount)));
        }
        let logs = Button::new()
            .automation_name("Logs around health spike")
            .automation_help_text(tip)
            .style(ButtonStyle::Subtle)
            .horizontal_alignment(HorizontalAlignment::Left)
            .padding(Thickness::new(3., 0., 3., 0.))
            .content(
                Grid::new()
                    .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                    .column_spacing(6.)
                    .children((
                        FontIcon::new().glyph("\u{e823}"),
                        caption(&summary)
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center),
                        FontIcon::new().grid_column(2).glyph("\u{e70d}"),
                    ))
                    .tooltip_with(title_tools::below(tip)),
            )
            .menu(LogDestination::menu(sender.clone(), move |destination| {
                Message::Health(Action::InspectSpike(Request {
                    source,
                    sample: log_sample.clone(),
                    destination: Destination::Logs(destination),
                }))
            }));
        let help = if !can_rearm {
            "Cancel a background watch to free a slot for this watch"
        } else if matches!(hit, Hit::Oom { .. }) {
            "Resume with a fresh baseline and watch for the next OOM kill"
        } else if matches!(hit, Hit::PacketProblems { .. }) {
            "Resume with a fresh baseline and watch for new packet errors or drops"
        } else if matches!(hit, Hit::NetworkRx { .. } | Hit::NetworkTx { .. }) {
            "Resume with a fresh baseline and watch again after traffic falls below the limit"
        } else if matches!(
            hit,
            Hit::DeviceReadWait { .. } | Hit::DeviceWriteWait { .. }
        ) {
            "Resume with a fresh baseline and watch again after a measured wait below the limit"
        } else if matches!(hit, Hit::DeviceBusy { .. }) {
            "Resume with a fresh baseline and watch again after disk activity falls below the limit"
        } else if matches!(hit, Hit::MountFree { .. } | Hit::MountFreeInodes { .. }) {
            "Resume now and watch again after free capacity rises above the limit"
        } else {
            "Resume now and watch again after usage falls below the limit"
        };
        let next = sample.clone();
        let rearm = title_tools::button("Watch for next health spike")
            .automation_help_text(help)
            .is_enabled(can_rearm)
            .width(32.)
            .height(32.)
            .grid_column(3)
            .on_click(sender.callback(move |_| {
                Message::Health(Action::InspectSpike(Request {
                    source,
                    sample: next.clone(),
                    destination: Destination::Rearm,
                }))
            }))
            .content(
                FontIcon::new()
                    .glyph("\u{e8ee}")
                    .tooltip_with(title_tools::below(help)),
            );
        let investigate =
            if let Some((name, _)) = interface.as_ref().and_then(network::capture_target) {
                let label = format!("Capture packets on {name}…");
                let frozen = sample.clone();
                title_tools::button(&label)
                    .grid_column(2)
                    .width(32.)
                    .height(32.)
                    .is_enabled(capture_idle)
                    .on_click(sender.callback(move |_| {
                        Message::Health(Action::InspectSpike(Request {
                            source,
                            sample: frozen.clone(),
                            destination: Destination::Packets,
                        }))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e968}")
                            .tooltip_with(title_tools::below(label)),
                    )
            } else if let Some((mount, unit)) = scan {
                let resource = match unit {
                    DiskUnit::Inodes => "inode",
                    DiskUnit::Space => "disk",
                };
                let label = format!("Scan current {resource} use on {}", mount_path(mount));
                let frozen = sample.clone();
                title_tools::button(&label)
                    .grid_column(2)
                    .width(32.)
                    .height(32.)
                    .on_click(sender.callback(move |_| {
                        Message::Health(Action::InspectSpike(Request {
                            source,
                            sample: frozen.clone(),
                            destination: Destination::Disk,
                        }))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph("\u{eda2}")
                            .tooltip_with(title_tools::below(label)),
                    )
            } else {
                View::empty()
            };
        let processes: View = if has_processes {
            title_tools::button("Processes at health spike")
                .width(32.)
                .height(32.)
                .grid_column(1)
                .on_click(sender.callback(move |_| {
                    Message::Health(Action::InspectSpike(Request {
                        source,
                        sample: sample.clone(),
                        destination: Destination::Processes,
                    }))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e9d2}")
                        .tooltip_with(title_tools::below(
                            "Show processes at the time of the spike",
                        )),
                )
        } else {
            View::empty()
        };
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.)
            .children((logs, processes, investigate, rearm))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use process_list::Order;

    #[test]
    fn spike_type_chooses_a_relevant_ranking_with_available_data() {
        let pressure = |series| Hit::Pressure {
            series,
            basis_points: 42,
            limit_basis_points: 10,
        };
        assert!(
            process_order(
                Hit::Core {
                    core: 7,
                    percent: 99,
                    limit: 95
                },
                true
            ) == Order::Cpu
        );
        assert!(
            process_order(
                Hit::Ram {
                    percent: 89,
                    limit: 80
                },
                true
            ) == Order::Memory
        );
        assert!(process_order(Hit::Oom { count: 1 }, false) == Order::Memory);
        assert!(
            process_order(
                Hit::RamAvailable {
                    available_bytes: 0,
                    limit_bytes: 0
                },
                true
            ) == Order::Memory
        );
        assert!(process_order(pressure(PressureSeries::MemorySome), true) == Order::Memory);
        assert!(process_order(pressure(PressureSeries::IoFull), true) == Order::Storage);
        assert!(process_order(pressure(PressureSeries::IoFull), false) == Order::Cpu);
        for hit in [
            Hit::MountFree {
                mount_id: 2,
                available_bytes: 500,
                limit_bytes: 501,
            },
            Hit::MountFreeInodes {
                mount_id: 2,
                free_inodes: 0,
                limit_inodes: 50,
            },
            Hit::Mount {
                mount_id: 2,
                percent: 90,
                limit: 90,
            },
            Hit::MountInodes {
                mount_id: 2,
                percent: 90,
                limit: 90,
            },
            Hit::Root {
                percent: 99,
                limit: 90,
            },
            Hit::RootInodes {
                percent: 100,
                limit: 90,
            },
        ] {
            assert!(process_order(hit, true) == Order::Storage);
            assert!(process_order(hit, false) == Order::Cpu);
        }
    }
}
