use super::{
    Header, bookmarks,
    context::EXCERPT_TEXT_LIMIT,
    file::{open_linked_file, open_linked_snapshot_file, open_read_only, open_snapshot_file},
    search::{
        TimeCoverage, TimeWindow,
        timeline::{Key, Request, VerifiedSource, search_linked, verify_source},
    },
    text::{QUERY_LIMIT, Query, TimestampFormat},
};
use crate::{control::VERSION, sftp::TransferCancel};
use anyhow::{Context, Result, ensure};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

pub mod bundle;
mod correlation;
mod filter;
mod markdown;
pub use correlation::{Correlation, Outcome as CorrelationOutcome};

pub const FORMAT: &str = "w11term-ssh-log-timeline-v1";
pub(super) const BOOKMARK_FORMAT: &str = "w11term-ssh-log-bookmark-timeline-v1";
pub const MAX_SOURCES: usize = 32;
pub const MAX_HITS: usize = 200;
pub const MAX_CONTEXT_LINES: usize = 20;
// A full page can include 64 KiB log lines expanded by display and JSON escapes.
const MAX_REPORT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub struct Report {
    pub(super) format: String,
    pub query: String,
    pub files: Vec<Source>,
    pub match_count: u64,
    pub failed_files: usize,
    pub timeline: Vec<Hit>,
    pub next_after_entry: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub entry_offset: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) search: Option<SavedSearch>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Clone, Deserialize, Serialize)]
pub struct SavedSearch {
    pub regex: bool,
    pub match_case: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_word: bool,
    pub timestamps: TimestampFormat,
    pub from: Option<String>,
    pub before: Option<String>,
    pub context_lines: Option<usize>,
}

impl SavedSearch {
    pub fn query(&self, text: &str) -> Query {
        Query {
            text: text.to_owned(),
            regex: self.regex,
            match_case: self.match_case,
            whole_word: self.whole_word,
        }
    }

    pub fn request(&self, limit: usize, cursor: Key) -> Result<Request> {
        let time = |value: Option<&str>| {
            value
                .map(|value| DateTime::parse_from_rfc3339(value).map(|stamp| stamp.to_utc()))
                .transpose()
        };
        Ok(Request {
            timestamps: self.timestamps,
            window: TimeWindow {
                from: time(self.from.as_deref()).context("Invalid saved From time")?,
                before: time(self.before.as_deref()).context("Invalid saved Before time")?,
            },
            limit,
            context_lines: self.context_lines,
            after_entry: Some(cursor),
            verify_after_entry: true,
        })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Source {
    pub path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) snapshot_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) match_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) dropped_lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) shortened: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) retained_lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) oversized_lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) time_window: Option<TimeCoverage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) context: Option<Vec<ContextBlock>>,
}

impl Source {
    pub fn context(&self) -> &[ContextBlock] {
        self.context.as_deref().unwrap_or_default()
    }

