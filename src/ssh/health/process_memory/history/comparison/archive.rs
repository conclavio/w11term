use super::super::{self as history, FileHistory, History};
use crate::ssh::health::saved::read_bounded;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    io::{self, Write},
    path::Path,
};

pub(crate) const KIND: &str = "w11term-ssh-process-memory-history-comparison-archive";
pub(crate) const MAX_BYTES: u64 = history::MAX_BYTES * 2 + 64 * 1024;
const TOO_LARGE: &str = "SSH process memory history comparison archive exceeds its file size limit";
const MAX_NAME_BYTES: usize = 4096;
const VERSION: u32 = 1;

#[derive(Clone)]
pub struct Archive {
    pub(super) names: [String; 2],
    pub(super) histories: [History; 2],
}

#[derive(Deserialize, Serialize)]
struct FileArchive<Text> {
    kind: Text,
    schema_version: u32,
    before: Entry<Text>,
    after: Entry<Text>,
}

#[derive(Deserialize, Serialize)]
struct Entry<Text> {
    name: Text,
    history: FileHistory<Text>,
}

impl Archive {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, MAX_BYTES, TOO_LARGE)?;
        let file: FileArchive<String> = serde_json::from_slice(&bytes)
            .context("Reading the SSH process memory history comparison archive")?;
        ensure!(
            file.kind == KIND && file.schema_version == VERSION,
            "Unsupported SSH process memory history comparison archive format"
        );
        let (before_name, before) = file
            .before
            .open()
            .context("Opening the embedded Before memory history")?;
        let (after_name, after) = file
            .after
            .open()
            .context("Opening the embedded After memory history")?;
        Ok(Self {
            names: [before_name, after_name],
            histories: [before, after],
        })
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        let entry = |index: usize| -> Result<Entry<Cow<'_, str>>> {
            let name = &self.names[index];
            validate_name(name)?;
            Ok(Entry {
                name: Cow::Borrowed(name),
                history: self.histories[index].file_history()?,
            })
        };
        let file = FileArchive {
            kind: Cow::Borrowed(KIND),
            schema_version: VERSION,
            before: entry(0).map_err(io::Error::other)?,
            after: entry(1).map_err(io::Error::other)?,
        };
        let bytes = serde_json::to_vec_pretty(&file)?;
        if bytes.len() as u64 >= MAX_BYTES {
            return Err(io::Error::other(TOO_LARGE));
        }
        output.write_all(&bytes)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Entry<String> {
    fn open(self) -> Result<(String, History)> {
        validate_name(&self.name)?;
        Ok((
            filename(&self.name).to_owned(),
            History::from_file_history(self.history)?,
        ))
    }
}

pub(super) fn source_name(path: &Path) -> String {
    let label = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    filename(&label).to_owned()
}

fn filename(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("Unnamed memory history")
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= MAX_NAME_BYTES,
        "Invalid memory history name in the comparison archive"
    );
    Ok(())
}
