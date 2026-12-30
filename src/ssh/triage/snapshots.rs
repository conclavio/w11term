//! Single procfs readings are evidence for a missing utility. They are
//! never interchangeable with that utility's measurements in a budget.

pub(super) fn observation(source: &str, text: &str) -> Option<(usize, String)> {
    let body = text.strip_suffix('\n')?;
    match source {
        "/proc/loadavg" => load(body).map(|summary| (1, summary)),
        "/proc/meminfo" => memory(body),
        _ => None,
    }
}

fn count(value: &str) -> Option<u64> {
    value
        .bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| value.parse().ok())?
}

pub(super) fn load_average(value: &str) -> Option<f64> {
    let (whole, fraction) = value.split_once('.')?;
    if whole.len() > 10 || fraction.len() != 2 {
        return None;
    }
    Some(count(whole)? as f64 + count(fraction)? as f64 / 100.0)
}

fn load(body: &str) -> Option<String> {
    if body.contains(['\n', '\r']) {
        return None;
    }
    let mut fields = body.split_ascii_whitespace();
    let averages = [fields.next()?, fields.next()?, fields.next()?];
    for value in averages {
        load_average(value)?;
    }
    let (running, total) = fields.next()?.split_once('/')?;
    if count(running)? > count(total)? || count(total)? == 0 {
        return None;
    }
    count(fields.next()?)?;
    fields.next().is_none().then(|| {
        format!(
            "Load averages (1, 5, 15 min) · {} · Uptime and user count unavailable",
            averages.join(", ")
        )
    })
}

fn memory(body: &str) -> Option<(usize, String)> {
    let (mut total, mut available, mut swap, mut free) = (None, None, None, None);
    for (index, row) in body.split('\n').enumerate() {
        let (key, value) = row.split_once(':')?;
        let field = match key {
            "MemTotal" => &mut total,
            "MemAvailable" => &mut available,
            "SwapTotal" => &mut swap,
            "SwapFree" => &mut free,
            _ => continue,
        };
        let mut fields = value.split_ascii_whitespace();
        let kib = count(fields.next()?)?;
        if fields.next()? != "kB"
            || fields.next().is_some()
            || field.replace((index + 1, kib)).is_some()
        {
            return None;
        }
    }
    let (total_line, total) = total?;
    let (line, available) = available?;
    if total == 0 || available > total {
        return None;
    }
    let mib = |n: u64| n as f64 / 1024.0;
    let swap = match (swap, free) {
        (Some((_, 0)), Some((_, 0))) => "No swap configured".to_owned(),
        (Some((t, size)), Some((f, remaining))) => format!(
            "Swap {:.1} of {:.1} MiB used (lines {t}, {f})",
            mib(size.checked_sub(remaining)?),
            mib(size)
        ),
        (None, None) => "Swap unavailable".to_owned(),
        _ => return None,
    };
    Some((
        line,
        format!(
            "{:.1} MiB available of {:.1} MiB (total on line {total_line}) · {swap}",
            mib(available),
            mib(total)
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_is_one_complete_kernel_row_and_does_not_claim_uptime() {
        let valid = "1.25 0.75 0.50 2/120 188\n";
        let (line, value) = observation("/proc/loadavg", valid).unwrap();
        assert_eq!(line, 1);
        assert!(value.contains("1.25, 0.75, 0.50"));
        assert!(value.contains("Uptime and user count unavailable"));
        for bad in [
            valid.trim_end().to_owned(),
            valid.repeat(2),
            valid.replace("1.25", "NaN"),
            valid.replace("0.50", "-1.00"),
            valid.replace("0.50", "1e99"),
            valid.replace("2/120", "121/120"),
            valid.replace("188", "188 extra"),
        ] {
            assert!(observation("/proc/loadavg", &bad).is_none());
        }
    }

    #[test]
    fn memory_uses_memavailable_and_preserves_original_line_numbers() {
        let text = "MemFree: 512 kB\nMemTotal:  65536 kB\nMemAvailable: 49152 kB\nSwapTotal: 8192 kB\nSwapFree: 6144 kB\n";
        let (line, summary) = observation("/proc/meminfo", text).unwrap();
        assert_eq!(line, 3);
        assert_eq!(
            summary,
            "48.0 MiB available of 64.0 MiB (total on line 2) · Swap 2.0 of 8.0 MiB used (lines 4, 5)"
        );
        assert!(
            memory("MemTotal: 4096 kB\nMemAvailable: 0 kB")
                .unwrap()
                .1
                .contains("Swap unavailable")
        );
        assert!(
            memory("MemTotal: 4096 kB\nMemAvailable: 0 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB")
                .unwrap()
                .1
                .contains("No swap configured")
        );
        for bad in [
            text.trim_end().to_owned(),
            text.repeat(2),
            text.replace("MemAvailable", "MemCached"),
            text.replace("65536", "1"),
            text.replace("49152 kB", "49152 MB"),
            text.replace("6144", "8193"),
            text.replace("6144", "18446744073709551616"),
        ] {
            assert!(observation("/proc/meminfo", &bad).is_none());
        }
    }
}
