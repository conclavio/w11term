//! Paired /proc/PID/stat CPU counters. The collector matches PID, start ticks
//! and command across snapshots, then emits only processes with CPU activity.
use super::counter;
use std::{collections::BTreeSet, num::NonZeroU32};

pub struct Interval<'a> {
    /// Includes matched processes that were idle for the entire interval.
    pub matched: usize,
    pub elapsed_seconds: f64,
    pub processes: Vec<Reading<'a>>,
}

pub struct Reading<'a> {
    pub pid: NonZeroU32,
    pub command: &'a str,
    pub start_ticks: u64,
    /// Percent of one logical CPU. Multithreaded processes can exceed 100%.
    pub cpu: f64,
    /// One-based line in the original stdout, including the header.
    pub line: usize,
}

fn centiseconds(value: &str) -> Option<u64> {
    let (seconds, fraction) = value.split_once('.')?;
    if fraction.len() != 2 {
        return None;
    }
    counter(seconds)?
        .checked_mul(100)?
        .checked_add(counter(fraction)?)
}

/// Parse one complete proc-cpu-v1 sample, busiest processes first.
pub fn parse(text: &str) -> Option<Interval<'_>> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let header = lines.next()?;
    if header.len() > 128 {
        return None;
    }
    let mut fields = header.split('\t');
    let "proc-cpu-v1" = fields.next()? else {
        return None;
    };
    let hz = counter(fields.next()?)?;
    let start = centiseconds(fields.next()?)?;
    let elapsed = centiseconds(fields.next()?)?.checked_sub(start)?;
    let matched = usize::try_from(counter(fields.next()?)?).ok()?;
    if fields.next().is_some()
        || !(1..=1_000_000).contains(&hz)
        || !(1..=5_000).contains(&elapsed)
        || !(1..=4096).contains(&matched)
    {
        return None;
    }

    // /proc/uptime truncates to hundredths. A candidate must already exist
    // before the next hundredth, even on hosts with more than 100 ticks/s.
    let start_limit = (u128::from(start) + 1) * u128::from(hz);
    let mut seen = BTreeSet::new();
    let mut processes = Vec::new();
    for (index, row) in lines.enumerate() {
        if index >= matched || row.len() > 192 {
            return None;
        }
        let mut fields = row.split('\t');
        let pid = NonZeroU32::new(u32::try_from(counter(fields.next()?)?).ok()?)?;
        let start_ticks = counter(fields.next()?)?;
        let user = counter(fields.next()?)?;
        let system = counter(fields.next()?)?;
        let user_delta = counter(fields.next()?)?.checked_sub(user)?;
        let system_delta = counter(fields.next()?)?.checked_sub(system)?;
        let ticks = user_delta.checked_add(system_delta)?;
        let command = fields.next()?;
        if fields.next().is_some()
            || pid.get() > 4_194_304
            || !seen.insert(pid)
            || u128::from(start_ticks) * 100 >= start_limit
            || ticks == 0
            || !(1..=64).contains(&command.len())
            || !command.bytes().all(|b| (b' '..=b'~').contains(&b))
        {
            return None;
        }
        // Subtract the integer counters before converting to floating point.
        // Scale by 100 for percent and by 100 for centiseconds.
        let cpu = ticks.checked_mul(10_000)? as f64 / (hz * elapsed) as f64;
        processes.push(Reading {
            pid,
            command,
            start_ticks,
            cpu,
            line: index + 2,
        });
    }
    processes.sort_unstable_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.pid.cmp(&b.pid)));
    Some(Interval {
        matched,
        elapsed_seconds: elapsed as f64 / 100.0,
        processes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "proc-cpu-v1\t100\t10.75\t12.75\t4\n";
    const ROW: &str = "9\t1075\t10\t20\t60\t70\tworker ) #9\n";

    #[test]
    fn ranks_by_interval_cpu_and_preserves_pid_identity_and_source_lines() {
        let text = format!(
            "{HEADER}{ROW}42\t0\t100\t10\t350\t60\t renderer ) \n3\t22\t5\t1\t105\t1\tworker\n"
        );
        let interval = parse(&text).unwrap();
        assert_eq!(interval.matched, 4);
        assert_eq!(interval.elapsed_seconds, 2.0);
        let rows = &interval.processes;
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].command, " renderer ) ");
        assert_eq!(rows[2].start_ticks, 1075);
        assert_eq!(rows[2].command, "worker ) #9");
        assert_eq!(
            rows.iter()
                .map(|r| (r.pid.get(), r.cpu, r.line))
                .collect::<Vec<_>>(),
            [(42, 150.0, 3), (3, 50.0, 4), (9, 50.0, 2)]
        );
    }

    #[test]
    fn accepts_idle_pairs_and_computes_small_deltas_above_float_precision() {
        assert!(parse(HEADER).unwrap().processes.is_empty());
        let sample = concat!(
            "proc-cpu-v1\t1000\t9.99\t10.49\t1\n",
            "1\t9999\t9007199254740992\t0\t9007199254740993\t0\tinit\n"
        );
        let interval = parse(sample).unwrap();
        assert_eq!(interval.elapsed_seconds, 0.5);
        assert_eq!(interval.processes[0].cpu, 0.2);
        assert!(parse(&sample.replace("9999", "10000")).is_none());
    }

    #[test]
    fn rejects_invalid_or_unbounded_headers() {
        for bad in [
            HEADER.replace("v1", "v2"),
            HEADER.replace("100", "0"),
            HEADER.replace("100", "1000001"),
            HEADER.replace("10.75", "10.7"),
            HEADER.replace("10.75", "10.750"),
            HEADER.replace("10.75", "-1.00"),
            HEADER.replace("10.75", "18446744073709551615.00"),
            HEADER.replace("12.75", "10.75"),
            HEADER.replace("12.75", "09.00"),
            HEADER.replace("12.75", "60.76"),
            HEADER.replace("12.75", "NaN"),
            HEADER.replace("\t4\n", "\t0\n"),
            HEADER.replace("\t4\n", "\t4097\n"),
            HEADER.replace('\n', "\textra\n"),
            HEADER.replace('\n', "\r\n"),
            HEADER.trim_end().to_owned(),
            format!("{HEADER}\n"),
        ] {
            assert!(parse(&bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn rejects_partial_ambiguous_or_invalid_rows_without_returning_a_partial_ranking() {
        let valid = format!("{HEADER}{ROW}");
        for extra in [
            ROW.to_owned(),
            ROW.replace("1075", "1000"),
            "0\t0\t0\t0\t1\t0\tx\n".into(),
            "4194305\t0\t0\t0\t1\t0\tx\n".into(),
            "1\t1076\t0\t0\t1\t0\tx\n".into(),
            "1\t0\t0\t0\t0\t0\tx\n".into(),
            "1\t0\t2\t0\t1\t3\tx\n".into(),
            "1\t0\t0\t2\t3\t1\tx\n".into(),
            "1\t0\t-1\t0\t1\t0\tx\n".into(),
            "1\t0\t0\t0\t+1\t0\tx\n".into(),
            "1\t0\t0\t0\t18446744073709551616\t0\tx\n".into(),
            "1\t0\t0\t0\t18446744073709551615\t1\tx\n".into(),
            "1\t0\t0\t0\t18446744073709551615\t0\tx\n".into(),
            "1\t0\t0\t0\t1\t0\tx".into(),
            "1\t0\t0\t0\t1\t0\t\n".into(),
            "1\t0\t0\t0\t1\t0\tx\ty\n".into(),
            "1\t0\t0\t0\t1\t0\tx\r\n".into(),
            "1\t0\t0\t0\t1\t0\tx\x1b\n".into(),
            format!("1\t0\t0\t0\t1\t0\t{}\n", "x".repeat(65)),
        ] {
            assert!(parse(&format!("{valid}{extra}")).is_none(), "{extra:?}");
        }
        let one = HEADER.replace("\t4\n", "\t1\n");
        assert!(parse(&format!("{one}{ROW}1\t0\t0\t0\t1\t0\tx\n")).is_none());
    }
}
