//! Linux /proc/stat, in USER_HZ ticks. Guest time is already accounted
//! in user and nice. The aggregate is measured separately from each CPU.

struct Reading {
    busy: f64,
    wait: f64,
    steal: f64,
}

fn counts(line: &str) -> Option<(&str, [u64; 10])> {
    let mut fields = line.split_ascii_whitespace();
    let name = fields.next()?;
    let mut values = [0; 10];
    for value in &mut values {
        *value = super::counter(fields.next()?)?;
    }
    fields.next().is_none().then_some((name, values))
}

fn interval(first: [u64; 10], last: [u64; 10]) -> Option<Reading> {
    let mut delta = [0_u128; 10];
    for (i, value) in delta.iter_mut().enumerate() {
        *value = u128::from(last[i].checked_sub(first[i])?);
    }
    let total: u128 = delta[..8].iter().sum();
    if total == 0 {
        return None;
    }
    let percentage = |ticks: u128| ticks as f64 * 100.0 / total as f64;
    let busy = total - delta[3] - delta[4] - delta[7];
    Some(Reading {
        busy: percentage(busy),
        wait: percentage(delta[4]),
        steal: percentage(delta[7]),
    })
}

pub(super) fn summarize(text: &str) -> Option<super::Observation> {
    // Require two complete, equally sized tables in kernel order. Do not
    // silently compare unlike CPU sets after a hotplug or counter reset.
    let lines = text.lines().count();
    if lines < 4 || !lines.is_multiple_of(2) {
        return None;
    }
    let rows = lines / 2;
    let mut first = text.lines().take(rows);
    let mut last = text.lines().skip(rows);
    let ("cpu", start) = counts(first.next()?)? else {
        return None;
    };
    let ("cpu", end) = counts(last.next()?)? else {
        return None;
    };
    let overall = interval(start, end)?;
    let mut previous = None;
    let mut busiest = None;
    for (i, (a, b)) in first.zip(last).enumerate() {
        let (name, start) = counts(a)?;
        let (other, end) = counts(b)?;
        let suffix = name.strip_prefix("cpu")?;
        let id = suffix.parse::<u32>().ok()?;
        if name != other
            || !suffix.bytes().all(|c| c.is_ascii_digit())
            || previous.is_some_and(|n| n >= id)
        {
            return None;
        }
        previous = Some(id);
        let reading = interval(start, end)?;
        if busiest.is_none_or(|(_, peak, _)| reading.busy > peak) {
            busiest = Some((id, reading.busy, i + 2));
        }
    }
    let (id, peak, line) = busiest?;
    let busy = format!("CPU busy {:.1}%", overall.busy);
    let wait = format!(
        "Overall I/O wait {:.1}% · Steal {:.1}%",
        overall.wait, overall.steal
    );
    Some(super::Observation::named(
        None,
        format!(
            "{busy} · Busiest CPU {id} at {peak:.1}% (stdout lines {line} and {}) · {wait} (stdout lines 1 and {})",
            line + rows,
            rows + 1
        ),
        format!("{busy} · Busiest CPU at {peak:.1}% · {wait}"),
    ).paired([[1, rows + 1], [line, line + rows]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_tick_once_and_reports_the_actual_cpu_and_lines() {
        let text = concat!(
            "cpu  100 10 2 1 2 3 4 5 0 0\n",
            "cpu0 100 10 2 1 2 3 4 5 0 0\n",
            "cpu7 0 0 0 0 0 0 0 0 0 0\n",
            "cpu  130 20 5 26 12 5 9 20 25 5\n",
            "cpu0 100 10 2 26 12 3 4 20 0 0\n",
            "cpu7 30 10 3 0 0 2 5 0 25 5\n",
        );
        let observation = summarize(text).unwrap();
        assert_eq!(observation.pairs, [[1, 4], [3, 6]]);
        assert_eq!(
            observation.value,
            "CPU busy 50.0% · Busiest CPU 7 at 100.0% (stdout lines 3 and 6) · Overall I/O wait 10.0% · Steal 15.0% (stdout lines 1 and 4)"
        );
        for invalid in [
            text.replacen("cpu7", "cpu8", 1),
            text.replace("cpu7", "cpu0"),
            text.replace("cpu7", "cpu+7"),
            text.replace("cpu  130", "cpu  90"),
            text.replace("cpu  130", "cpu  18446744073709551616"),
            text.replace("0 25 5", "0 25"),
            text.replacen("cpu ", "cpu1 ", 1),
            format!("{text}{text}"),
        ] {
            assert!(summarize(&invalid).is_none(), "{invalid}");
        }
        assert!(interval([0; 10], [0; 10]).is_none());
        assert_eq!(interval([0; 10], [u64::MAX; 10]).unwrap().busy, 62.5);
    }
}
