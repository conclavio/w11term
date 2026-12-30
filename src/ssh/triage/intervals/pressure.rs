//! Exact pressure checks from reviewed SSH commands. Unlike the tagged
//! Health probe, raw cat output identifies resources only by their order.
use super::counter;
use std::fmt::Write;

mod check;
pub use check::{PressureChecks, summarize_pressure_interval};

pub struct PressureSnapshot {
    pub resources: String,
    pub summary: String,
}

pub(super) fn summarize(command: &str, stdout: &str) -> Option<PressureSnapshot> {
    if !command.starts_with("cat /proc/pressure/") {
        return None;
    }
    let mut resources = Vec::new();
    let mut rows = stdout
        .strip_suffix('\n')?
        .split('\n')
        .enumerate()
        .peekable();
    let mut summary = String::from("Pressure stalls (10 s, 1 min, 5 min)");
    for line in command.split_terminator('\n') {
        let resource = match line {
            "cat /proc/pressure/cpu" => "CPU",
            "cat /proc/pressure/memory" => "Memory",
            "cat /proc/pressure/io" => "I/O",
            _ => return None,
        };
        if resources.contains(&resource) {
            return None;
        }
        resources.push(resource);
        for scope in ["some", "full"] {
            // Some kernels omit the system CPU full placeholder. Validate
            // it when present but never present it as a measured stall.
            let placeholder = resource == "CPU" && scope == "full";
            if placeholder && rows.peek().is_none_or(|(_, row)| !row.starts_with("full ")) {
                continue;
            }
            let (index, row) = rows.next()?;
            let ([short, medium, long], _) = reading(row, scope)?;
            if !placeholder {
                write!(
                    summary,
                    "\n{resource} {scope} (stdout line {}) · {short:.2}% / {medium:.2}% / {long:.2}%",
                    index + 1
                ).ok()?;
            }
        }
    }
    if resources.is_empty() || rows.next().is_some() {
        return None;
    }
    Some(PressureSnapshot {
        resources: resources.join(", "),
        summary,
    })
}

fn reading(row: &str, scope: &str) -> Option<([f64; 3], u64)> {
    if row.contains('\r') {
        return None;
    }
    let mut fields = row.split_ascii_whitespace();
    if fields.next()? != scope {
        return None;
    }
    let mut averages = [None; 3];
    let mut total = None;
    for field in fields {
        let (name, value) = field.split_once('=')?;
        let slot = match name {
            "avg10" => 0,
            "avg60" => 1,
            "avg300" => 2,
            "total" if total.is_none() => {
                total = Some(counter(value)?);
                continue;
            }
            _ => return None,
        };
        let (whole, fraction) = value.split_once('.')?;
        if whole.len() > 3 || fraction.len() != 2 {
            return None;
        }
        let percent = counter(whole)? as f64 + counter(fraction)? as f64 / 100.0;
        if percent > 100.0 || averages[slot].replace(percent).is_some() {
            return None;
        }
    }
    let [short, medium, long] = averages;
    Some(([short?, medium?, long?], total?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPU: &str = "cat /proc/pressure/cpu";
    const MEMORY: &str = "cat /proc/pressure/memory";
    const IO: &str = "cat /proc/pressure/io";
    const SOME: &str = "some avg10=1.25 avg60=0.75 avg300=0.50 total=810151\n";
    const FULL: &str = "full avg60=0.03 avg10=0.04 avg300=0.00 total=230412\n";

    #[test]
    fn single_and_grouped_checks_follow_command_order_and_cite_original_rows() {
        let cpu = summarize(CPU, SOME).unwrap();
        assert_eq!(cpu.resources, "CPU");
        assert!(
            cpu.summary
                .contains("CPU some (stdout line 1) · 1.25% / 0.75% / 0.50%")
        );
        assert_eq!(
            cpu.summary,
            summarize(CPU, &format!("{SOME}{FULL}")).unwrap().summary
        );
        let block = format!("{IO}\n{CPU}\n{MEMORY}\n");
        for placeholder in ["", FULL] {
            let result = summarize(
                &block,
                &format!("{SOME}{FULL}{SOME}{placeholder}{SOME}{FULL}"),
            )
            .unwrap();
            assert_eq!(result.resources, "I/O, CPU, Memory");
            assert!(
                result
                    .summary
                    .contains("I/O full (stdout line 2) · 0.04% / 0.03% / 0.00%")
            );
            assert!(result.summary.contains("CPU some (stdout line 3)"));
            let last = if placeholder.is_empty() { 5 } else { 6 };
            assert!(
                result
                    .summary
                    .contains(&format!("Memory full (stdout line {last})"))
            );
            for hidden in ["CPU full", "total=", "810151", "230412", "/proc", "avg10"] {
                assert!(!result.summary.contains(hidden));
            }
        }
    }

    #[test]
    fn reject_ambiguous_groups_and_non_kernel_values() {
        let pair = format!("{SOME}{FULL}");
        for command in [
            "",
            "cat /proc/pressure/irq",
            &format!("{CPU} | head"),
            &format!("{CPU}\ntrue"),
            &format!("{IO}\n{IO}"),
        ] {
            assert!(summarize(command, &pair).is_none());
        }
        assert!(summarize(&format!("{IO}\n{IO}"), &pair.repeat(2)).is_none());
        assert!(summarize(&format!("{CPU}\n{MEMORY}"), &pair).is_none());
        for bad in [
            SOME.into(),
            pair.trim_end().into(),
            format!("{FULL}{SOME}"),
            format!("{pair}{FULL}"),
            pair.replace("1.25", "100.01"),
            pair.replace("0.50", "NaN"),
            pair.replace("0.75", "-1.00"),
            pair.replace("0.75", "1e2"),
            pair.replace("avg10", "avg60"),
            pair.replace("total=", "secret="),
            pair.replace("total=810151", ""),
            pair.replace("230412", "0 total=1"),
            pair.replace("810151", "18446744073709551616"),
            format!("{pair}extra\n"),
        ] {
            assert!(summarize(MEMORY, &bad).is_none(), "{bad}");
        }
    }
}
