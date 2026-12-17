use super::*;
use crate::diagnostic_text::{markdown_literal, signed_delta};
use std::io;

impl Comparison {
    pub fn write_markdown(
        &self,
        output: impl Write,
        swapped: bool,
        changes_only: bool,
    ) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        let order = if swapped { [1, 0] } else { [0, 1] };
        let sides = ["Before", "After"];
        writeln!(output, "# SSH Health history comparison\n")?;
        writeln!(
            output,
            "Each peak is the highest recorded value. Change is After minus Before. Timestamps use the viewing machine's Windows time zone.\n"
        )?;
        let scope = if changes_only {
            "Changes only"
        } else {
            "All measured peaks"
        };
        writeln!(output, "- Scope · {scope}")?;
        let histories = [&self.before, &self.after];
        let names = self.archive.names();
        for (side, index) in sides.into_iter().zip(order) {
            let history = histories[index];
            let stamp = if history.stale {
                "Stale · Last sampled"
            } else {
                "Last sampled"
            };
            writeln!(
                output,
                "- {side} · {} · {}",
                markdown_literal(names[index]),
                markdown_literal(&history.endpoint_label())
            )?;
            writeln!(
                output,
                "  - First sampled {} · {stamp} {}",
                format_sample_time(history.measured[0].sampled_at),
                format_sample_time(history.sampled_at),
            )?;
            writeln!(
                output,
                "  - Measured intervals {} · Gaps {}",
                history.measured.len(),
                history.missing_intervals(),
            )?;
            if let Some(boot_id) = history.boot_id.as_deref() {
                writeln!(output, "  - Linux boot {}", markdown_literal(boot_id))?;
            }
            let oom = &self.oom[index];
            writeln!(output, "  - {}", oom.count_label())?;
            if let Some(increase) = oom.last_increase {
                writeln!(
                    output,
                    "  - Last recorded OOM increase {} · From {} · Observed {}",
                    increase.kills,
                    format_sample_time(increase.from),
                    format_sample_time(increase.observed_at),
                )?;
            }
        }
        if let Some(notice) = self.resource_scope_notice() {
            writeln!(output, "- {notice}")?;
        }

        let mut group = None;
        let mut explained_packets = false;
        for row in self
            .measurements()
            .into_iter()
            .filter(|row| !changes_only || row.changed())
        {
            let (index, _) = row.metric.group_and_label();
            if group != Some(index) {
                writeln!(output, "\n## {}\n", RESOURCE_GROUPS[index])?;
                group = Some(index);
            }
            let unit = row.metric.unit();
            if matches!(unit, Unit::Count) && !explained_packets {
                writeln!(
                    output,
                    "\nEach error and drop peak is the largest increase between consecutive samples for that counter.\n"
                )?;
                explained_packets = true;
            }
            let [before, after] = order.map(|index| row.peaks[index].as_ref());
            let delta = before.zip(after).map_or_else(
                || "Unavailable".into(),
                |(before, after)| {
                    signed_delta(before.value, after.value, |diff| {
                        unit.format_value(diff, true)
                    })
                },
            );
            writeln!(output, "- {}", markdown_literal(&row.name(swapped)))?;
            for (side, peak) in sides.into_iter().zip([before, after]) {
                if let Some(peak) = peak {
                    let intervals = peak.measured_intervals;
                    let noun = if intervals == 1 {
                        "interval"
                    } else {
                        "intervals"
                    };
                    writeln!(
                        output,
                        "  - {side} {} · {intervals} {noun} measured · {}",
                        unit.format_value(peak.value, false),
                        format_sample_time(peak.sampled_at)
                    )?;
                } else {
                    writeln!(output, "  - {side} unavailable")?;
                }
            }
            writeln!(output, "  - Change {delta}")?;
        }
        if group.is_none() {
            writeln!(output, "\nNo matching measurements.")?;
        }
        output.flush()
    }
}