    pub fn snapshot_digest(&self) -> Option<bookmarks::Digest> {
        self.snapshot_sha256
            .as_deref()
            .and_then(bookmarks::parse_digest)
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Hit {
    pub timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) path: Option<PathBuf>,
    pub file_index: usize,
    pub line: NonZeroUsize,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmark_label: Option<String>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct ContextBlock {
    pub first_line: usize,
    pub last_line: usize,
    pub lines: Vec<ContextLine>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct ContextLine {
    pub line: usize,
    pub text: String,
    pub matched: bool,
    pub shortened: bool,
}

impl Report {
    pub fn is_bookmark_timeline(&self) -> bool {
        self.format == BOOKMARK_FORMAT
    }

    pub fn can_relink(&self, index: usize) -> bool {
        self.files.get(index).is_some_and(|file| {
            file.error.is_none()
                && file.endpoint.is_some()
                && file.source.is_some()
                && (file.retained_lines.is_some()
                    || self.timeline.iter().any(|hit| hit.file_index == index))
        })
    }

    pub fn relinked(&self, index: usize, path: PathBuf, cancel: &TransferCancel) -> Result<Self> {
        self.relinked_sources(&[(index, path)], cancel)
    }

    pub fn source_bookmark_path(&self, index: usize) -> Option<PathBuf> {
        let source = &self.files.get(index)?.path;
        if !self.can_relink(index)
            || !source.is_absolute()
            || source
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("w11bookmarks"))
        {
            return None;
        }
        Some(source.with_extension("w11bookmarks"))
    }

    /// Check for adjacent bookmarks without following a path outside a local volume.
    pub fn has_local_source_bookmarks(&self, index: usize) -> bool {
        self.source_bookmark_path(index)
            .is_some_and(|path| open_linked_file(&path).is_ok())
    }

    pub fn import_source_bookmarks(
        &self,
        index: usize,
        store: &bookmarks::Store,
        cancel: &TransferCancel,
    ) -> Result<bookmarks::portable::Imported> {
        let bookmark_path = self
            .source_bookmark_path(index)
            .context("This timeline source cannot import an adjacent bookmark file")?;
        let verified = self
            .verified_linked_source(index, cancel)
            .context("Verifying the bookmarked timeline snapshot")?;
        let input =
            open_linked_file(&bookmark_path).context("Opening the timeline bookmark file")?;
        let digest = verified.digest(cancel)?;
        store.import_checked(
            input,
            &digest,
            verified.retained,
            Some(&verified.source),
            || {
                ensure!(
                    !cancel.is_cancelled(),
                    "Importing the timeline bookmarks was canceled"
                );
                Ok(())
            },
        )
    }

    pub fn relinked_sources(
        &self,
        replacements: &[(usize, PathBuf)],
        cancel: &TransferCancel,
    ) -> Result<Self> {
        ensure!(
            !replacements.is_empty(),
            "Choose at least one timeline source to relink"
        );
        let mut seen = HashSet::new();
        for (index, path) in replacements {
            ensure!(
                *index < self.files.len(),
                "Timeline source index {index} is out of range"
            );
            ensure!(
                seen.insert(*index),
                "Specify timeline source index {index} only once"
            );
            ensure!(
                path.is_absolute(),
                "Choose a saved snapshot by its local filesystem path"
            );
            ensure!(
                self.can_relink(*index),
                "Timeline source index {index} has no captured snapshot identity"
            );
        }
        for (index, path) in replacements {
            self.verified_replacement(*index, path, cancel)
                .with_context(|| {
                    format!("Verifying replacement for timeline source index {index}")
                })?;
        }
        let mut report = self.clone();
        for (index, path) in replacements {
            report.set_source_path(*index, path.clone());
        }
        Ok(report)
    }

    /// Open a source from this report after checking its recorded identity and coverage.
    pub fn open_verified_source(
        &self,
        index: usize,
        cancel: &TransferCancel,
    ) -> Result<(File, Header)> {
        ensure!(
            self.can_relink(index),
            "This timeline source has no captured identity"
        );
        let mut file = self
            .verified_linked_source(index, cancel)
            .with_context(|| format!("Verifying timeline source {}", index + 1))?
            .file;
        file.rewind()?;
        let header = Header::read(&mut BufReader::new(&file))?;
        Ok((file, header))
    }

    fn set_source_path(&mut self, index: usize, path: PathBuf) {
        for hit in self
            .timeline
            .iter_mut()
            .filter(|hit| hit.file_index == index)
        {
            if let Some(hit_path) = &mut hit.path {
                hit_path.clone_from(&path);
            }
        }
        self.files[index].path = path;
    }

    fn verified_linked_source(
        &self,
        index: usize,
        cancel: &TransferCancel,
    ) -> Result<VerifiedSource> {
        self.verify_snapshot_from(
            index,
            &self.files[index].path,
            open_linked_snapshot_file,
            cancel,
        )
    }

    fn verified_replacement(
        &self,
        index: usize,
        path: &Path,
        cancel: &TransferCancel,
    ) -> Result<VerifiedSource> {
        self.verify_snapshot_from(index, path, open_snapshot_file, cancel)
    }

    fn verify_snapshot_from(
        &self,
        index: usize,
        path: &Path,
        open: fn(&Path) -> Result<(File, Header)>,
        cancel: &TransferCancel,
    ) -> Result<VerifiedSource> {
        ensure!(
            !cancel.is_cancelled(),
            "Verifying the SSH log snapshot was canceled"
        );
        verify_source(
            path,
            open(path)?,
            &self.files[index],
            self.timeline.iter().filter(|hit| hit.file_index == index),
            cancel,
        )
    }

    /// A complete report can still seed a new search, even without a next page.
    pub fn search_settings(&self) -> Option<&SavedSearch> {
        let search = self.search.as_ref()?;
        if !(1..=QUERY_LIMIT).contains(&self.query.len())
            || [&search.from, &search.before]
                .into_iter()
                .flatten()
                .any(|bound| bound.len() > 128)
            || search
                .context_lines
                .is_some_and(|radius| !(1..=MAX_CONTEXT_LINES).contains(&radius))
        {
            return None;
        }
        Some(search)
    }

    pub fn continuation(&self) -> Option<(&SavedSearch, Key)> {
        let search = self.search_settings()?;
        let token = self
            .next_after_entry
            .as_deref()
            .filter(|t| t.len() <= 128)?;
        let cursor = Key::parse(token).ok()?;
        let last = self.timeline.last()?;
        (self.match_count > self.timeline.len() as u64 && cursor.identifies(last))
            .then_some((search, cursor))
    }

    pub fn continue_page(&self, limit: usize, cancel: &TransferCancel) -> Result<Self> {
        ensure!(
            self.next_after_entry.is_some(),
            "The saved SSH log timeline has no more hits"
        );
        let (settings, cursor) = self
            .continuation()
            .context("The saved SSH log timeline has no usable search settings or cursor")?;
        let query = settings.query(&self.query);
        let pattern = query.compile().context("Invalid saved log search")?;
        let request = settings.request(limit, cursor)?;
        let offset = self
            .entry_offset
            .checked_add(self.timeline.len())
            .context("The saved timeline entry offset is out of range")?;
        Ok(search_linked(self, &request, &pattern, cancel)?.into_report(&query, &request, offset))
    }

    pub fn write(&self, output: impl Write) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        self.write_json(output)
    }

    fn write_json(&self, mut output: impl Write) -> io::Result<()> {
        #[derive(Serialize)]
        struct Envelope<'a> {
            version: u32,
            result: &'a Report,
            ok: bool,
            #[serde(skip_serializing_if = "Option::is_none")]
            error: Option<&'static str>,
        }

        let ok = self.failed_files == 0;
        serde_json::to_writer(
            &mut output,
            &Envelope {
                version: VERSION,
                result: self,
                ok,
                error: (!ok).then_some("One or more SSH log snapshots could not be searched"),
            },
        )?;
        writeln!(output)?;
        output.flush()
    }

