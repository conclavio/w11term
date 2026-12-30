use std::time::Duration;
use w11term::{diagnostic_text::bytes, ssh::health::ServiceDetails};

// An effective value can include a parent slice shared with other services.
// A ratio to that ceiling does not tell us how much the unit can still allocate.
fn usage(
    rows: &mut Vec<String>,
    label: &str,
    current: Option<u64>,
    effective: Option<u64>,
    unit: Option<u64>,
    format: fn(u64) -> String,
) {
    let Some(limit) = effective.or(unit) else {
        if let Some(value) = current {
            rows.push(format!("{label} · {}", format(value)));
        }
        return;
    };
    let scope = if effective.is_some() {
        "effective"
    } else {
        "unit"
    };
    let ceiling = format!("{} {scope} max", format(limit));
    if let Some(value) = current {
        let mut row = format!("{label} · {} / {ceiling}", format(value));
        if value > limit {
            row.push_str(" · over max");
        } else if limit > 0 {
            let percent = u128::from(value) * 100 / u128::from(limit);
            if value != 0 && percent == 0 {
                row.push_str(" · <1%");
            } else {
                row.push_str(&format!(" · {percent}%"));
            }
        }
        rows.push(row);
    } else {
        rows.push(format!("{label} · {ceiling}"));
    }
    if let Some(configured) = unit.filter(|&v| v != limit) {
        rows.push(format!("{label} unit max · {}", format(configured)));
    }
}

pub(super) fn lines(d: &ServiceDetails) -> Vec<String> {
    let mut rows = Vec::new();
    usage(
        &mut rows,
        "Memory",
        d.memory,
        d.effective_memory_max,
        d.memory_max,
        bytes,
    );
    if let Some(peak) = d.memory_peak {
        rows.push(format!("Peak memory · {}", bytes(peak)));
    }
    // On an uncapped host the manager can report physical RAM as both
    // effective thresholds. Suppress the redundant high watermark.
    if let Some(high) = d.effective_memory_high
        && (d.memory_high.is_some() || Some(high) != d.effective_memory_max)
    {
        rows.push(format!("Memory high · {} effective", bytes(high)));
    }
    if let Some(high) = d.memory_high
        && Some(high) != d.effective_memory_high
    {
        rows.push(format!("Memory high · {} unit setting", bytes(high)));
    }
    if d.swap_max.is_some() || d.swap.unwrap_or_default() > 0 || d.swap_peak.unwrap_or_default() > 0
    {
        usage(&mut rows, "Swap", d.swap, None, d.swap_max, bytes);
        if let Some(peak) = d.swap_peak.filter(|&peak| peak > 0) {
            rows.push(format!("Peak swap · {}", bytes(peak)));
        }
    }
    if let Some(nanos) = d.cpu_nanos {
        rows.push(format!(
            "CPU time · {:.3} s",
            Duration::from_nanos(nanos).as_secs_f64()
        ));
    }
    usage(
        &mut rows,
        "Tasks",
        d.tasks,
        d.effective_tasks_max,
        d.tasks_max,
        |n| n.to_string(),
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_do_not_invent_a_measurement_or_round_up_to_full() {
        let show = |value, effective, configured| {
            let mut rows = Vec::new();
            usage(&mut rows, "Tasks", value, effective, configured, |n| {
                n.to_string()
            });
            rows.join("\n")
        };
        assert_eq!(show(None, None, None), "");
        assert_eq!(show(Some(4), None, None), "Tasks · 4");
        assert_eq!(show(None, None, Some(20)), "Tasks · 20 unit max");
        assert_eq!(show(Some(0), None, Some(0)), "Tasks · 0 / 0 unit max");
        assert_eq!(
            show(Some(7), Some(6), None),
            "Tasks · 7 / 6 effective max · over max"
        );
        assert_eq!(
            show(Some(1), None, Some(200)),
            "Tasks · 1 / 200 unit max · <1%"
        );
        assert!(show(Some(u64::MAX - 2), Some(u64::MAX - 1), None).ends_with("99%"));
        assert_eq!(
            show(Some(6), Some(6), Some(6)),
            "Tasks · 6 / 6 effective max · 100%"
        );
        assert_eq!(
            show(Some(3), Some(6), Some(10)),
            "Tasks · 3 / 6 effective max · 50%\nTasks unit max · 10"
        );
    }
}
