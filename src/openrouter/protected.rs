//! Bounded local lists. Never expose stored text through a JSON decoder error.
use anyhow::{Context, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{io::Write, path::Path};
use zeroize::Zeroizing;

pub(super) struct Store<T> {
    pub label: &'static str,
    pub magic: &'static [u8],
    pub max_bytes: usize,
    pub validate: fn(&[T]) -> Result<()>,
}

impl<T: DeserializeOwned + Serialize> Store<T> {
    pub fn load(&self, path: &Path) -> Result<Vec<T>> {
        let Some(encrypted) = super::read_small(path, (self.max_bytes + 64 * 1024) as u64)
            .with_context(|| format!("Could not read the {} file", self.label))?
        else {
            return Ok(vec![]);
        };
        let payload = encrypted
            .strip_prefix(self.magic)
            .with_context(|| format!("Unrecognized {} file", self.label))?;
        let plain = crate::keys::crypt(payload, false)
            .with_context(|| format!("Windows could not unlock {} for this user", self.label))?;
        ensure!(
            plain.len() <= self.max_bytes,
            "Storage limit exceeded for {}",
            self.label
        );
        let items: Vec<T> = serde_json::from_slice(&plain)
            .map_err(|_| anyhow::anyhow!("Could not read {}", self.label))?;
        (self.validate)(&items)?;
        Ok(items)
    }

    pub fn update(
        &self,
        path: &Path,
        edit: impl FnOnce(&mut Vec<T>) -> Result<()>,
    ) -> Result<Vec<T>> {
        crate::stored_json::locked(path, self.label, |directory| {
            // The review may have happened in a different window. Always
            // reload under the lock before checking a revision and writing.
            let mut items = self.load(path)?;
            edit(&mut items)?;
            (self.validate)(&items)?;
            let plain = Zeroizing::new(serde_json::to_vec(&items)?);
            ensure!(
                plain.len() <= self.max_bytes,
                "The {} file would exceed {} MiB. Remove an older item to make space.",
                self.label,
                self.max_bytes / (1024 * 1024)
            );
            let encrypted = crate::keys::crypt(&plain, true)?;
            let mut file = crate::control::security::private_tempfile(directory)?;
            file.write_all(self.magic)?;
            file.write_all(&encrypted)?;
            file.as_file().sync_all()?;
            crate::stored_json::persist_with_retry(
                file,
                path,
                self.label,
                || Ok(()),
                std::thread::sleep,
            )?;
            Ok(items)
        })
    }
}