    pub fn open(path: &Path) -> Result<Self> {
        let file = open_read_only(path).context("Opening the SSH log timeline report")?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_REPORT_BYTES,
            "Choose a regular SSH log timeline report up to 256 MiB"
        );
        let result = Self::read_json(BufReader::new(file))?;
        result.validate()?;
        Ok(result)
    }

    fn read_json(input: impl Read) -> Result<Self> {
        #[derive(Deserialize)]
        struct Envelope {
            result: Report,
        }
        let Envelope { result } =
            serde_json::from_reader(input).context("Reading the SSH log timeline report")?;
        Ok(result)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.files.iter().all(|file| file.path.is_absolute()),
            "Timeline source paths must be absolute"
        );
        self.validate_content()
    }

    fn validate_content(&self) -> Result<()> {
        let bookmark_timeline = self.is_bookmark_timeline();
        ensure!(
            self.format == FORMAT || bookmark_timeline,
            "Unsupported SSH log timeline report format"
        );
        ensure!(
            !self.files.is_empty() && self.files.len() <= MAX_SOURCES,
            "Invalid timeline source count"
        );
        let max_hits = if bookmark_timeline {
            MAX_SOURCES * bookmarks::MAX_BOOKMARKS
        } else {
            MAX_HITS
        };
        ensure!(
            self.timeline.len() <= max_hits
                && self.timeline.len() as u64 <= self.match_count
                && self.entry_offset.checked_add(self.timeline.len()).is_some(),
            "Invalid timeline match count"
        );
        ensure!(
            self.failed_files
                == self
                    .files
                    .iter()
                    .filter(|file| file.error.is_some())
                    .count(),
            "Invalid timeline failure count"
        );
        if bookmark_timeline {
            ensure!(
                !self.timeline.is_empty()
                    && self.timeline.len() as u64 == self.match_count
                    && self.failed_files == 0
                    && self.search.is_none()
                    && self.entry_offset == 0
                    && self.next_after_entry.is_none()
                    && self
                        .files
                        .iter()
                        .all(|file| file.snapshot_digest().is_some()),
                "Invalid bookmark timeline metadata"
            );
        }
        let mut context_lines = 0;
        for block in self.files.iter().flat_map(Source::context) {
            let length = block.lines.len();
            context_lines += length;
            ensure!(
                context_lines <= MAX_HITS * (2 * MAX_CONTEXT_LINES + 1)
                    && block.first_line > 0
                    && length > 0
                    && block.first_line.checked_add(length - 1) == Some(block.last_line)
                    && block
                        .lines
                        .iter()
                        .enumerate()
                        .all(|(index, line)| line.line == block.first_line + index),
                "Invalid timeline context line range"
            );
        }
        let mut previous_bookmark = None;
        let mut bookmarked_lines = HashSet::new();
        for hit in &self.timeline {
            let file = self
                .files
                .get(hit.file_index)
                .context("Invalid timeline source index")?;
            ensure!(
                file.error.is_none() && file.endpoint.is_some() && file.source.is_some(),
                "The timeline entry does not identify a searched source"
            );
            if bookmark_timeline {
                let instant = hit
                    .timestamp
                    .as_deref()
                    .map(DateTime::parse_from_rfc3339)
                    .transpose()
                    .context("Invalid bookmark timeline timestamp")?;
                let key = (instant.is_none(), instant, hit.file_index, hit.line);
                let retained =
                    file.dropped_lines
                        .zip(file.retained_lines)
                        .and_then(|(dropped, retained)| {
                            dropped.checked_add(retained).map(|last| (dropped, last))
                        });
                ensure!(
                    hit.path.is_none()
                        && hit
                            .bookmark_label
                            .as_deref()
                            .is_some_and(bookmarks::valid_label)
                        && hit.text.len() <= EXCERPT_TEXT_LIMIT
                        && previous_bookmark.is_none_or(|previous| previous <= key)
                        && retained.is_some_and(|(dropped, last)| {
                            hit.line.get() > dropped && hit.line.get() <= last
                        })
                        && bookmarked_lines.insert((hit.file_index, hit.line)),
                    "Invalid bookmark timeline entry"
                );
                previous_bookmark = Some(key);
            } else {
                ensure!(
                    hit.path.as_ref() == Some(&file.path)
                        && hit.timestamp.is_some()
                        && hit.bookmark_label.is_none(),
                    "Invalid search timeline entry"
                );
            }
        }
        Ok(())
    }
}
