//! Process rankings belong only to the live, in-memory Health window.
//! Share the bounded top rows, never a full process sample or its arguments.
use super::*;

#[derive(Clone, Default)]
pub(super) struct Peaks {
    pub(super) cpu: Option<Ranking>,
    pub(super) memory: Option<Ranking>,
}

#[derive(Clone)]
pub(super) struct Ranking {
    pub(super) at: DateTime<FixedOffset>,
    pub(super) percent: u8,
    pub(super) rows: Arc<[RankedProcess]>,
    pub(super) partial: bool,
}

impl Peaks {
    pub(super) fn observe(
        &mut self,
        at: DateTime<FixedOffset>,
        peaks: [Option<u8>; 2],
        current: [Option<u8>; 2],
        rankings: Option<&Rankings>,
    ) {
        let cpu = rankings.and_then(|r| Some((r.cpu.as_ref()?, r.cpu_partial)));
        let memory = rankings.map(|r| (&r.memory, r.memory_partial));
        for (saved, peak, reading, sample) in [
            (&mut self.cpu, peaks[0], current[0], cpu),
            (&mut self.memory, peaks[1], current[1], memory),
        ] {
            // A higher aggregate replaces the old peak even without process
            // data. On a tie keep the newest available matching ranking.
            if saved.as_ref().is_some_and(|r| Some(r.percent) != peak) {
                *saved = None;
            }
            if reading == peak
                && let (Some(percent), Some((rows, partial))) = (reading, sample)
            {
                *saved = Some(Ranking {
                    at,
                    percent,
                    rows: rows.clone(),
                    partial,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn readings(pid: u32) -> Rankings {
        let rows: Arc<[_]> = Arc::from([RankedProcess {
            pid,
            started: 1,
            name: "worker".into(),
            amount: 1234,
        }]);
        Rankings {
            cpu: Some(rows.clone()),
            memory: rows,
            cpu_partial: true,
            memory_partial: false,
            process_rows: Arc::default(),
            storage: None,
        }
    }

    #[test]
    fn refreshes_keep_independent_peak_samples_and_a_frozen_view() {
        let first = chrono::Local::now().fixed_offset();
        let later = first + chrono::Duration::seconds(1);
        let mut peaks = Peaks::default();
        let initial = [Some(91), Some(52)];
        peaks.observe(first, initial, initial, Some(&readings(31)));
        let frozen = peaks.clone();
        peaks.observe(
            later,
            [Some(91), Some(73)],
            [Some(22), Some(73)],
            Some(&readings(42)),
        );
        let cpu = peaks.cpu.unwrap();
        let ram = peaks.memory.unwrap();
        assert_eq!(
            (cpu.at, cpu.rows[0].pid, cpu.percent, cpu.partial),
            (first, 31, 91, true)
        );
        assert_eq!(
            (ram.at, ram.rows[0].pid, ram.percent, ram.partial),
            (later, 42, 73, false)
        );
        assert_eq!(frozen.memory.unwrap().rows[0].pid, 31);
    }

    #[test]
    fn unsampled_higher_peak_clears_old_rows_and_tied_readings_can_fill_gaps() {
        let at = chrono::Local::now().fixed_offset();
        let mut peaks = Peaks::default();
        let low = [Some(1), Some(10)];
        let high = [Some(99), Some(10)];
        peaks.observe(at, low, low, Some(&readings(31)));
        peaks.observe(at, high, high, None);
        assert!(peaks.cpu.is_none());
        assert_eq!(peaks.memory.as_ref().unwrap().rows[0].pid, 31);
        peaks.observe(at, high, low, Some(&readings(42)));
        assert!(peaks.cpu.is_none());
        assert_eq!(peaks.memory.unwrap().rows[0].pid, 42);
        let mut peaks = Peaks::default();
        let mut zero = readings(5);
        zero.cpu = None;
        peaks.observe(at, high, high, Some(&zero));
        assert!(peaks.cpu.is_none());
        zero.cpu = Some(Arc::default());
        peaks.observe(at, high, high, Some(&zero));
        assert!(peaks.cpu.unwrap().rows.is_empty());
    }
}
