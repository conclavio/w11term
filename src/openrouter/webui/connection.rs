//! A credential is bound to exactly one explicitly configured server. Neither
//! the key nor a URL supplied by a chat ever enters the browser view model.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use url::Url;
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"W11TERM-OPENWEBUI-1\n";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub address: String,
    revision: u64,
}

/// A local convenience for the next explicit provider selection. The preference
/// is independent of the credential revision bound to requests already reviewed.
pub struct Profile {
    pub server: Server,
    pub preferred: Option<String>,
}

impl From<Server> for Profile {
    fn from(server: Server) -> Self {
        Self {
            server,
            preferred: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Record<'a> {
    server: Server,
    token: &'a str,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred: Option<String>,
}

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("open-webui.dpapi"))
}

pub(super) fn base(address: &str) -> Result<Url> {
    const HELP: &str = "Use the HTTPS server URL without credentials, query or fragment. HTTP is allowed only on 127.0.0.1.";
    ensure!(
        address.len() <= 2048
            && !address.contains(['\\', '@', '?', '#'])
            && !address.chars().any(|c| c.is_whitespace() || c.is_control()),
        HELP
    );
    let url = Url::parse(address).context(HELP)?;
    ensure!(
        (address.starts_with("https://")
            || (address.starts_with("http://127.0.0.1")
                && url.scheme() == "http"
                && url.host_str() == Some("127.0.0.1")))
            && url.host_str().is_some()
            && url.port_or_known_default().is_some_and(|p| p != 0)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        HELP
    );
    Ok(url)
}

fn validate(name: &str, token: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control),
        "Give this connection a name of up to 64 characters"
    );
    ensure!(
        (1..=4096).contains(&token.len())
            && token
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-._~+/=".contains(&c)),
        "Enter an Open WebUI API key"
    );
    Ok(())
}

