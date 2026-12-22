use super::{
    Comparison, Filter, SIDES, Scope, check_status, coverage_summary, display_output, local_window,
    time::local_observation_time,
};
use std::io::{self, BufWriter, Write};

impl Comparison {
    pub fn write_report(&self, output: impl Write) -> io::Result<()> {
        self.write_filtered_report(&Filter::default(), output)
    }

    pub fn write_filtered_report(&self, filter: &Filter, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        writeln!(output, "Linux performance triage comparison")?;
        for (side, label) in SIDES.into_iter().enumerate() {
            let report = &self.reports[side];
            writeln!(
                output,
                "{label} · {} · {}",
                field(&self.source_name(side)),
                coverage_summary(report),
            )?;
            let collection = &report.collection;
            if let Some(time) = local_window(
                Some(collection.started_unix_ms),
                Some(collection.finished_unix_ms),
            ) {
                writeln!(output, "{label} · {time}")?;
            }
        }
        let endpoint = if self.same_endpoint() {
            "Same recorded SSH endpoint"
        } else {
            "Different recorded SSH endpoints"
        };
        writeln!(output, "{endpoint}")?;
        if !filter.query.trim().is_empty() {
            writeln!(output, "Filter · {}", field(filter.query.trim()))?;
        }
        if filter.changes_only {
            writeln!(output, "Changes only")?;
        }
        let scope = self.scope();
        let visible = self.matching_rows(filter);
        if visible.is_empty() {
            writeln!(output, "\n{}", self.empty_result_message())?;
            return output.flush();
        }

        let rows = if scope == Scope::Summary {
            "Changes"
        } else {
            scope.list_label()
        };
        writeln!(output, "\n{rows} · {}", visible.len())?;
        for &index in &visible {
            let change = &self.changes[index];
            let id = &self.reports[0].target.probes[change.probe].id;
            writeln!(output, "\n{id} · {}", field(&self.title(change)))?;
            for (side, label) in SIDES.into_iter().enumerate() {
                write!(output, "{label} · {}", field(&self.value(change, side)))?;
                let pairs = self.observation_pairs(change, side);
                if !pairs.is_empty() {
                    for pair in pairs {
                        write!(
                            output,
                            " · {id} stdout lines {} and {}",
                            pair.first.stdout_line, pair.second.stdout_line
                        )?;
                    }
                } else if let Some((line, row)) = self.observation_line(change, side) {
                    write!(output, " · {id} stdout line {line}")?;
                    let sample = &self.reports[side].collection.samples[change.probe];
                    if let Some(time) = local_observation_time(sample, row) {
                        write!(output, " · {time}")?;
                    }
                }
                writeln!(output)?;
            }
            if let Some(delta) = &change.delta {
                writeln!(output, "Delta · {delta}")?;
            }
            for (side, label) in SIDES.into_iter().enumerate() {
                if let Some(intervals) = self.process_intervals(change, side) {
                    writeln!(output, "{}", intervals.coverage_label(label))?;
                    for observation in intervals.observations {
                        writeln!(output, "  {}", observation.label(true))?;
                    }
                }
            }
        }

        let source = match scope {
            Scope::Summary => "Source output for changed checks",
            Scope::Overview => "Source output for checks and findings",
            Scope::Disks => "Source output for disk measurements",
            Scope::Interfaces => "Source output for interface measurements",
            Scope::Cpus => "Source output for logical CPU measurements",
            Scope::Processes => "Source output for process CPU measurements",
        };
        writeln!(output, "\n{source}")?;
        for probe in 0..self.reports[0].target.probes.len() {
            if !visible
                .iter()
                .any(|&index| self.changes[index].probe == probe)
            {
                continue;
            }
            for (report, label) in self.reports.iter().zip(SIDES) {
                let recipe = &report.target.probes[probe];
                let sample = &report.collection.samples[probe];
                writeln!(
                    output,
                    "\n{label} · {} · {}",
                    recipe.id,
                    check_status(report, probe)
                )?;
                writeln!(output, "Command · {}", field(&recipe.command))?;
                writeln!(output, "Sampling · {}", field(&recipe.sampling))?;
                stream(&mut output, "stdout", &sample.stdout.text)?;
                stream(&mut output, "stderr", &sample.stderr.text)?;
            }
        }
        output.flush()
    }
}

fn stream(output: &mut impl Write, label: &str, text: &str) -> io::Result<()> {
    if text.is_empty() {
        return writeln!(output, "{label} · No output captured");
    }
    writeln!(output, "{label}")?;
    for (line, text) in text.lines().enumerate() {
        writeln!(output, "{} | {}", line + 1, field(text))?;
    }
    Ok(())
}

fn field(text: &str) -> String {
    display_output(text)
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}
