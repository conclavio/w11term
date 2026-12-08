use anyhow::{Context, Result, ensure};
use russh::{
    AgentAuthError, Signer,
    keys::{
        Certificate, HashAlg,
        agent::{AgentIdentity, client::AgentClient},
    },
};
use std::{ffi::OsStr, time::Duration};
use tokio::net::windows::named_pipe::NamedPipeClient;

use crate::options::{AgentFingerprint, AgentPipe};

pub(super) type WindowsAgent = AgentClient<NamedPipeClient>;

const DEFAULT_PIPE: &str = r"\\.\pipe\openssh-ssh-agent";

fn resolve_pipe(source: Option<&AgentPipe>, inherited: Option<&OsStr>) -> Result<String> {
    let source = source.map(AgentPipe::as_str);
    if let Some(path) = source
        && path != AgentPipe::ENVIRONMENT
    {
        return Ok(path.to_owned());
    }
    let Some(value) = inherited.filter(|value| !value.is_empty()) else {
        ensure!(
            source.is_none(),
            "SSH_AUTH_SOCK is not set for this endpoint"
        );
        return Ok(DEFAULT_PIPE.to_owned());
    };
    let invalid = r"SSH_AUTH_SOCK must name a local Windows SSH agent pipe (\\.\pipe\name)";
    let value = value.to_str().context(invalid)?;
    ensure!(value == value.trim(), "{invalid}");
    let pipe: AgentPipe = value.parse().context(invalid)?;
    ensure!(pipe.as_str() != AgentPipe::ENVIRONMENT, "{invalid}");
    Ok(pipe.as_str().to_owned())
}

pub(super) async fn connect(source: Option<&AgentPipe>) -> Result<WindowsAgent> {
    let inherited = std::env::var_os(AgentPipe::ENVIRONMENT);
    let pipe = resolve_pipe(source, inherited.as_deref())?;
    AgentClient::connect_named_pipe(&pipe)
        .await
        .with_context(|| match source.map(AgentPipe::as_str) {
            None => "cannot connect to the default Windows SSH agent".into(),
            Some(AgentPipe::ENVIRONMENT) => {
                "cannot connect to the Windows SSH agent from SSH_AUTH_SOCK".into()
            }
            Some(path) => format!("cannot connect to the Windows SSH agent at {path}"),
        })
}

pub(super) struct CertificateSigner<'a> {
    agent: &'a mut WindowsAgent,
    identity: &'a AgentIdentity,
}

impl<'a> CertificateSigner<'a> {
    pub(super) fn matching(
        agent: &'a mut WindowsAgent,
        identities: &'a [AgentIdentity],
        desired: &Certificate,
    ) -> Option<Self> {
        // If the agent has the exact certificate, honor any constraints on that
        // entry. Agents holding only the plain key sign the same SSH payload
        // using its public key blob while the server receives the certificate.
        let identity = identities.iter().find(|identity| {
            matches!(identity, AgentIdentity::Certificate { certificate, .. } if certificate == desired)
        }).or_else(|| {
            identities.iter().find(|identity| {
                matches!(identity, AgentIdentity::PublicKey { key, .. } if key.key_data() == desired.public_key())
            })
        })?;
        Some(Self { agent, identity })
    }
}

impl Signer for CertificateSigner<'_> {
    type Error = AgentAuthError;

    async fn auth_sign(
        &mut self,
        _: &AgentIdentity,
        hash_alg: Option<HashAlg>,
        data: Vec<u8>,
    ) -> Result<Vec<u8>, Self::Error> {
        Ok(self
            .agent
            .sign_request(self.identity, hash_alg, data)
            .await?)
    }
}

#[derive(Debug)]
pub struct Key {
    pub fingerprint: AgentFingerprint,
    pub algorithm: String,
    pub comment: String,
}

/// Read the agent's public key inventory for a user who requested it.
pub async fn list_keys(source: Option<&AgentPipe>) -> Result<Vec<Key>> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut agent = connect(source).await?;
        let mut keys = agent
            .request_identities()
            .await
            .context("could not list Windows SSH agent keys")?
            .into_iter()
            .filter_map(|identity| match identity {
                AgentIdentity::PublicKey { key, comment } => Some(Key {
                    fingerprint: AgentFingerprint::for_key(&key),
                    algorithm: key.algorithm().to_string(),
                    comment: crate::prompts::sanitize_single_line(&comment, 80),
                }),
                AgentIdentity::Certificate { .. } => None,
            })
            .collect::<Vec<_>>();
        keys.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
        keys.dedup_by(|a, b| a.fingerprint == b.fingerprint);
        Ok(keys)
    })
    .await
    .context("Windows SSH agent did not respond")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};

    #[test]
    fn pipe_resolution_preserves_configured_default_and_inherited_choices() {
        let configured: AgentPipe = r"\\.\pipe\work-agent".parse().unwrap();
        let selector: AgentPipe = "$SSH_AUTH_SOCK".parse().unwrap();
        assert_eq!(
            resolve_pipe(Some(&configured), Some(OsStr::new("unused"))).unwrap(),
            configured.as_str()
        );
        for empty in [None, Some(OsStr::new(""))] {
            assert_eq!(resolve_pipe(None, empty).unwrap(), DEFAULT_PIPE);
            assert!(
                resolve_pipe(Some(&selector), empty)
                    .unwrap_err()
                    .to_string()
                    .contains("SSH_AUTH_SOCK is not set")
            );
        }
        for source in [None, Some(&selector)] {
            assert_eq!(
                resolve_pipe(source, Some(OsStr::new(r"\\.\PIPE\Agent 2"))).unwrap(),
                r"\\.\pipe\Agent 2"
            );
        }
    }

    #[test]
    fn inherited_agent_requires_a_concrete_local_pipe() {
        let selector: AgentPipe = "SSH_AUTH_SOCK".parse().unwrap();
        let non_unicode = OsString::from_wide(&[0xD800]);
        for value in [
            OsStr::new(r"\\other-host\pipe\agent"),
            OsStr::new(r"\\?\pipe\agent"),
            OsStr::new(r"\\.\pipe\"),
            OsStr::new(r"\\.\pipe\one\two"),
            OsStr::new(r"\\.\pipe\agent "),
            OsStr::new("/tmp/agent.sock"),
            OsStr::new("SSH_AUTH_SOCK"),
            OsStr::new("$SSH_AUTH_SOCK"),
            non_unicode.as_os_str(),
        ] {
            for source in [None, Some(&selector)] {
                let error = resolve_pipe(source, Some(value)).unwrap_err();
                assert!(
                    error
                        .to_string()
                        .contains("SSH_AUTH_SOCK must name a local")
                );
            }
        }
    }
}
