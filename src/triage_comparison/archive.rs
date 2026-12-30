use super::{Budget, Change, Comparison, Filter, Kind, SIDES, Scope, TriageReport};
use crate::ssh::TriageMetric;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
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
// Every word is checked against every row, on the UI thread after an edit.
const MAX_QUERY_BYTES: usize = crate::search::MAX_QUERY_BYTES;

// Recognize a newer file before reading fields this build may not know.
#[derive(Deserialize)]
struct Header {
    kind: String,
    version: u64,
}

#[derive(Deserialize, Serialize)]
struct Bundle<'a, R> {
    kind: String,
    version: u8,
    scope: Scope,
    filter: Filter,
    #[serde(
        default,
        deserialize_with = "saved_selection",
        skip_serializing_if = "Option::is_none"
    )]
    selection: Option<SavedSelection>,
    #[serde(
        default,
        borrow,
        deserialize_with = "present_settings",
        skip_serializing_if = "Option::is_none"
    )]
    budget_settings: Option<&'a RawValue>,
    sources: [Source<R>; 2],
}

// Only a missing field means no budgets. Keep the original bytes so the settings
// parser can reject explicit null, duplicate keys and oversized policies.
fn present_settings<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(input).map(Some)
}

#[derive(Deserialize, Serialize)]
struct Source<R> {
    file_name: Option<String>,
    report: R,
}

/// Local indices only make sense in the comparison that generated them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundlePosition {
    pub index: usize,
    pub expanded: bool,
    pub interval: Option<usize>,
}

#[derive(Deserialize, Serialize)]
struct SavedSelection {
    probe: String,
    row: Row,
    expanded: bool,
    interval: Option<usize>,
}

/// The position is only a convenience. Drop one that cannot be read instead
/// of refusing two valid reports.
fn saved_selection<'de, D: Deserializer<'de>>(
    input: D,
) -> Result<Option<SavedSelection>, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    Ok(serde_json::from_value(value).ok())
}

// Neither sort order nor the size of a Windows list page is part of the file format.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Row {
    Check,
    Finding { label: String },
    Named { name: String, metric: TriageMetric },
    Process { command: String, uid: u32 },
}

impl Row {
    fn for_change(model: &Comparison, change: &Change) -> Self {
        match &change.kind {
            Kind::Check => Self::Check,
            Kind::Finding(_) => Self::Finding {
                label: model.title(change),
            },
            Kind::Named(item) => Self::Named {
                name: item.name.clone(),
                metric: item.metric,
            },
            Kind::Process(item) => Self::Process {
                command: item.command.clone(),
                uid: item.uid,
            },
        }
    }
}

impl SavedSelection {
    fn capture(model: &Comparison, filter: &Filter, position: BundlePosition) -> Option<Self> {
        let change = model.changes().get(position.index)?;
        if filter.is_active() && !model.matching_rows(filter).contains(&position.index) {
            return None;
        }
        Some(Self {
            probe: model.reports[0].target.probes[change.probe].id.clone(),
            row: Row::for_change(model, change),
            expanded: position.expanded,
            interval: position.interval,
        })
    }

    fn resolve(self, model: &Comparison, filter: &Filter) -> Option<BundlePosition> {
        let probe = model.reports[0]
            .target
            .probes
            .iter()
            .position(|p| p.id == self.probe)?;
        let mut matches = model.changes().iter().enumerate().filter(|(_, change)| {
            change.probe == probe && Row::for_change(model, change) == self.row
        });
        let (index, change) = matches.next()?;
        if matches.next().is_some()
            || (filter.is_active() && !model.matching_rows(filter).contains(&index))
        {
            return None;
        }
        // Accept a missing reading on either side, but never let an untrusted
        // ordinal drive the size of a chart or a lookup outside both reports.
        let pair = (self.expanded || self.interval.is_some())
            .then(|| model.interval_pair(change))
            .flatten();
        let interval = self.interval.filter(|&n| {
            n > 0
                && pair
                    .as_ref()
                    .is_some_and(|p| p.sides.iter().any(|s| n <= s.reported()))
        });
        Some(BundlePosition {
            index,
            expanded: self.expanded && pair.is_some(),
            interval,
        })
    }
}

impl Comparison {
    /// Find the same row again after the list of changes was rebuilt.
    pub(super) fn position_in(&self, model: &Comparison) -> Option<BundlePosition> {
        let filter = Filter::default();
        SavedSelection::capture(self, &filter, self.bundle_position?)?.resolve(model, &filter)
    }

    pub fn write_bundle(&self, filter: &Filter, output: impl Write) -> io::Result<()> {
        self.write_bundle_at(filter, self.bundle_position, output)
    }

    pub fn bundle_position(&self) -> Option<BundlePosition> {
        self.bundle_position
    }

    pub fn write_bundle_at(
        &self,
        filter: &Filter,
        position: Option<BundlePosition>,
        output: impl Write,
    ) -> io::Result<()> {
        self.write_bundle_with_budgets(filter, position, None, output)
    }

    /// Include only explicitly supplied limits, independent of the displayed filter.
    pub fn write_bundle_with_budgets(
        &self,
        filter: &Filter,
        position: Option<BundlePosition>,
        budgets: Option<&[Budget]>,
        output: impl Write,
    ) -> io::Result<()> {
        if filter.query.len() > MAX_QUERY_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Triage filter exceeds {MAX_QUERY_BYTES} UTF-8 bytes"),
            ));
        }
        for report in &self.reports {
            report.validate_storage().map_err(io::Error::other)?;
        }
        let settings = budgets
            .map(Budget::settings_json)
            .transpose()
            .map_err(io::Error::other)?;
        let bundle = Bundle {
            kind: KIND.into(),
            version: VERSION,
            scope: self.scope(),
            filter: filter.clone(),
            selection: position.and_then(|p| SavedSelection::capture(self, filter, p)),
            budget_settings: settings
                .as_deref()
                .map(serde_json::from_str)
                .transpose()
                .map_err(io::Error::other)?,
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
        let (model, filter, _) = Self::load_bundle_with_budgets(path)?;
        Ok((model, filter))
    }

    /// Keep validated limits separate so a plain re-export never includes them.
    pub fn load_bundle_with_budgets(path: &Path) -> Result<(Self, Filter, Option<Vec<Budget>>)> {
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
        let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        let reading = "Reading the Linux triage comparison bundle";
        let header: Header = serde_json::from_slice(json).context(reading)?;
        ensure!(
            header.kind == KIND && header.version == u64::from(VERSION),
            "Unsupported Linux triage comparison bundle"
        );
        let mut bundle: Bundle<'_, TriageReport> = serde_json::from_slice(json).context(reading)?;
        let budgets = bundle
            .budget_settings
            .map(|raw| Budget::parse_settings(raw.get().as_bytes()))
            .transpose()
            .context("Invalid embedded Linux triage budget settings")?;
        // Earlier builds saved longer filters. Show every row rather than
        // refusing two valid reports or matching a filter cut inside a word.
        if bundle.filter.query.len() > MAX_QUERY_BYTES {
            bundle.filter.query.clear();
        }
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
        comparison.bundle_position = bundle
            .selection
            .and_then(|s| s.resolve(&comparison, &bundle.filter));
        Ok((comparison, bundle.filter, budgets))
    }
}
