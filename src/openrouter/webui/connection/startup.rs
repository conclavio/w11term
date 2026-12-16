//! An explicit choice for new analysis tabs. Only the provider and the
//! credential's opaque revision may leave the protected connection store.
use super::{OPENAI, Profile, Server, WEBUI};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::Path,
    time::SystemTime,
};

const FILE: &str = "analysis-provider.json";
const LABEL: &str = "default analysis provider";
const LIMIT: u64 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup(Choice);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase", deny_unknown_fields)]
enum Choice {
    OpenRouter {},
    OpenAI {
        revision: u64,
    },
    OpenWebUI {
        revision: u64,
    },
    // Keep a comparison token for explicit repair, never the invalid bytes.
    #[serde(skip)]
    Invalid {
        digest: [u8; 32],
        size: u64,
        modified: Option<SystemTime>,
    },
}

impl Default for Startup {
    fn default() -> Self {
        Self(Choice::OpenRouter {})
    }
}

impl Choice {
    fn for_server(server: Option<&Server>) -> Self {
        match server {
            None => Self::OpenRouter {},
            Some(s) if s.is_openai() => Self::OpenAI {
                revision: s.revision,
            },
            Some(s) => Self::OpenWebUI {
                revision: s.revision,
            },
        }
    }
}

impl Startup {
    /// Only a missing preference implies the original OpenRouter default.
    /// A malformed one remains available for an explicit, checked reset.
    pub fn load() -> Result<Self> {
        Self::load_at(&crate::keys::data_dir()?).context("Reading the default analysis provider")
    }

    pub fn resolve(&self) -> Result<Option<Profile>> {
        self.resolve_at(&crate::keys::data_dir()?)
    }

    pub fn matches(&self, server: Option<&Server>) -> bool {
        self.0 == Choice::for_server(server)
    }

    /// Save the displayed connection, or choose OpenRouter explicitly.
    pub fn save(&self, server: Option<&Server>) -> Result<Self> {
        self.save_at(&crate::keys::data_dir()?, server)
    }

    fn load_at(dir: &Path) -> Result<Self> {
        let file = match File::open(dir.join(FILE)) {
            Ok(file) => file,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => return Err(err.into()),
        };
        let info = file.metadata()?;
        ensure!(info.is_file(), "Expected a default analysis provider file");
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 <= LIMIT
            && let Ok(choice) = serde_json::from_slice(&bytes)
        {
            return Ok(Self(choice));
        }
        Ok(Self(Choice::Invalid {
            digest: Sha256::digest(&bytes).into(),
            size: info.len(),
            modified: info.modified().ok(),
        }))
    }

    fn resolve_at(&self, dir: &Path) -> Result<Option<Profile>> {
        let store = match self.0 {
            Choice::OpenRouter {} => return Ok(None),
            Choice::OpenAI { .. } => &OPENAI,
            Choice::OpenWebUI { .. } => &WEBUI,
            Choice::Invalid { .. } => {
                bail!("Invalid default analysis provider. Choose a provider in Model settings.")
            }
        };
        let profile = store.profile(&dir.join(store.filename))?
            .filter(|p| self.matches(Some(&p.server)))
            .with_context(|| format!("The default {} connection changed or was removed. Choose a provider in Model settings.", store.label))?;
        Ok(Some(profile))
    }

