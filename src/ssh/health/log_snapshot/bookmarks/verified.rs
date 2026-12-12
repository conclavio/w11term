use super::super::{
    archive::{self, Member, Side},
    file::{open_snapshot_file, scan_region},
};
use super::{Digest, Entries, Source, Store};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    ops::RangeInclusive,
    path::{self, Path},
};

/// Identity and retained lines from a single complete snapshot or one bounded archive member.
pub struct VerifiedSnapshot {
    pub source: Source,
    pub member: Option<Member>,
    pub digest: Digest,
    pub retained: RangeInclusive<usize>,
    // Keep the snapshot protected against writes while using its identity.
    _file: File,
}

impl VerifiedSnapshot {
    pub fn open(path: &Path, side: Option<Side>) -> Result<Self> {
        let path = path::absolute(path)?;
        let (file, header, bounds, member) = match side {
            Some(side) => {
                let input = archive::open_member(&path, side)?;
                (
                    input.file,
                    input.header,
                    input.start..input.body.end,
                    Some(input.member),
                )
            }
            None => {
                let (file, header) = open_snapshot_file(&path)?;
                let end = file.metadata()?.len();
                (file, header, 0..end, None)
            }
        };
        let mut newlines = 0;
        let mut unterminated = false;
        let digest = scan_region(
            &file,
            bounds,
            header.body_offset,
            || Ok(()),
            |bytes| {
                newlines += bytes.iter().filter(|&&byte| byte == b'\n').count();
                unterminated = bytes.last() != Some(&b'\n');
                Ok(())
            },
        )?;
        let lines = newlines + usize::from(unterminated);
        let last = if lines == 0 {
            0
        } else {
            header
                .dropped
                .checked_add(lines)
                .context("The SSH log snapshot line count is out of range")?
        };
        Ok(Self {
            source: Source {
                side,
                ..Source::snapshot(path, &header)
            },
            member,
            digest,
            retained: header.dropped.saturating_add(1)..=last,
            _file: file,
        })
    }

    pub fn local_entries(&self, store: &Store) -> Result<Entries> {
        let entries = store.open(&self.digest, None)?;
        ensure!(
            entries.keys().all(|line| self.retained.contains(line)),
            "A local bookmark refers to an unavailable line"
        );
        Ok(entries)
    }
}
