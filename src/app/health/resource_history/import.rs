use super::*;
use anyhow::Result;
use w11term::ssh::health::saved::history::SavedHistory;

pub(super) struct Opened {
    pub(super) endpoint: Endpoint,
    pub(super) sampled_at: DateTime<FixedOffset>,
    pub(super) stale: bool,
    pub(super) window: Window,
}

pub(super) struct Endpoint {
    host: String,
    user: String,
    port: u16,
}

impl Endpoint {
    pub(super) fn new((host, user, port): (&str, &str, u16)) -> Self {
        Self {
            host: host.to_owned(),
            user: user.to_owned(),
            port,
        }
    }

    pub(super) fn label(&self) -> String {
        diagnostics::ssh_endpoint(
            &diagnostics::safe_text(&self.user),
            &diagnostics::safe_text(&self.host),
            self.port,
        )
    }

    pub(super) fn parts(&self) -> (&str, &str, u16) {
        (&self.host, &self.user, self.port)
    }
}

impl Opened {
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        Ok(Self::from_history(SavedHistory::parse(bytes)?))
    }

    pub(super) fn from_history(history: SavedHistory) -> Self {
        let endpoint = Endpoint::new(history.endpoint_parts());
        let measured = history
            .measured
            .into_iter()
            .map(|sample| {
                Arc::new(Slot {
                    number: sample.number,
                    processes: Default::default(),
                    last_sampled_at: Some(sample.sampled_at),
                    total: sample.total_cpu,
                    cores: sample.cores,
                    memory: MemoryUsage {
                        ram: sample.ram,
                        swap: sample.swap,
                    },
                    memory_activity: sample.memory_activity,
                    oom_kills_since_boot: sample.oom_kills_since_boot,
                    oom_increase: sample.oom_increase,
                    pressure: sample.pressure,
                    network: sample.network,
                    packet_problem_peaks: sample.packet_problem_peaks,
                    block: sample.block,
                })
            })
            .collect();
        Self {
            endpoint,
            sampled_at: history.sampled_at,
            stale: history.stale,
            window: Window {
                latest: SLOTS as u64 - 1,
                measured,
                boot_id: history.boot_id,
            },
        }
    }
}
