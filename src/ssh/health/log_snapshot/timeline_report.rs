use super::file::open_read_only;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::BufReader,
    num::NonZeroUsize,
    path::{Path, PathBuf},
};

pub const FORMAT: &str = "w11term-ssh-log-timeline-v1";
pub const MAX_SOURCES: usize = 32;
pub const MAX_HITS: usize = 200;
pub const MAX_CONTEXT_LINES: usize = 20;
// A full page can include 64 KiB log lines expanded by display and JSON escapes.
const MAX_REPORT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Report {
    pub(super) format: String,
    pub query: String,
    pub files: Vec<Source>,
    pub match_count: u64,
    pub failed_files: usize,
    pub timeline: Vec<Hit>,
    pub next_after_entry: Option<String>,
}

#[derive(Deserialize)]
pub struct Source {
    pub path: PathBuf,
    pub endpoint: Option<String>,
    pub source: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub context: Vec<ContextBlock>,
}

#[derive(Deserialize, Serialize)]
pub struct Hit {
    pub timestamp: String,
    pub(super) path: PathBuf,
    pub file_index: usize,
    pub line: NonZeroUsize,
    pub text: String,
}

#[derive(Deserialize, Serialize)]
pub struct ContextBlock {
    pub first_line: usize,
    pub last_line: usize,
    pub lines: Vec<ContextLine>,
}

#[derive(Deserialize, Serialize)]
pub struct ContextLine {
    pub line: usize,
    pub text: String,
    pub matched: bool,
    pub shortened: bool,
}

impl Report {
    pub fn open(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Envelope {
            result: Report,
        }

        let file = open_read_only(path).context("Opening the SSH log timeline report")?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_REPORT_BYTES,
            "Choose a regular SSH log timeline report up to 256 MiB"
        );
        let Envelope { result } = serde_json::from_reader(BufReader::new(file))
            .context("Reading the SSH log timeline report")?;
        result.validate()?;
        Ok(result)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT,
            "Unsupported SSH log timeline report format"
        );
        ensure!(
            !self.files.is_empty() && self.files.len() <= MAX_SOURCES,
            "Invalid timeline source count"
        );
        ensure!(
            self.timeline.len() <= MAX_HITS && self.timeline.len() as u64 <= self.match_count,
            "Invalid timeline match count"
        );
        ensure!(
            self.files.iter().all(|file| file.path.is_absolute()),
            "Timeline source paths must be absolute"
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
        let mut context_lines = 0;
        for block in self.files.iter().flat_map(|file| &file.context) {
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
        for hit in &self.timeline {
            let file = self
                .files
                .get(hit.file_index)
                .context("Invalid timeline source index")?;
            ensure!(
                hit.path == file.path
                    && file.error.is_none()
                    && file.endpoint.is_some()
                    && file.source.is_some(),
                "The timeline entry does not identify a searched source"
            );
        }
        Ok(())
    }
}
