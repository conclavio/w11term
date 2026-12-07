use super::{MAX_RECORDING_BYTES, Recording, RecordingComparisonOptions, Sort, read_bounded};
use crate::ssh::health::saved::docker_usage::archive::{Snapshot, source_name, valid_source};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(in crate::ssh::health::saved) const ARCHIVE_KIND: &str =
    "w11term-docker-usage-recording-comparison-archive";
pub(in crate::ssh::health::saved) const MAX_ARCHIVE_BYTES: u64 =
    2 * MAX_RECORDING_BYTES + 64 * 1024;
const TOO_LARGE: &str = "Docker recording comparison archive exceeds its maximum size";
const VERSION: u8 = 1;

#[derive(Deserialize, Serialize)]
pub struct Archive<R = Recording> {
    kind: String,
    schema_version: u8,
    view: View,
    before: Snapshot<R>,
    after: Snapshot<R>,
}

#[derive(Default, Deserialize, Serialize)]
pub struct View {
    pub query: String,
    pub sort: Sort,
    pub match_replacements_by_name: bool,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, MAX_ARCHIVE_BYTES, TOO_LARGE)?;
        let archive: Self = serde_json::from_slice(&bytes)
            .context("Invalid Docker recording comparison archive")?;
        ensure!(
            archive.kind == ARCHIVE_KIND,
            "Choose a Docker recording comparison archive"
        );
        ensure!(
            archive.schema_version == VERSION,
            "Unsupported Docker recording comparison archive version {}",
            archive.schema_version
        );
        for side in [&archive.before, &archive.after] {
            ensure!(
                valid_source(&side.name),
                "Invalid source name in Docker recording comparison archive"
            );
            side.report.validate()?;
        }
        archive
            .before
            .report
            .ensure_same_endpoint(&archive.after.report)?;
        Ok(archive)
    }

    pub fn into_parts(self) -> ([PathBuf; 2], [Recording; 2], View) {
        let Self {
            before,
            after,
            view,
            ..
        } = self;
        (
            [before.name.into(), after.name.into()],
            [before.report, after.report],
            view,
        )
    }
}

impl Recording {
    pub fn write_comparison_archive(
        &self,
        after: &Self,
        [before_path, after_path]: [&Path; 2],
        options: RecordingComparisonOptions<'_>,
        mut out: impl Write,
    ) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        after.validate().map_err(io::Error::other)?;
        self.ensure_same_endpoint(after).map_err(io::Error::other)?;
        let archive = Archive {
            kind: ARCHIVE_KIND.into(),
            schema_version: VERSION,
            view: View {
                query: options.filter.into(),
                sort: options.sort,
                match_replacements_by_name: options.match_replacements_by_name,
            },
            before: Snapshot {
                name: source_name(before_path)?,
                report: self,
            },
            after: Snapshot {
                name: source_name(after_path)?,
                report: after,
            },
        };
        let bytes = serde_json::to_vec(&archive).map_err(io::Error::other)?;
        if bytes.len() as u64 >= MAX_ARCHIVE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, TOO_LARGE));
        }
        out.write_all(&bytes)?;
        writeln!(out)
    }
}
