use super::{Comparison, Filter, SIDES, Scope, TriageReport};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    sync::Arc,
};

const KIND: &str = "w11term-linux-triage-comparison-bundle";
const VERSION: u8 = 1;
// Reserve space for two complete reports plus escaped filter text and labels.
const MAX_BYTES: u64 = 2 * crate::ssh::triage::REPORT_BYTES + 1024 * 1024;
const TOO_LARGE: &str = "The Linux triage comparison exceeds the file size limit";
const MAX_QUERY_BYTES: usize = 64 * 1024;

#[derive(Deserialize, Serialize)]
struct Bundle<R> {
    kind: String,
    version: u8,
    scope: Scope,
    filter: Filter,
    sources: [Source<R>; 2],
}

#[derive(Deserialize, Serialize)]
struct Source<R> {
    file_name: Option<String>,
    report: R,
}

impl Comparison {
    pub fn write_bundle(&self, filter: &Filter, output: impl Write) -> io::Result<()> {
        if filter.query.len() > MAX_QUERY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Triage filter exceeds 64 KiB",
            ));
        }
        for report in &self.reports {
            report.validate_storage().map_err(io::Error::other)?;
        }
        let bundle = Bundle {
            kind: KIND.into(),
            version: VERSION,
            scope: self.scope(),
            filter: filter.clone(),
            sources: [0, 1].map(|side| Source {
                file_name: self.file_name(side).map(|name| name.into_owned()),
                report: self.reports[side].as_ref(),
            }),
        };
        let mut output = crate::transcript::BoundedWriter::new(output, MAX_BYTES, TOO_LARGE);
        serde_json::to_writer(&mut output, &bundle).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }

    pub fn load_bundle(path: &Path) -> Result<(Self, Filter)> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file(),
            "Choose a regular triage comparison file"
        );
        ensure!(metadata.len() <= MAX_BYTES, TOO_LARGE);
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, TOO_LARGE);
        let bundle: Bundle<TriageReport> =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .context("Reading the Linux triage comparison bundle")?;
        ensure!(
            bundle.kind == KIND && bundle.version == VERSION,
            "Unsupported Linux triage comparison bundle"
        );
        ensure!(
            bundle.filter.query.len() <= MAX_QUERY_BYTES,
            "Triage filter exceeds 64 KiB"
        );
        let [before, after] = bundle.sources;
        let load = |source: Source<TriageReport>, side: usize| {
            let report = source
                .report
                .validate_loaded()
                .with_context(|| format!("Validating the {} triage report", SIDES[side]))?;
            // Names are display labels only. Reject paths before they can enter exports.
            let name = source.file_name.filter(|name| {
                name.len() <= 1024
                    && !name.is_empty()
                    && !name.contains(['/', '\\', ':'])
                    && !name.chars().any(char::is_control)
            });
            Ok::<_, anyhow::Error>((Arc::new(report), name))
        };
        let (before, before_name) = load(before, 0)?;
        let (after, after_name) = load(after, 1)?;
        let mut comparison = Self::build([before, after], [None, None], bundle.scope);
        comparison.archive_names = [before_name, after_name];
        Ok((comparison, bundle.filter))
    }
}
