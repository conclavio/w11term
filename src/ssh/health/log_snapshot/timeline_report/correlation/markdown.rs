use super::{Correlation, Outcome};
use crate::ssh::health::log_snapshot::timeline_report::markdown::literal;
use std::io::{self, Write};

impl Correlation {
    /// Write the comparison already computed from the saved source snapshots.
    pub fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        let anchor = &self.anchor;
        writeln!(output, "# SSH log source comparison\n")?;
        writeln!(
            output,
            "Timestamps use the comparing machine's Windows time zone. Each match is the earliest captured entry at or after the selected time.\n"
        )?;
        write!(
            output,
            "**Timeline entry {}** · Source {} · Line {} · {}",
            anchor.entry,
            anchor.file_index + 1,
            anchor.line,
            literal(&anchor.timestamp)
        )?;
        if let Some(label) = &anchor.bookmark_label {
            write!(output, " · {}", literal(label))?;
        }
        writeln!(output, "\n\n{}", literal(&anchor.text))?;
        writeln!(output, "\n## Sources")?;
        for source in &self.sources {
            let name = source
                .path
                .file_name()
                .map_or_else(|| "Unnamed snapshot".into(), |name| name.to_string_lossy());
            writeln!(
                output,
                "\n### Source {} · {}\n",
                source.file_index + 1,
                literal(&name)
            )?;
            if let Some(endpoint) = &source.endpoint {
                writeln!(output, "- SSH {}", literal(endpoint))?;
            }
            if let Some(kind) = &source.source {
                writeln!(output, "- {}", literal(kind))?;
            }
            match &source.outcome {
                Outcome::Matched {
                    line,
                    timestamp,
                    delta_ms,
                    text,
                    shortened,
                    ..
                } => {
                    writeln!(
                        output,
                        "- Line {line} · {} · +{delta_ms} ms",
                        literal(timestamp)
                    )?;
                    let note = if *shortened {
                        " *(shortened excerpt)*"
                    } else {
                        ""
                    };
                    writeln!(output, "\n{}{note}", literal(text))?;
                }
                Outcome::NoEntry {
                    latest_timestamp: Some(latest),
                } => {
                    writeln!(
                        output,
                        "- No entry at or after the selected time · Latest captured time {}",
                        literal(latest)
                    )?;
                }
                Outcome::NoEntry {
                    latest_timestamp: None,
                } => {
                    writeln!(output, "- No timestamped entries")?;
                }
                Outcome::Unavailable { error } => {
                    let path = source.path.to_string_lossy();
                    let reason = error.replace(path.as_ref(), &name);
                    writeln!(output, "- Source unavailable · {}", literal(&reason))?;
                }
            }
        }
        output.flush()
    }
}
