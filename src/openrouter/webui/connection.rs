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

mod startup;
pub use startup::Startup;

struct Store {
    filename: &'static str,
    magic: &'static [u8],
    label: &'static str,
    changed: &'static str,
    openai: bool,
}

const WEBUI: Store = Store {
    filename: "open-webui.dpapi",
    magic: b"W11TERM-OPENWEBUI-1\n",
    label: "Open WebUI",
    changed: "The Open WebUI connection changed. Close and reopen history to refresh it.",
    openai: false,
};
const OPENAI: Store = Store {
    filename: "openai.dpapi",
    magic: b"W11TERM-OPENAI-1\n",
    label: "OpenAI",
    changed: "The OpenAI connection changed. Choose Reload OpenAI connection in Model settings.",
    openai: true,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub address: String,
    revision: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_openai: bool,
}

impl Server {
    pub fn is_openai(&self) -> bool {
        self.is_openai
    }

    pub fn is_official_openai(&self) -> bool {
        self.is_openai && self.address.trim_end_matches('/') == "https://api.openai.com/v1"
    }

    pub fn provider(&self) -> &'static str {
        if !self.is_openai {
            "Open WebUI"
        } else if self.is_official_openai() {
            "OpenAI"
        } else {
            "OpenAI compatible"
        }
    }

    fn store(&self) -> &'static Store {
        if self.is_openai { &OPENAI } else { &WEBUI }
    }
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

fn normalized(address: &str, openai: bool) -> Result<String> {
    let url = base(address.trim())?;
    let path = url.path().trim_end_matches('/');
    // A copied endpoint and its API root identify the same credential.
    let path = if openai {
        path.strip_suffix("/chat/completions")
            .unwrap_or(path)
            .trim_end_matches('/')
    } else {
        path
    };
    let address = format!("{}{path}/", &url[..url::Position::BeforePath]);
    ensure!(address.len() <= 2048, "The server URL is too long");
    Ok(address)
}

impl Store {
    fn path(&self) -> Result<PathBuf> {
        Ok(crate::keys::data_dir()?.join(self.filename))
    }

    fn validate(&self, name: &str, token: &str) -> Result<()> {
        ensure!(
            !name.is_empty() && name.chars().count() <= 64 && !name.chars().any(char::is_control),
            "Give this connection a name of up to 64 characters"
        );
        ensure!(
            (1..=4096).contains(&token.len())
                && token
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._~+/=".contains(&c)),
            "Enter an {} API key",
            self.label
        );
        Ok(())
    }

