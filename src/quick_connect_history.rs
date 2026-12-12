use crate::options::SshOptions;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    net::Ipv6Addr,
    path::PathBuf,
};

const LIMIT: usize = 12;
const MAX_ADDRESS_BYTES: usize = 2048;
const MAX_FILE_BYTES: u64 = 64 * 1024;
const LABEL: &str = "recent SSH addresses";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u8,
    addresses: Vec<String>,
}

impl Default for Document {
    fn default() -> Self {
        Self {
            version: 1,
            addresses: Vec::new(),
        }
    }
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn user() -> Result<Self> {
        Ok(Self {
            path: crate::keys::data_dir()?.join("recent-ssh-addresses.json"),
        })
    }

    fn load(&self) -> Result<Document> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Document::default()),
            Err(error) => return Err(error).context("Opening recent SSH addresses"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_FILE_BYTES,
            "Recent SSH addresses file is too large"
        );
        let document: Document =
            serde_json::from_slice(&bytes).context("Reading recent SSH addresses")?;
        ensure!(
            document.version == 1 && document.addresses.len() <= LIMIT,
            "Unsupported recent SSH addresses file"
        );
        let mut seen = HashSet::new();
        for address in &document.addresses {
            ensure!(
                seen.insert(address_key(address)?),
                "Duplicate recent SSH address"
            );
        }
        Ok(document)
    }

    pub fn list(&self) -> Result<Vec<String>> {
        Ok(self.load()?.addresses)
    }

    pub fn remember(&self, address: &str) -> Result<()> {
        let address = address.trim();
        let key = address_key(address)?;
        crate::stored_json::update(&self.path, LABEL, || {
            let mut document = self.load()?;
            document
                .addresses
                .retain(|item| address_key(item).is_ok_and(|existing| existing != key));
            document.addresses.insert(0, address.to_owned());
            document.addresses.truncate(LIMIT);
            Ok(document)
        })?;
        Ok(())
    }

    pub fn forget(&self, address: &str) -> Result<Vec<String>> {
        let updated = crate::stored_json::update(&self.path, LABEL, || {
            let mut document = self.load()?;
            // A stale flyout must not remove a different entry at the same
            // position, or a replacement with a newly edited spelling.
            document.addresses.retain(|item| item != address);
            Ok(document)
        })?;
        Ok(updated.addresses)
    }

    pub fn clear(&self) -> Result<()> {
        crate::stored_json::update(&self.path, LABEL, || Ok(Document::default()))?;
        Ok(())
    }
}

fn address_key(address: &str) -> Result<(String, String, u16)> {
    ensure!(
        address.len() <= MAX_ADDRESS_BYTES,
        "SSH address is too long to remember"
    );
    let ssh = SshOptions::from_destination(address)?;
    let (host, scope) = ssh
        .host
        .split_once('%')
        .map_or((ssh.host.as_str(), None), |(host, scope)| {
            (host, Some(scope))
        });
    let canonical = if let Ok(ip) = host.parse::<Ipv6Addr>() {
        scope.map_or_else(|| ip.to_string(), |scope| format!("{ip}%{scope}"))
    } else {
        ssh.host.to_ascii_lowercase()
    };
    Ok((ssh.user, canonical, ssh.port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_addresses_merge_refresh_and_clear_across_store_handles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addresses.json");
        let first = Store { path: path.clone() };
        let second = Store { path };
        first.remember("acct@Host.Example").unwrap();
        second.remember("other@[2001:0db8::0001]:2222").unwrap();
        first.remember("ssh://acct@host.example:22/").unwrap();
        assert_eq!(
            second.list().unwrap(),
            [
                "ssh://acct@host.example:22/",
                "other@[2001:0db8::0001]:2222"
            ]
        );
        second.remember("other@[2001:db8::1]:2222").unwrap();
        assert_eq!(
            first.list().unwrap(),
            ["other@[2001:db8::1]:2222", "ssh://acct@host.example:22/"]
        );
        first.clear().unwrap();
        assert!(second.list().unwrap().is_empty());
    }

    #[test]
    fn forgetting_a_recent_address_preserves_other_windows_changes_and_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("addresses.json");
        let first = Store { path: path.clone() };
        let second = Store { path };
        first.remember("ops@conclav.dev:22").unwrap();
        first.remember("ops@conclav.dev:2222").unwrap();
        second.remember("ops@conclav.io:22").unwrap();
        let remaining = first.forget("ops@conclav.dev:2222").unwrap();
        assert_eq!(remaining, ["ops@conclav.io:22", "ops@conclav.dev:22"]);
        assert_eq!(second.list().unwrap(), remaining);
        second.remember("ssh://ops@conclav.dev").unwrap();
        let current = first.forget("ops@conclav.dev:22").unwrap();
        assert_eq!(current, ["ssh://ops@conclav.dev", "ops@conclav.io:22"]);
        second.forget("ssh://ops@conclav.dev").unwrap();
        assert!(first.forget("ops@conclav.io:22").unwrap().is_empty());
        assert!(second.list().unwrap().is_empty());
    }

    #[test]
    fn stores_only_valid_destinations_and_evicts_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            path: dir.path().join("addresses.json"),
        };
        assert!(store.remember("ssh://ops:password@localhost").is_err());
        assert!(store.remember("ops@localhost/command").is_err());
        assert!(!store.path.exists());
        for i in 1..=13 {
            store.remember(&format!("ops@host{i}:2222")).unwrap();
        }
        let expected: Vec<_> = (2..=13)
            .rev()
            .map(|i| format!("ops@host{i}:2222"))
            .collect();
        assert_eq!(store.list().unwrap(), expected);
    }
}