    fn save_at(&self, dir: &Path, server: Option<&Server>) -> Result<Self> {
        let write = || {
            crate::stored_json::update(&dir.join(FILE), LABEL, || {
                ensure!(
                    Self::load_at(dir)? == *self,
                    "Another window changed the default analysis provider. Reload it before saving."
                );
                Ok(Choice::for_server(server))
            })
            .map(Self)
        };
        let Some(server) = server else { return write() };
        let store = server.store();
        let path = dir.join(store.filename);
        // Keep the credential stable until the checked preference write commits.
        crate::stored_json::locked(&path, store.label, |_| {
            store.current(&path, server, |_| write())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{prefer, save_openai_at, store};
    use super::*;
    use std::fs;

    #[test]
    fn a_default_uses_only_the_chosen_credential_and_follows_its_preferred_model() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let router = dir.join("openrouter.json");
        fs::write(&router, b"untouched")?;
        let start = Startup::load_at(dir)?;
        assert_eq!(start, Startup::default());
        assert!(start.matches(None) && start.resolve_at(dir)?.is_none());
        assert!(!dir.join(FILE).exists());

        let web = dir.join(WEBUI.filename);
        let site = "https://private.example.org/lab";
        let chat = store(&web, None, "Private", site, "chat-key")?;
        let selected = start.save_at(dir, Some(&chat))?;
        assert_eq!(selected, Startup::load_at(dir)?);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join(FILE))?)?,
            serde_json::json!({"provider":"openwebui", "revision":chat.revision})
        );
        assert!(selected.matches(Some(&chat)));
        assert!(!selected.matches(None));
        assert!(selected.resolve_at(dir)?.unwrap().preferred.is_none());
        prefer(&web, &chat, None, Some("local:latest"))?;
        let loaded = selected.resolve_at(dir)?.unwrap();
        assert_eq!(loaded.server, chat);
        assert_eq!(loaded.preferred.as_deref(), Some("local:latest"));
        assert!(start.save_at(dir, None).is_err());

        let direct = save_openai_at(
            &dir.join(OPENAI.filename),
            None,
            site,
            "direct-key",
            "chosen",
        )?;
        let mut same_revision = direct.server.clone();
        same_revision.revision = chat.revision;
        assert!(!selected.matches(Some(&same_revision)));
        let switched = selected.save_at(dir, Some(&direct.server))?;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(dir.join(FILE))?)?,
            serde_json::json!({"provider":"openai", "revision":direct.server.revision})
        );
        assert!(selected.save_at(dir, Some(&chat)).is_err());
        assert_eq!(Startup::load_at(dir)?, switched);
        assert_eq!(switched.resolve_at(dir)?.unwrap().server, direct.server);
        assert_eq!(switched.save_at(dir, None)?, start);
        assert_eq!(Startup::load_at(dir)?, start);
        assert_eq!(fs::read(&router)?, b"untouched");
        Ok(())
    }

    #[test]
    fn rotation_and_removal_never_redirect_a_default_or_allow_a_stale_save() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let path = dir.join(OPENAI.filename);
        let site = "https://example.org/v1";
        let first = save_openai_at(&path, None, site, "old-key", "model")?.server;
        let selected = Startup::default().save_at(dir, Some(&first))?;
        let next = save_openai_at(&path, Some(&first), site, "new-key", "model")?.server;
        assert!(selected.resolve_at(dir).is_err());
        assert!(selected.save_at(dir, Some(&first)).is_err());
        let mut changed = next.clone();
        changed.address = "https://other.example/".into();
        assert!(selected.save_at(dir, Some(&changed)).is_err());
        assert_eq!(Startup::load_at(dir)?, selected);

        let current = selected.save_at(dir, Some(&next))?;
        OPENAI.forget(&path, &next)?;
        assert!(current.resolve_at(dir).is_err());
        assert!(current.save_at(dir, Some(&next)).is_err());
        assert!(current.save_at(dir, None)?.resolve_at(dir)?.is_none());
        Ok(())
    }

    #[test]
    fn invalid_preferences_are_blocked_until_explicitly_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path();
        let file = dir.join(FILE);
        for bad in [
            "",
            "{",
            r#"{"provider":"unknown"}"#,
            r#"{"provider":"openai"}"#,
            r#"{"provider":"openrouter","revision":1}"#,
            r#"{"provider":"openwebui","revision":2,"url":"private"}"#,
            &"x".repeat(LIMIT as usize + 1),
        ] {
            fs::write(&file, bad)?;
            let invalid = Startup::load_at(dir)?;
            assert!(!invalid.matches(None));
            assert!(invalid.resolve_at(dir).is_err());
            assert!(Startup::default().save_at(dir, None).is_err());
            assert_eq!(invalid.save_at(dir, None)?, Startup::default());
            assert!(invalid.save_at(dir, None).is_err());
        }
        fs::write(&file, b"broken")?;
        let old = Startup::load_at(dir)?;
        fs::write(&file, b"edited")?;
        assert!(old.save_at(dir, None).is_err());
        assert_eq!(fs::read(file)?, b"edited");
        Ok(())
    }
}