    // The borrowed token never outlives the zeroizing DPAPI buffer. Check
    // the encrypted service discriminator as well as the outer file magic.
    fn read<T>(
        &self,
        path: &Path,
        inspect: impl FnOnce(Option<Record<'_>>) -> Result<T>,
    ) -> Result<T> {
        let Some(bytes) = super::super::read_small(path, 32 * 1024)
            .with_context(|| format!("Reading the {} connection", self.label))?
        else {
            return inspect(None);
        };
        let invalid = || format!("Invalid {} connection file", self.label);
        let encrypted = bytes.strip_prefix(self.magic).with_context(invalid)?;
        let record = crate::keys::crypt(encrypted, false)
            .with_context(|| format!("Windows could not unlock the {} connection", self.label))?;
        let data: Record<'_> =
            serde_json::from_slice(&record).map_err(|_| anyhow::anyhow!(invalid()))?;
        ensure!(data.server.is_openai == self.openai, "{}", invalid());
        self.validate(&data.server.name, data.token)?;
        base(&data.server.address)?;
        inspect(Some(data))
    }

    fn current<T>(
        &self,
        path: &Path,
        expected: &Server,
        inspect: impl FnOnce(Record<'_>) -> Result<T>,
    ) -> Result<T> {
        ensure!(expected.is_openai == self.openai, "{}", self.changed);
        self.read(path, |data| {
            let data = data.context(self.changed)?;
            ensure!(&data.server == expected, "{}", self.changed);
            inspect(data)
        })
    }

    fn profile(&self, path: &Path) -> Result<Option<Profile>> {
        self.read(path, |data| {
            Ok(data.map(|data| Profile {
                server: data.server,
                preferred: data
                    .preferred
                    .filter(|id| super::completions::valid_model(id)),
            }))
        })
    }

    fn save(
        &self,
        path: &Path,
        expected: Option<&Server>,
        name: &str,
        address: &str,
        token: &str,
        preferred: Option<String>,
    ) -> Result<Profile> {
        let mut server = Server {
            name: name.trim().into(),
            address: normalized(address, self.openai)?,
            revision: rand::random(),
            is_openai: self.openai,
        };
        if self.openai {
            server.name = server.provider().into();
        }
        ensure!(
            preferred
                .as_deref()
                .is_none_or(super::completions::valid_model),
            "Enter a valid {} model ID",
            self.label
        );
        crate::stored_json::locked(path, self.label, |directory| {
            self.read(path, |current| {
                ensure!(
                    current.as_ref().map(|data| &data.server) == expected,
                    "{}",
                    self.changed
                );
                let token = if self.openai && token.is_empty() {
                    let previous = current.context("Enter an OpenAI API key")?;
                    ensure!(
                        previous.server.address == server.address,
                        "Enter an API key for the new server URL"
                    );
                    previous.token
                } else {
                    token
                };
                self.validate(&server.name, token)?;
                persist(
                    path,
                    directory,
                    Record {
                        server,
                        token,
                        preferred,
                    },
                )
            })
        })
    }

    fn forget(&self, path: &Path, expected: &Server) -> Result<()> {
        crate::stored_json::locked(path, self.label, |_| {
            self.current(path, expected, |_| {
                std::fs::remove_file(path)
                    .with_context(|| format!("Removing the {} connection", self.label))
            })
        })
    }

    fn headers(
        &self,
        path: &Path,
        server: &Server,
        streaming: bool,
    ) -> Result<(Url, Zeroizing<Vec<u16>>)> {
        self.current(path, server, |data| {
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
        })
    }
}

pub fn profile() -> Result<Option<Profile>> {
    WEBUI.profile(&WEBUI.path()?)
}

pub fn openai_profile() -> Result<Option<Profile>> {
    OPENAI.profile(&OPENAI.path()?)
}

pub fn configured() -> Result<Option<Server>> {
    Ok(profile()?.map(|profile| profile.server))
}

pub fn save(expected: Option<&Server>, name: &str, address: &str, token: &str) -> Result<Server> {
    store(&WEBUI.path()?, expected, name, address, token)
}

fn store(
    path: &Path,
    expected: Option<&Server>,
    name: &str,
    address: &str,
    token: &str,
) -> Result<Server> {
    Ok(WEBUI
        .save(path, expected, name, address, token, None)?
        .server)
}

pub fn save_openai(
    expected: Option<&Server>,
    address: &str,
    token: &str,
    model: &str,
) -> Result<Profile> {
    save_openai_at(&OPENAI.path()?, expected, address, token, model)
}

fn save_openai_at(
    path: &Path,
    expected: Option<&Server>,
    address: &str,
    token: &str,
    model: &str,
) -> Result<Profile> {
    let model = model.trim();
    OPENAI.save(
        path,
        expected,
        "",
        address,
        token,
        (!model.is_empty()).then(|| model.to_owned()),
    )
}

fn persist(path: &Path, directory: &Path, data: Record<'_>) -> Result<Profile> {
    let store = data.server.store();
    let plaintext = Zeroizing::new(serde_json::to_vec(&data)?);
    let encrypted = crate::keys::crypt(&plaintext, true)?;
    let mut file = crate::control::security::private_tempfile(directory)?;
    file.write_all(store.magic)?;
    file.write_all(&encrypted)?;
    file.as_file().sync_all()?;
    crate::stored_json::persist_with_retry(
        file,
        path,
        &format!("the {} connection", store.label),
        || Ok(()),
        std::thread::sleep,
    )?;
    Ok(Profile {
        server: data.server,
        preferred: data.preferred,
    })
}

pub fn set_preference(server: &Server, expected: Option<&str>, model: Option<&str>) -> Result<()> {
    prefer(&server.store().path()?, server, expected, model)
}

fn prefer(path: &Path, server: &Server, expected: Option<&str>, model: Option<&str>) -> Result<()> {
    let store = server.store();
    ensure!(
        model.is_none_or(super::completions::valid_model),
        "Enter a valid {} model ID",
        store.label
    );
    crate::stored_json::locked(path, store.label, |directory| {
        store.current(path, server, |mut data| {
            ensure!(
                data.preferred
                    .as_deref()
                    .filter(|id| super::completions::valid_model(id))
                    == expected,
                "The preferred model changed. {}",
                if server.is_openai() {
                    "Choose Reload OpenAI connection in Model settings."
                } else {
                    "Reopen Open WebUI history and select Use for analysis."
                }
            );
            data.preferred = model.map(str::to_owned);
            persist(path, directory, data)?;
            Ok(())
        })
    })
}

pub fn forget(expected: &Server) -> Result<()> {
    WEBUI.forget(&WEBUI.path()?, expected)
}

pub fn forget_openai(expected: &Server) -> Result<()> {
    OPENAI.forget(&OPENAI.path()?, expected)
}

pub(super) fn credentials(server: &Server) -> Result<(Url, Zeroizing<Vec<u16>>)> {
    credentials_for(server, false)
}

pub(super) fn credentials_for(
    server: &Server,
    streaming: bool,
) -> Result<(Url, Zeroizing<Vec<u16>>)> {
    WEBUI.headers(&WEBUI.path()?, server, streaming)
}

pub(super) fn model_credentials(
    server: &Server,
    streaming: bool,
) -> Result<(Url, Zeroizing<Vec<u16>>)> {
    let store = server.store();
    store.headers(&store.path()?, server, streaming)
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
        assert!(
            WEBUI
                .validate("server", "token\r\nHost: elsewhere")
                .is_err()
        );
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
        WEBUI.read(&file, |data| {
            let data = data.unwrap();
            assert_eq!(data.server, server);
            assert_eq!(data.token, "token-a");
            assert_eq!(data.preferred.as_deref(), Some(model));
            Ok(())
        })?;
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
        WEBUI.read(&file, |data| {
            let data = data.unwrap();
            assert_eq!(data.server, updated);
            assert_eq!(data.token, "token-b");
            assert!(data.preferred.is_none());
            Ok(())
        })?;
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
        assert_eq!(
            WEBUI.profile(&file)?.map(|p| p.server),
            Some(server.clone())
        );
        assert!(store(&file, None, "Old", "https://old.example", token).is_err());
        let replacement = store(
            &file,
            Some(&server),
            "New",
            "https://new.example",
            "different",
        )?;
        assert!(store(&file, Some(&server), "Old", "https://old.example", token).is_err());
        assert_eq!(WEBUI.profile(&file)?.map(|p| p.server), Some(replacement));
        Ok(())
    }

    #[test]
    fn normalizes_api_endpoints_without_changing_webui_or_loosening_url_checks() -> Result<()> {
        for (input, expected) in [
            (
                "https://API.OpenAI.com:443/v1",
                "https://api.openai.com/v1/",
            ),
            (
                "https://api.openai.com/v1/chat/completions/",
                "https://api.openai.com/v1/",
            ),
            (
                "https://openrouter.ai/api/v1",
                "https://openrouter.ai/api/v1/",
            ),
            (crate::openrouter::CHAT, "https://openrouter.ai/api/v1/"),
            (
                "https://example.org/lab%20a/api/chat/completions",
                "https://example.org/lab%20a/api/",
            ),
            (
                "https://example.org/chat/completions",
                "https://example.org/",
            ),
            ("https://chat/completions", "https://chat/completions/"),
            ("http://127.0.0.1:14444/v1/", "http://127.0.0.1:14444/v1/"),
        ] {
            assert_eq!(normalized(input, true)?, expected);
        }
        assert_eq!(
            normalized("https://example.org/chat/completions", false)?,
            "https://example.org/chat/completions/"
        );
        for bad in [
            "",
            "http://localhost/v1",
            "http://127.0.0.1.host",
            "http://192.0.2.1/v1",
            "https://user@host/v1",
            "https://host/v1?token=secret",
            "https://host/v1#x",
        ] {
            assert!(normalized(bad, true).is_err(), "{bad}");
        }
        let legacy = serde_json::json!({"name":"Lab", "address":"https://api.openai.com/v1/", "revision":123});
        let web: Server = serde_json::from_value(legacy.clone())?;
        assert!(!web.is_openai());
        assert_eq!(web.provider(), "Open WebUI");
        assert_eq!(serde_json::to_value(&web)?, legacy);
        Ok(())
    }

    #[test]
    fn openai_connection_binds_the_key_to_one_normalized_destination_and_revision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join(OPENAI.filename);
        let api = "https://api.openai.com/v1";
        let local = "http://127.0.0.1:8181/v1";
        let token = "openai-secret-fixture";
        let save = |expected: Option<&Server>, url: &str, key: &str, model: &str| {
            save_openai_at(&file, expected, url, key, model)
        };
        assert!(save(None, api, "", "").is_err());
        assert!(save(None, api, "bad\r\nkey", "").is_err());
        assert!(save(None, api, token, "bad id").is_err());
        let first = save(None, api, token, "")?;
        assert!(first.preferred.is_none());
        assert!(first.server.is_openai());
        assert_eq!(first.server.provider(), "OpenAI");
        assert!(
            !std::fs::read(&file)?
                .windows(token.len())
                .any(|s| s == token.as_bytes())
        );
        assert!(save(None, api, "other", "model").is_err());
        assert!(save(Some(&first.server), local, "", "model").is_err());
        assert!(
            save(
                Some(&first.server),
                "https://api.openai.com/v2",
                "",
                "model"
            )
            .is_err()
        );
        let revised = save(
            Some(&first.server),
            "https://api.openai.com/v1/chat/completions",
            "",
            "model",
        )?;
        assert_eq!(revised.preferred.as_deref(), Some("model"));
        assert!(OPENAI.headers(&file, &first.server, false).is_err());
        assert!(OPENAI.forget(&file, &first.server).is_err());
        let (url, headers) = OPENAI.headers(&file, &revised.server, true)?;
        assert_eq!(url.as_str(), "https://api.openai.com/v1/");
        assert!(String::from_utf16(&headers)?.ends_with(&format!("Bearer {token}\r\n")));
        let replacement = save(Some(&revised.server), local, "local-key", "new-model")?;
        assert_eq!(replacement.server.provider(), "OpenAI compatible");
        assert!(save(Some(&revised.server), local, "other", "").is_err());
        assert!(OPENAI.headers(&file, &revised.server, true).is_err());
        assert!(prefer(&file, &revised.server, Some("model"), None).is_err());
        prefer(
            &file,
            &replacement.server,
            Some("new-model"),
            Some("local-model"),
        )?;
        assert!(prefer(&file, &replacement.server, Some("new-model"), None).is_err());
        let current = OPENAI.profile(&file)?.unwrap();
        assert_eq!(current.server, replacement.server);
        assert_eq!(current.preferred.as_deref(), Some("local-model"));
        let (url, headers) = OPENAI.headers(&file, &current.server, false)?;
        assert_eq!(url.as_str(), "http://127.0.0.1:8181/v1/");
        assert!(String::from_utf16(&headers)?.ends_with("Bearer local-key\r\n"));
        OPENAI.forget(&file, &current.server)?;
        assert!(OPENAI.profile(&file)?.is_none());
        assert!(OPENAI.headers(&file, &current.server, true).is_err());
        Ok(())
    }

    #[test]
    fn model_credentials_and_history_stay_separate_even_if_a_file_is_mislabeled() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let web = dir.path().join(WEBUI.filename);
        let api = dir.path().join(OPENAI.filename);
        let same = "https://example.org/lab/";
        let chat = store(&web, None, "Lab", same, "history-only")?;
        let model = save_openai_at(&api, None, same, "model-only", "test")?.server;
        assert!(WEBUI.headers(&web, &model, false).is_err());
        assert!(OPENAI.headers(&api, &chat, true).is_err());
        assert!(WEBUI.forget(&web, &model).is_err());
        assert!(OPENAI.forget(&api, &chat).is_err());
        assert!(WEBUI.profile(&api).is_err());
        assert!(OPENAI.profile(&web).is_err());
        let original = std::fs::read(&web)?;
        let body = original.strip_prefix(WEBUI.magic).unwrap();
        std::fs::write(&api, [OPENAI.magic, body].concat())?;
        assert!(OPENAI.profile(&api).is_err());
        assert!(OPENAI.headers(&api, &model, true).is_err());
        assert_eq!(WEBUI.profile(&web)?.unwrap().server, chat);
        Ok(())
    }
}
