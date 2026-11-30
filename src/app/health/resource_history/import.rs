use super::*;
use anyhow::Result;
use std::path::Path;
use w11term::ssh::health::saved::history::SavedHistory;

pub(super) struct Opened {
    pub(super) endpoint: String,
    pub(super) sampled_at: DateTime<FixedOffset>,
    pub(super) stale: bool,
    pub(super) window: Window,
}

impl Opened {
    pub(super) fn open(path: &Path) -> Result<Self> {
        Ok(Self::from_history(SavedHistory::open(path)?))
    }

    #[cfg(test)]
    pub(super) fn parse(bytes: &[u8]) -> Result<Self> {
        Ok(Self::from_history(SavedHistory::parse(bytes)?))
    }

    fn from_history(history: SavedHistory) -> Self {
        let endpoint = history.endpoint_label();
        let measured = history
            .measured
            .into_iter()
            .map(|sample| {
                Arc::new(Slot {
                    number: sample.number,
                    last_sampled_at: Some(sample.sampled_at),
                    total: sample.total_cpu,
                    cores: sample.cores,
                    memory: MemoryUsage {
                        ram: sample.ram,
                        swap: sample.swap,
                    },
                    pressure: sample.pressure,
                    network: sample.network,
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
            },
        }
    }
}