fn read<T>(path: &Path, inspect: impl FnOnce(Record<'_>) -> Result<T>) -> Result<Option<T>> {
    let Some(bytes) =
        super::super::read_small(path, 32 * 1024).context("Reading the Open WebUI connection")?
    else {
        return Ok(None);
    };
    let encrypted = bytes
        .strip_prefix(MAGIC)
        .context("Invalid Open WebUI connection file")?;
    let record = crate::keys::crypt(encrypted, false)
        .context("Windows could not unlock the Open WebUI connection")?;
    let data: Record<'_> = serde_json::from_slice(&record)
        .map_err(|_| anyhow::anyhow!("Invalid Open WebUI connection"))?;
    validate(&data.server.name, data.token)?;
    base(&data.server.address)?;
    inspect(data).map(Some)
}

pub fn profile() -> Result<Option<Profile>> {
    read(&path()?, |data| {
        Ok(Profile {
            server: data.server,
            preferred: data
                .preferred
                .filter(|id| super::completions::valid_model(id)),
        })
    })
}

pub fn configured() -> Result<Option<Server>> {
    read(&path()?, |data| Ok(data.server))
}

pub fn save(expected: Option<&Server>, name: &str, address: &str, token: &str) -> Result<Server> {
    store(&path()?, expected, name, address, token)
}

const CHANGED: &str = "The Open WebUI connection changed. Close and reopen history to refresh it.";

fn store(
    path: &Path,
    expected: Option<&Server>,
    name: &str,
    address: &str,
    token: &str,
) -> Result<Server> {
    let name = name.trim();
    validate(name, token)?;
    let url = base(address.trim())?;
    let server = Server {
        name: name.into(),
        address: format!("{}/", url.as_str().trim_end_matches('/')),
        revision: rand::random(),
    };
    crate::stored_json::locked(path, "Open WebUI connection", |directory| {
        let current = read(path, |data| Ok(data.server))?;
        ensure!(current.as_ref() == expected, CHANGED);
        persist(
            path,
            directory,
            Record {
                server,
                token,
                preferred: None,
            },
        )
    })
}

fn persist(path: &Path, directory: &Path, data: Record<'_>) -> Result<Server> {
    let plaintext = Zeroizing::new(serde_json::to_vec(&data)?);
    let encrypted = crate::keys::crypt(&plaintext, true)?;
    let mut file = crate::control::security::private_tempfile(directory)?;
    file.write_all(MAGIC)?;
    file.write_all(&encrypted)?;
    file.as_file().sync_all()?;
    crate::stored_json::persist_with_retry(
        file,
        path,
        "the Open WebUI connection",
        || Ok(()),
        std::thread::sleep,
    )?;
    Ok(data.server)
}

pub fn set_preference(server: &Server, expected: Option<&str>, model: Option<&str>) -> Result<()> {
    prefer(&path()?, server, expected, model)
}

fn prefer(path: &Path, server: &Server, expected: Option<&str>, model: Option<&str>) -> Result<()> {
    ensure!(
        model.is_none_or(super::completions::valid_model),
        "Enter a valid Open WebUI model ID"
    );
    crate::stored_json::locked(path, "Open WebUI connection", |directory| {
        read(path, |mut data| {
            ensure!(data.server == *server, CHANGED);
            ensure!(
                data.preferred
                    .as_deref()
                    .filter(|id| super::completions::valid_model(id))
                    == expected,
                "The preferred model changed. Reopen Open WebUI history to refresh it."
            );
            data.preferred = model.map(str::to_owned);
            persist(path, directory, data)?;
            Ok(())
        })?
        .context(CHANGED)
    })
}

pub fn forget(expected: &Server) -> Result<()> {
    let path = path()?;
    crate::stored_json::locked(&path, "Open WebUI connection", |_| {
        ensure!(
            read(&path, |data| Ok(data.server))?.as_ref() == Some(expected),
            CHANGED
        );
        std::fs::remove_file(&path).context("Removing the Open WebUI connection")
    })
}

pub(super) fn credentials(server: &Server) -> Result<(Url, Zeroizing<Vec<u16>>)> {
    credentials_for(server, false)
}

pub(super) fn credentials_for(
    server: &Server,
    streaming: bool,
) -> Result<(Url, Zeroizing<Vec<u16>>)> {
    read(&path()?, |data| {
        ensure!(data.server == *server, CHANGED);
        let url = base(&data.server.address)?;
        let prefix = if streaming {
            "Accept: text/event-stream, application/json\r\nAuthorization: Bearer "
        } else {
            "Accept: application/json\r\nAuthorization: Bearer "
        };
        let mut headers = Zeroizing::new(prefix.encode_utf16().collect::<Vec<_>>());
        headers.extend(data.token.encode_utf16());
        headers.extend("\r\n".encode_utf16());
        Ok((url, headers))
    })?
    .context(CHANGED)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_credentials_in_urls_header_injection_and_remote_http() {
        for address in [
            "http://example.org",
            "http://127.0.0.1.example.org",
            "http://127.0.0.1@host",
            "https://user:pass@host",
            "https://host?key=x",
            "https://host#123",
            "file:///C:/keys",
            "https://host\\other",
            "https://host:0",
        ] {
            assert!(base(address).is_err(), "{address}");
        }
        assert!(base("https://chat.example.org:1234/subpath/").is_ok());
        assert!(base("http://127.0.0.1:8080").is_ok());
        assert!(validate("server", "token\r\nHost: elsewhere").is_err());
    }

    #[test]
    fn a_model_preference_belongs_to_one_credential_and_never_overwrites_a_newer_choice()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("models.dpapi");
        let server = store(&file, None, "Desk", "https://chat.example", "token-a")?;
        let model = "my-private-model:latest";
        assert!(prefer(&file, &server, None, Some("bad model")).is_err());
        prefer(&file, &server, None, Some(model))?;
        assert!(
            !std::fs::read(&file)?
                .windows(model.len())
                .any(|s| s == model.as_bytes())
        );
        assert!(prefer(&file, &server, None, Some("other")).is_err());
        read(&file, |data| {
            assert_eq!(data.server, server);
            assert_eq!(data.token, "token-a");
            assert_eq!(data.preferred.as_deref(), Some(model));
            Ok(())
        })?
        .unwrap();
        prefer(&file, &server, Some(model), Some("replacement"))?;
        assert!(prefer(&file, &server, Some(model), None).is_err());
        prefer(&file, &server, Some("replacement"), None)?;
        prefer(&file, &server, None, Some(model))?;
        let updated = store(
            &file,
            Some(&server),
            "Desk",
            "https://chat.example",
            "token-b",
        )?;
        assert!(prefer(&file, &server, Some(model), None).is_err());
        read(&file, |data| {
            assert_eq!(data.server, updated);
            assert_eq!(data.token, "token-b");
            assert!(data.preferred.is_none());
            Ok(())
        })?
        .unwrap();
        std::fs::remove_file(&file)?;
        assert!(prefer(&file, &updated, None, Some(model)).is_err());
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn protected_record_does_not_retarget_a_stale_window() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("history.dpapi");
        let token = "fixture-key-secret";
        let server = store(&file, None, "Desk", "https://chat.example/prefix", token)?;
        assert_eq!(server.address, "https://chat.example/prefix/");
        assert!(
            !std::fs::read(&file)?
                .windows(token.len())
                .any(|s| s == token.as_bytes())
        );
        assert_eq!(read(&file, |data| Ok(data.server))?, Some(server.clone()));
        assert!(store(&file, None, "Old", "https://old.example", token).is_err());
        let replacement = store(
            &file,
            Some(&server),
            "New",
            "https://new.example",
            "different",
        )?;
        assert!(store(&file, Some(&server), "Old", "https://old.example", token).is_err());
        assert_eq!(read(&file, |data| Ok(data.server))?, Some(replacement));
        Ok(())
    }
}
