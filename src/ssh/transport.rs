use super::durability::{LifecycleError, Program};
use super::game_resume;
use super::negotiation::{InitialSshAlgorithms, VerifiedHandshake};
use super::sharing::{ConnectionOffer, ConnectionShare, ShareSlot, Sharing, ShellChannel};
use super::{
    AdditionalSshAuthentication, ConnectionProgress, ConnectionStep, SESSION_SETUP_TIMEOUT,
    SshKeySource, VerifiedSshAuthentication, agent,
};
use crate::{
    credential_vault,
    events::{
        AttemptGuard, DotfileSyncReport, DotfileSyncStatus, Events, RetryWait, SshAttemptOutcome,
        ToolBundleSyncReport, ToolBundleSyncStatus,
    },
    options::{AgentFingerprint, AgentPipe, Authentication, SshOptions},
    prompts::{Answer, AuthenticationEndpoint, Challenge, Prompts, Question},
    terminal::{ScopedInput, TransportInput},
};
use anyhow::{Context, Result, ensure};
use russh::{
    AgentAuthError, client,
    keys::{
        Certificate, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate,
        ssh_key::{Kdf, certificate::CertType},
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use wezterm_term::TerminalSize;
use zeroize::Zeroizing;

mod auth_deadline;
pub(super) use auth_deadline::AuthBudget;
#[cfg(test)]
use auth_deadline::AuthTimeout;
#[cfg(test)]
mod agent_deadline_tests;
#[cfg(test)]
mod auth_deadline_tests;

mod credential_io;
mod handshake_deadline;

const WORKSPACE_COMMAND_INTERRUPTED: &str =
    "Workspace command interrupted; reopen the workspace to run it again";

#[derive(Debug)]
pub enum Event {
    /// Arrives before this viewer's first paint or any reconstructed terminal data.
    HerdrViewer,
    Data(Vec<u8>),
    Status(String),
    SessionListUpdated(String),
    Connected(u64),
    ConnectionProgress(Arc<ConnectionProgress>),
    /// A retry has been scheduled and supersedes the previous transport.
    Reconnecting(u32),
    /// Final SSH failure from the transport launcher.
    ConnectionFailed(String),
    ConnectionStopped,
    /// Ordered after the last bytes from this generation and before any retry.
    Disconnected,
}
#[derive(Debug)]
struct Permanent(String);
impl std::fmt::Display for Permanent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Permanent {}
fn stop(message: impl Into<String>) -> anyhow::Error {
    Permanent(message.into()).into()
}

async fn wait_for_retry_deadline(deadline: Option<Instant>, ready: Option<&OnceLock<Instant>>) {
    if let Some(deadline) = deadline {
        tokio::time::sleep_until(deadline).await;
        if ready.is_none_or(|ready| ready.get().is_none()) {
            return;
        }
    }
    std::future::pending().await
}

fn ceil_seconds(duration: Duration) -> u64 {
    duration.as_secs() + u64::from(duration.subsec_nanos() != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn headless_encrypted_identity_reports_the_unlock_requirement() {
        use russh::keys::{Algorithm, ssh_key::LineEnding};

        let file = tempfile::NamedTempFile::new().unwrap();
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .unwrap()
            .encrypt(&mut rand::rng(), "fixture passphrase")
            .unwrap();
        std::fs::write(
            file.path(),
            key.to_openssh(LineEnding::LF).unwrap().as_bytes(),
        )
        .unwrap();
        let error = identity_key(file.path(), None, &mut None)
            .await
            .unwrap_err();
        assert!(error.is::<Permanent>());
        assert!(
            error
                .to_string()
                .contains("requires the GUI or an unlocked SSH agent")
        );
    }

    #[tokio::test]
    async fn an_expired_reconnect_deadline_leaves_a_ready_shell_running() {
        let now = Instant::now();
        let ready = OnceLock::new();
        tokio::time::timeout(
            Duration::from_secs(1),
            wait_for_retry_deadline(Some(now), Some(&ready)),
        )
        .await
        .unwrap();
        ready.set(now).unwrap();
        assert!(
            tokio::time::timeout(
                Duration::from_millis(50),
                wait_for_retry_deadline(Some(now), Some(&ready))
            )
            .await
            .is_err()
        );
    }
}

#[derive(Debug)]
pub(crate) struct AttemptStopped;

impl std::fmt::Display for AttemptStopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SSH connection attempt stopped")
    }
}

impl std::error::Error for AttemptStopped {}

#[derive(Default)]
struct PendingAttempt {
    guard: Option<AttemptGuard>,
    cancelled: Option<oneshot::Receiver<()>>,
}

impl PendingAttempt {
    fn begin(&mut self, events: &Events) {
        let (guard, cancelled) = events.begin_ssh_attempt();
        self.guard = Some(guard);
        self.cancelled = Some(cancelled);
    }

    fn finish(guard: &mut Option<AttemptGuard>, outcome: SshAttemptOutcome) -> Result<()> {
        if let Some(guard) = guard.take()
            && !guard.finish(outcome)
        {
            return Err(AttemptStopped.into());
        }
        Ok(())
    }

    async fn wait_for_stop(cancelled: &mut Option<oneshot::Receiver<()>>) {
        if let Some(receiver) = cancelled {
            let result = receiver.await;
            *cancelled = None;
            if result.is_ok() {
                return;
            }
        }
        // The sender also closes when the attempt becomes an established shell.
        std::future::pending().await
    }
}
pub(crate) struct Handler {
    options: SshOptions,
    prompts: Option<Prompts>,
    known_hosts: std::path::PathBuf,
    presented_host: Arc<OnceLock<PresentedHost>>,
    initial_algorithms: Arc<OnceLock<russh::Names>>,
    durable_peer: Option<String>,
    handshake_clock: watch::Sender<Option<Instant>>,
    pause_trust_deadline: bool,
}

struct PresentedHost {
    fingerprint: String,
    certificate: bool,
}

// OpenSSH uses a host-key alias verbatim, even for a connection on another
// port. Port 22 tells the known_hosts reader and writer to use the bare name.
fn host_key_target(options: &SshOptions) -> (&str, u16) {
    match options.host_key_alias.as_deref() {
        Some(alias) => (alias, 22),
        None => (&options.host, options.port),
    }
}

impl Handler {
    async fn known(&self, presented: &PublicKeyOrCertificate) -> Result<bool> {
        let (name, port) = host_key_target(&self.options);
        let name = name.to_owned();
        let path = self.known_hosts.clone();
        let pin = self.options.host_key.clone();
        let key = match presented {
            PublicKeyOrCertificate::PublicKey { key, hash_alg } => {
                PublicKeyOrCertificate::PublicKey {
                    key: key.clone(),
                    hash_alg: *hash_alg,
                }
            }
            PublicKeyOrCertificate::Certificate(cert) => PublicKeyOrCertificate::from(cert.clone()),
        };
        credential_io::trust_store(move |_| {
            super::known_hosts::verify(&path, &name, port, &key, pin.as_deref())
        })
        .await
    }

    async fn learn(&self, key: PublicKey) -> Result<()> {
        let (name, port) = host_key_target(&self.options);
        let name = name.to_owned();
        let path = self.known_hosts.clone();
        let clock = self.handshake_clock.clone();
        credential_io::trust_store(move |check| {
            super::known_hosts::learn(&path, &name, port, key, &|| {
                check()?;
                // russh owns this callback on another task. Canceling the
                // original handshake drops its receiver even if I/O is stuck.
                ensure!(
                    !clock.is_closed()
                        && clock
                            .borrow()
                            .is_some_and(|deadline| Instant::now() < deadline),
                    "SSH handshake ended before the host key could be saved"
                );
                Ok(())
            })
        })
        .await
    }
}
impl client::Handler for Handler {
    type Error = anyhow::Error;

    async fn kex_done(
        &mut self,
        _shared_secret: Option<&[u8]>,
        names: &russh::Names,
        _: &mut client::Session,
    ) -> Result<()> {
        self.initial_algorithms.get_or_init(|| names.clone());
        Ok(())
    }

    async fn check_server_key(&mut self, presented: &PublicKeyOrCertificate) -> Result<bool> {
        let key = presented.public_key();
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        if self
            .durable_peer
            .as_ref()
            .is_some_and(|saved| saved != &fingerprint)
        {
            return Err(stop("SSH host key differs from the saved durable session"));
        }
        ensure!(
            self.presented_host
                .get_or_init(|| PresentedHost {
                    fingerprint: fingerprint.clone(),
                    certificate: presented.certificate().is_some(),
                })
                .fingerprint
                == fingerprint,
            Permanent("SSH peer changed its host key during this connection".into())
        );
        match self.known(presented).await {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) => {
                return Err(stop(format!(
                    "host verification failed; known keys will not be replaced: {e}"
                )));
            }
        }
        let prompts = self.prompts.as_ref().ok_or_else(|| {
            let alias = self.options.host_key_alias.as_deref()
                .map(|name| format!(" (host key alias {name})"))
                .unwrap_or_default();
            stop(format!(
                "unknown host key for {}:{}{alias}: {fingerprint}. Verify it, then supply --host-key {fingerprint} or connect in the GUI",
                self.options.host, self.options.port
            ))
        })?;
        let question = Question::HostKey {
            host: self.options.host.clone(),
            port: self.options.port,
            host_key_alias: self.options.host_key_alias.clone(),
            algorithm: key.algorithm().to_string(),
            fingerprint,
        };
        let remaining = if self.pause_trust_deadline {
            self.handshake_clock
                .send_replace(None)
                .map(|deadline| deadline.saturating_duration_since(Instant::now()))
        } else {
            None
        };
        ensure!(
            !remaining.is_some_and(|duration| duration.is_zero()),
            "SSH handshake timed out"
        );
        let answer = tokio::select! {
            answer = prompts.ask(question) => answer.map_err(|e| stop(e.to_string())),
            () = self.handshake_clock.closed() => Err(stop("SSH handshake ended")),
        }?;
        if let Some(remaining) = remaining {
            self.handshake_clock
                .send_replace(Some(Instant::now() + remaining));
        }
        ensure!(
            matches!(answer, Answer::Trust(true)),
            Permanent("host key was not accepted".into())
        );
        self.learn(key)
            .await
            .map_err(|error| stop(format!("saving accepted host key: {error:#}")))?;
        Ok(true)
    }
}
struct UnlockedIdentity {
    path: PathBuf,
    encrypted_digest: [u8; 32],
    key: Arc<PrivateKey>,
}

#[derive(Default)]
pub(super) struct EndpointCredentials {
    password: Option<Zeroizing<String>>,
    unlocked_identity: Option<UnlockedIdentity>,
}

async fn identity_key(
    identity: &Path,
    prompts: Option<&Prompts>,
    cached: &mut Option<UnlockedIdentity>,
) -> Result<(Arc<PrivateKey>, Option<[u8; 32]>)> {
    let (key, encrypted_digest) =
        credential_io::load(identity, "loading identity", crate::keys::read_identity)
            .await
            .inspect_err(|_| *cached = None)?;
    let Some(encrypted_digest) = encrypted_digest else {
        *cached = None;
        return Ok((Arc::new(key), None));
    };
    if let Some(saved) = cached
        .as_ref()
        .filter(|saved| saved.path == identity && saved.encrypted_digest == encrypted_digest)
    {
        return Ok((saved.key.clone(), None));
    }
    *cached = None;
    // Bound the cost of local unlock even if the key file specifies its own
    // bcrypt work factor.
    ensure!(
        matches!(
            key.kdf(),
            Kdf::Bcrypt {
                rounds: 1..=1024,
                ..
            }
        ),
        Permanent("OpenSSH key must use 1 to 1024 bcrypt rounds for local unlock".into())
    );
    let prompts = prompts.ok_or_else(|| {
        stop("encrypted OpenSSH identity requires the GUI or an unlocked SSH agent")
    })?;
    let key = Arc::new(key);
    for attempt in 0..3 {
        let answer = prompts
            .ask(Question::IdentityPassphrase {
                identity: identity.to_string_lossy().into_owned(),
                retry: attempt > 0,
            })
            .await
            .map_err(|error| stop(error.to_string()))?;
        let Answer::IdentityPassphrase {
            passphrase,
            remember,
        } = answer
        else {
            return Err(stop("SSH identity unlock cancelled"));
        };
        let encrypted = key.clone();
        let decrypted =
            tokio::task::spawn_blocking(move || encrypted.decrypt(passphrase.as_bytes()))
                .await
                .map_err(|_| stop("SSH identity unlock worker failed"))?;
        if let Ok(key) = decrypted {
            return Ok((Arc::new(key), remember.then_some(encrypted_digest)));
        }
    }
    Err(stop(
        "could not unlock the OpenSSH private key after three attempts",
    ))
}

fn authentication_endpoint(options: &SshOptions, additional: bool) -> AuthenticationEndpoint {
    AuthenticationEndpoint::new(&options.host, options.port, &options.user, additional)
}

enum PasswordSource<'a> {
    Memory(&'a mut Option<Zeroizing<String>>),
    Factor,
    Vault {
        credential: Arc<credential_vault::Credential>,
        output: Option<&'a mpsc::Sender<Event>>,
    },
}

fn report_vault_error(error: anyhow::Error, output: Option<&mpsc::Sender<Event>>) {
    let message = format!("{error:#}");
    log::warn!("{message}");
    if let Some(output) = output {
        let _ = output.try_send(Event::Status(message));
    }
}

async fn password_authentication(
    session: &mut client::Handle<Handler>,
    options: &SshOptions,
    prompts: Option<&Prompts>,
    mut source: PasswordSource<'_>,
    budget: &mut AuthBudget,
) -> Result<client::AuthResult> {
    let additional = matches!(source, PasswordSource::Factor);
    let (mut first, initial_instruction, no_prompt) = match &mut source {
        PasswordSource::Vault { credential, output } => {
            let credential = Arc::clone(credential);
            let stored = credential_io::vault(move || credential.read())
                .await
                .unwrap_or_else(|error| {
                    report_vault_error(error, *output);
                    None
                });
            (
                stored,
                "After successful sign-in, this password will be stored in Windows Credential Manager for this SSH account and host key.",
                "Sign in through the w11term GUI to update the Windows vault password",
            )
        }
        PasswordSource::Memory(saved) => (
            saved.take(),
            "Password is kept in memory for reconnection, never saved to the profile.",
            "password authentication requires the GUI",
        ),
        PasswordSource::Factor => (
            None,
            "The server accepted your SSH key and requires a password to finish signing in.",
            "additional password authentication requires the GUI",
        ),
    };
    let mut attempt = 1;
    loop {
        let from_prompt = first.is_none();
        let candidate = if let Some(value) = first.take() {
            value
        } else {
            let prompts = prompts.ok_or_else(|| stop(no_prompt))?;
            let instructions = if attempt == 1 {
                initial_instruction
            } else if matches!(source, PasswordSource::Vault { .. }) {
                "Password rejected. A successful sign-in will update Windows Credential Manager."
            } else {
                "Password rejected. Try again."
            };
            let answer = prompts
                .ask(Question::authentication(
                    authentication_endpoint(options, additional),
                    instructions.into(),
                    vec![Challenge {
                        label: "Password".into(),
                        echo: false,
                    }],
                ))
                .await
                .map_err(|e| stop(e.to_string()))?;
            let Answer::Authentication(mut values) = answer else {
                return Err(stop("authentication cancelled"));
            };
            ensure!(
                values.len() == 1,
                Permanent("invalid password answer".into())
            );
            values.remove(0)
        };

        let reply = budget
            .wait(
                "waiting for a password response",
                session.authenticate_password(&options.user, candidate.as_str()),
            )
            .await;
        let closed = session.is_closed();
        match &mut source {
            PasswordSource::Memory(saved)
                if closed || reply.as_ref().map_or(true, client::AuthResult::success) =>
            {
                **saved = Some(candidate);
            }
            PasswordSource::Vault { credential, output }
                if from_prompt && reply.as_ref().is_ok_and(client::AuthResult::success) =>
            {
                let credential = Arc::clone(credential);
                if let Err(error) = credential_io::vault(move || credential.write(&candidate)).await
                {
                    report_vault_error(error, *output);
                }
            }
            _ => {}
        }

        let result = reply?;
        if let client::AuthResult::Failure {
            remaining_methods,
            partial_success: false,
        } = &result
        {
            ensure!(
                !closed,
                "SSH transport closed during password authentication"
            );
            if attempt < 3
                && (!additional || remaining_methods.contains(&russh::MethodKind::Password))
            {
                attempt += 1;
                continue;
            }
        }
        return Ok(result);
    }
}

async fn keyboard_interactive_authentication(
    session: &mut client::Handle<Handler>,
    options: &SshOptions,
    prompts: &Prompts,
    additional: bool,
    budget: &mut AuthBudget,
) -> Result<client::AuthResult> {
    use client::KeyboardInteractiveAuthResponse as Response;
    let mut result = budget
        .wait(
            "requesting keyboard-interactive challenges",
            session.authenticate_keyboard_interactive_start(&options.user, None),
        )
        .await?;
    let mut rounds = 0;
    loop {
        match result {
            Response::Success => return Ok(client::AuthResult::Success),
            Response::Failure {
                remaining_methods,
                partial_success,
            } => {
                ensure!(
                    !session.is_closed(),
                    "SSH transport closed during keyboard-interactive authentication"
                );
                return Ok(client::AuthResult::Failure {
                    remaining_methods,
                    partial_success,
                });
            }
            Response::InfoRequest {
                name,
                instructions,
                prompts: questions,
            } => {
                rounds += 1;
                ensure!(
                    rounds <= 16 && questions.len() <= 16,
                    Permanent("too many keyboard-interactive challenges".into())
                );
                let count = questions.len();
                let answer = if count == 0 {
                    Answer::Authentication(Vec::new())
                } else {
                    ensure!(
                        name.len() <= 1024
                            && instructions.len() <= 8192
                            && questions.iter().all(|p| p.prompt.len() <= 4096),
                        Permanent("authentication challenge exceeds display limits".into())
                    );
                    let remote_name = crate::prompts::sanitize_single_line(&name, 256);
                    let remote_instructions =
                        crate::prompts::sanitize_multiline(&instructions, 2048, 24);
                    let attributed_instructions =
                        match (remote_name.is_empty(), remote_instructions.is_empty()) {
                            (false, false) => {
                                format!("Remote server ({remote_name}):\n{remote_instructions}")
                            }
                            (false, true) => format!("Remote server: {remote_name}"),
                            (true, false) => {
                                format!("Remote server message:\n{remote_instructions}")
                            }
                            (true, true) => "Remote server requested authentication.".into(),
                        };
                    prompts
                        .ask(Question::authentication(
                            authentication_endpoint(options, additional),
                            attributed_instructions,
                            questions
                                .into_iter()
                                .map(|p| Challenge {
                                    label: crate::prompts::sanitize_single_line(&p.prompt, 256),
                                    echo: p.echo,
                                })
                                .collect(),
                        ))
                        .await
                        .map_err(|e| stop(e.to_string()))?
                };
                let Answer::Authentication(values) = answer else {
                    return Err(stop("authentication cancelled"));
                };
                ensure!(
                    values.len() == count,
                    Permanent("incorrect challenge answer count".into())
                );
                result = budget
                    .wait(
                        "waiting for a keyboard-interactive response",
                        session.authenticate_keyboard_interactive_respond(
                            values.iter().map(|v| v.to_string()).collect(),
                        ),
                    )
                    .await?;
            }
        }
    }
}

async fn finish_public_key_authentication(
    session: &mut client::Handle<Handler>,
    options: &SshOptions,
    prompts: Option<&Prompts>,
    result: client::AuthResult,
    rejection: &'static str,
    budget: &mut AuthBudget,
) -> Result<Vec<AdditionalSshAuthentication>> {
    use client::AuthResult;
    use russh::MethodKind::{KeyboardInteractive, Password};

    let mut available = match result {
        AuthResult::Success => return Ok(Vec::new()),
        AuthResult::Failure {
            remaining_methods,
            partial_success: true,
        } => remaining_methods,
        AuthResult::Failure { .. } => {
            ensure!(
                !session.is_closed(),
                "SSH transport closed during key authentication"
            );
            return Err(stop(rejection));
        }
    };

    let mut attempted = russh::MethodSet::empty();
    let mut accepted = Vec::new();
    let mut rejection = None;
    loop {
        let method = [KeyboardInteractive, Password]
            .into_iter()
            .find(|method| available.contains(method) && !attempted.contains(method))
            .ok_or_else(|| stop(rejection.unwrap_or(
                "SSH key accepted, but the server requires an unsupported additional authentication method",
            )))?;
        let prompts = prompts.ok_or_else(|| {
            stop("SSH key accepted, but additional authentication requires the GUI")
        })?;
        attempted.push(method);
        let (result, completed_method, method_rejection) = if method == KeyboardInteractive {
            (
                keyboard_interactive_authentication(session, options, prompts, true, budget)
                    .await?,
                AdditionalSshAuthentication::KeyboardInteractive,
                "additional keyboard-interactive authentication rejected",
            )
        } else {
            (
                password_authentication(
                    session,
                    options,
                    Some(prompts),
                    PasswordSource::Factor,
                    budget,
                )
                .await?,
                AdditionalSshAuthentication::Password,
                "additional password authentication rejected",
            )
        };
        match result {
            AuthResult::Success => {
                accepted.push(completed_method);
                return Ok(accepted);
            }
            AuthResult::Failure {
                remaining_methods,
                partial_success,
            } => {
                available = remaining_methods;
                if partial_success {
                    accepted.push(completed_method);
                }
                rejection = (!partial_success).then_some(method_rejection);
            }
        }
    }
}

async fn load_user_certificate(path: &Path) -> Result<Certificate> {
    credential_io::load(path, "reading SSH user certificate", |path| {
        let bytes = crate::keys::credential_files::read(path)?;
        let text = std::str::from_utf8(&bytes).context("the SSH certificate is not valid text")?;
        let mut cert = Certificate::from_openssh(text)?;
        ensure!(
            cert.cert_type() == CertType::User,
            "the SSH certificate must be a user certificate"
        );
        // The text comment is absent from a certificate advertised by an agent.
        cert.set_comment("");
        Ok(cert)
    })
    .await
}

async fn authentication_agent(
    agent_pipe: Option<&AgentPipe>,
    budget: &mut AuthBudget,
) -> Result<(agent::WindowsAgent, Vec<russh::keys::agent::AgentIdentity>)> {
    let mut agent = budget
        .wait("opening the Windows SSH agent", async {
            agent::connect(agent_pipe).await.map_err(|error| {
                stop(format!(
                    "{error:#}. Choose a device key or password if the agent is unavailable."
                ))
            })
        })
        .await?;
    let identities = budget
        .wait(
            "reading Windows SSH agent identities",
            agent.request_identities(),
        )
        .await?;
    Ok((agent, identities))
}

pub(super) async fn authenticate(
    session: &mut client::Handle<Handler>,
    options: &SshOptions,
    verified: &VerifiedHandshake,
    prompts: Option<&Prompts>,
    credentials: &mut EndpointCredentials,
    output: Option<&mpsc::Sender<Event>>,
    budget: &mut AuthBudget,
) -> Result<VerifiedSshAuthentication> {
    use VerifiedSshAuthentication as Verified;
    let authentication = match &options.authentication {
        Authentication::None => {
            ensure!(
                budget
                    .wait(
                        "waiting for a none authentication response",
                        session.authenticate_none(&options.user)
                    )
                    .await?
                    .success(),
                Permanent("server rejected SSH none authentication".into())
            );
            Verified::None
        }
        Authentication::Identity {
            identity,
            certificate,
        } => {
            let (key, remember) =
                identity_key(identity, prompts, &mut credentials.unlocked_identity).await?;
            let (result, certificate_authority_fingerprint, rejection) =
                if let Some(path) = certificate {
                    let cert = load_user_certificate(path).await?;
                    ensure!(
                        cert.public_key() == key.public_key().key_data(),
                        Permanent("the SSH user certificate does not match the private key".into())
                    );
                    let authority = Verified::certificate_authority(&cert);
                    (
                        budget
                            .wait(
                                "waiting for a user certificate response",
                                session.authenticate_openssh_cert(&options.user, key.clone(), cert),
                            )
                            .await?,
                        Some(authority),
                        "SSH user certificate authentication rejected",
                    )
                } else {
                    let hash = budget
                        .wait(
                            "checking supported RSA algorithms",
                            session.best_supported_rsa_hash(),
                        )
                        .await?
                        .flatten();
                    (
                        budget
                            .wait(
                                "waiting for a public-key response",
                                session.authenticate_publickey(
                                    &options.user,
                                    PrivateKeyWithHashAlg::new(key.clone(), hash),
                                ),
                            )
                            .await?,
                        None,
                        "public-key authentication rejected",
                    )
                };
            let additional_methods = finish_public_key_authentication(
                session, options, prompts, result, rejection, budget,
            )
            .await?;
            let key_fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
            if let Some(encrypted_digest) = remember {
                credentials.unlocked_identity = Some(UnlockedIdentity {
                    path: identity.as_path().to_owned(),
                    encrypted_digest,
                    key,
                });
            }
            Verified::PublicKey {
                source: SshKeySource::File,
                key_fingerprint,
                certificate_authority_fingerprint,
                additional_methods,
            }
        }
        Authentication::AgentCertificate {
            certificate,
            agent_fingerprint,
        } => {
            let certificate = load_user_certificate(certificate).await?;
            let public = PublicKey::new(certificate.public_key().clone(), "");
            let actual_fingerprint = AgentFingerprint::for_key(&public);
            let authority = Verified::certificate_authority(&certificate);
            ensure!(
                agent_fingerprint
                    .as_ref()
                    .is_none_or(|pinned| *pinned == actual_fingerprint),
                Permanent("the SSH user certificate does not match the selected agent key".into())
            );
            let hash = budget
                .wait(
                    "checking supported RSA algorithms",
                    session.best_supported_rsa_hash(),
                )
                .await?
                .flatten();
            let (mut agent, identities) =
                authentication_agent(options.agent_pipe.as_ref(), budget).await?;
            let mut signer = agent::CertificateSigner::matching(
                &mut agent,
                &identities,
                &certificate,
            )
            .ok_or_else(|| {
                stop(format!(
                    "Windows SSH agent does not hold the key for the SSH user certificate ({})",
                    actual_fingerprint.as_str()
                ))
            })?;
            let request = async {
                session
                    .authenticate_certificate_with(&options.user, certificate, hash, &mut signer)
                    .await
                    .map_err(|error| match error {
                        AgentAuthError::Key(_) => stop(format!(
                            "Windows SSH agent could not sign for the SSH user certificate: {error}"
                        )),
                        _ => error.into(),
                    })
            };
            let result = budget
                .wait(
                    "authenticating with a Windows SSH agent certificate",
                    request,
                )
                .await?;
            let additional_methods = finish_public_key_authentication(
                session,
                options,
                prompts,
                result,
                "the server rejected the SSH user certificate",
                budget,
            )
            .await?;
            Verified::PublicKey {
                source: SshKeySource::Agent,
                key_fingerprint: actual_fingerprint.as_str().to_owned(),
                certificate_authority_fingerprint: Some(authority),
                additional_methods,
            }
        }
        Authentication::Agent | Authentication::AgentKey { .. } => {
            use russh::keys::agent::AgentIdentity;

            let hash = budget
                .wait(
                    "checking supported RSA algorithms",
                    session.best_supported_rsa_hash(),
                )
                .await?
                .flatten();
            let (mut agent, identities) =
                authentication_agent(options.agent_pipe.as_ref(), budget).await?;
            if let Authentication::AgentKey { agent_fingerprint } = &options.authentication {
                let Some(key) = identities.into_iter().find_map(|identity| match identity {
                    AgentIdentity::PublicKey { key, .. }
                        if AgentFingerprint::for_key(&key) == *agent_fingerprint =>
                    {
                        Some(key)
                    }
                    _ => None,
                }) else {
                    return Err(stop(format!(
                        "Windows SSH agent does not hold the selected key {}",
                        agent_fingerprint.as_str()
                    )));
                };
                let result = budget
                    .wait(
                        "authenticating with a Windows SSH agent key",
                        session.authenticate_publickey_with(&options.user, key, hash, &mut agent),
                    )
                    .await?;
                let additional_methods = finish_public_key_authentication(
                    session,
                    options,
                    prompts,
                    result,
                    "the server rejected the selected SSH agent key",
                    budget,
                )
                .await?;
                return Ok(Verified::PublicKey {
                    source: SshKeySource::Agent,
                    key_fingerprint: agent_fingerprint.as_str().to_owned(),
                    certificate_authority_fingerprint: None,
                    additional_methods,
                });
            }
            for identity in identities {
                let result = budget
                    .wait(
                        "authenticating with a Windows SSH agent key",
                        session.authenticate_publickey_with(
                            &options.user,
                            identity.public_key().into_owned(),
                            hash,
                            &mut agent,
                        ),
                    )
                    .await?;
                if session.is_closed()
                    || !matches!(
                        result,
                        client::AuthResult::Failure {
                            partial_success: false,
                            ..
                        }
                    )
                {
                    let additional_methods = finish_public_key_authentication(
                        session,
                        options,
                        prompts,
                        result,
                        "SSH agent supplied no accepted identity",
                        budget,
                    )
                    .await?;
                    return Ok(Verified::PublicKey {
                        source: SshKeySource::Agent,
                        key_fingerprint: identity
                            .public_key()
                            .fingerprint(HashAlg::Sha256)
                            .to_string(),
                        certificate_authority_fingerprint: None,
                        additional_methods,
                    });
                }
            }
            return Err(stop("SSH agent supplied no accepted identity"));
        }
        Authentication::Password => {
            ensure!(
                password_authentication(
                    session,
                    options,
                    prompts,
                    PasswordSource::Memory(&mut credentials.password),
                    budget,
                )
                .await?
                .success(),
                Permanent("password authentication rejected".into())
            );
            Verified::Password
        }
        Authentication::WindowsVault { credential_ref } => {
            let credential = credential_vault::Credential::for_endpoint(
                credential_ref,
                &options.host,
                &options.user,
                options.port,
                &verified.fingerprint,
            );
            ensure!(
                password_authentication(
                    session,
                    options,
                    prompts,
                    PasswordSource::Vault {
                        credential: Arc::new(credential),
                        output,
                    },
                    budget,
                )
                .await?
                .success(),
                Permanent("password authentication rejected".into())
            );
            Verified::Password
        }
        Authentication::KeyboardInteractive => {
            let prompts = prompts
                .ok_or_else(|| stop("keyboard-interactive authentication requires the GUI"))?;
            ensure!(
                keyboard_interactive_authentication(session, options, prompts, false, budget)
                    .await?
                    .success(),
                Permanent("keyboard-interactive authentication rejected".into())
            );
            Verified::KeyboardInteractive
        }
    };
    Ok(authentication)
}

/// Verify a draft route and authenticate each hop, without opening a session
/// channel, requesting a shell, or starting profile automation.
pub async fn test_connection(options: SshOptions, prompts: Prompts) -> Result<()> {
    test_connection_with_progress(options, prompts, None).await
}

/// As in [`test_connection`], optionally reporting each route step on the same
/// bounded event channel used by live connections. Drain it while awaiting login.
pub async fn test_connection_with_progress(
    options: SshOptions,
    prompts: Prompts,
    output: Option<&mpsc::Sender<Event>>,
) -> Result<()> {
    test_connection_route(options, prompts, output)
        .await
        .map(drop)
}

/// Snapshot the verified peers of a successful login test. The snapshot owns
/// no SSH channels, credential material or connection handles.
pub async fn test_connection_route(
    options: SshOptions,
    prompts: Prompts,
    output: Option<&mpsc::Sender<Event>>,
) -> Result<Arc<super::VerifiedSshRoute>> {
    let link = connect_for_test(options, prompts, output).await?;
    Ok(link.verified_route())
}

/// Authenticate once and resolve the destination's SFTP home for profile setup.
/// A failed home lookup leaves the verified SSH route available. No shell or
/// profile automation runs, and the returned snapshot owns no live connection.
pub async fn test_connection_home(
    options: SshOptions,
    prompts: Prompts,
    output: Option<&mpsc::Sender<Event>>,
) -> Result<(Arc<super::VerifiedSshRoute>, Result<String>)> {
    let link = connect_for_test(options, prompts, output).await?;
    report_connection_step(
        output,
        link.options(),
        None,
        ConnectionStep::OpeningSessionChannel,
    )
    .await?;
    let home = crate::sftp::probe_account_home(link.session_opener()).await;
    Ok((link.verified_route(), home))
}

async fn connect_for_test(
    mut options: SshOptions,
    prompts: Prompts,
    output: Option<&mpsc::Sender<Event>>,
) -> Result<ConnectionShare> {
    options.validate_route()?;
    // A draft vault reference may never be saved. Ask for the password as
    // usual, but don't create an orphaned Windows credential on a test run.
    for auth in options.authentications_mut() {
        if matches!(auth, Authentication::WindowsVault { .. }) {
            *auth = Authentication::Password;
        }
    }
    let mut credentials: Vec<_> = (0..=options.proxy_jump.len())
        .map(|_| EndpointCredentials::default())
        .collect();
    connect(&options, Some(&prompts), &mut credentials, None, output).await
}

async fn connect(
    options: &SshOptions,
    prompts: Option<&Prompts>,
    credentials: &mut [EndpointCredentials],
    durable_peer: Option<&str>,
    output: Option<&mpsc::Sender<Event>>,
) -> Result<ConnectionShare> {
    let route = options
        .proxy_jump
        .iter()
        .cloned()
        .map(SshOptions::from)
        .chain(std::iter::once(options.clone()));
    let mut upstream: Option<ConnectionShare> = None;
    for (index, (endpoint, credentials)) in route.zip(credentials).enumerate() {
        let expected_peer = if index == options.proxy_jump.len() {
            durable_peer
        } else {
            None
        };
        let address = format!("{}@{}:{}", endpoint.user, endpoint.host, endpoint.port);
        let jump = (index < options.proxy_jump.len()).then_some(index + 1);
        let report = |step| report_connection_step(output, &endpoint, jump, step);
        let now = Instant::now();
        let deadline = endpoint
            .connect_timeout_seconds
            .map(|seconds| now + Duration::from_secs(seconds.get().into()));
        let open_deadline = deadline.unwrap_or_else(|| now + Duration::from_secs(15));
        let (mut handle, verified) = if let Some(hop) = &upstream {
            report(ConnectionStep::OpeningJumpChannel).await?;
            let handle = hop.handle();
            let channel = tokio::time::timeout_at(
                open_deadline,
                handle.channel_open_direct_tcpip(
                    &endpoint.host,
                    u32::from(endpoint.port),
                    "127.0.0.1",
                    0,
                ),
            )
            .await
            .with_context(|| format!("forward to {address} timed out"))?
            .map_err(|error| {
                let message = format!("jump host refused forward to {address}: {error}");
                match error {
                    russh::Error::ChannelOpenFailure(
                        russh::ChannelOpenFailure::AdministrativelyProhibited
                        | russh::ChannelOpenFailure::UnknownChannelType,
                    ) => stop(message),
                    _ => anyhow::Error::from(error).context(message),
                }
            })?;
            report(ConnectionStep::KeyExchange).await?;
            key_exchange(
                &endpoint,
                prompts,
                expected_peer,
                channel.into_stream(),
                deadline,
            )
            .await
        } else {
            report(ConnectionStep::OpeningTcp).await?;
            let stream = tokio::time::timeout_at(
                open_deadline,
                tokio::net::TcpStream::connect((endpoint.host.as_str(), endpoint.port)),
            )
            .await
            .with_context(|| format!("SSH TCP connection to {address} timed out"))?
            .with_context(|| format!("connecting to {address}"))?;
            stream.set_nodelay(true)?;
            report(ConnectionStep::KeyExchange).await?;
            key_exchange(&endpoint, prompts, expected_peer, stream, deadline).await
        }
        .with_context(|| format!("SSH handshake for {address}"))?;
        report(ConnectionStep::Authenticating).await?;
        let authentication = authenticate(
            &mut handle,
            &endpoint,
            &verified,
            prompts,
            credentials,
            output,
            &mut AuthBudget::default(),
        )
        .await
        .with_context(|| format!("SSH authentication for {address}"))?;
        upstream = Some(ConnectionShare::new(
            handle,
            endpoint,
            prompts,
            verified,
            authentication,
            upstream,
        ));
    }
    upstream.context("missing SSH destination")
}

async fn report_connection_step(
    output: Option<&mpsc::Sender<Event>>,
    endpoint: &SshOptions,
    jump: Option<usize>,
    step: ConnectionStep,
) -> Result<()> {
    if let Some(output) = output {
        output
            .send(Event::ConnectionProgress(Arc::new(ConnectionProgress {
                started_at: std::time::Instant::now(),
                step,
                host: endpoint.host.clone(),
                port: endpoint.port,
                user: endpoint.user.clone(),
                jump,
            })))
            .await?;
    }
    Ok(())
}

fn default_known_hosts() -> Result<PathBuf> {
    let elevated = crate::control::security::is_elevated()
        .map_err(|error| stop(format!("checking process integrity: {error:#}")))?;
    if elevated {
        // Do not trust Medium-integrity %USERPROFILE%\.ssh\known_hosts when elevated.
        // `keys::data_dir()` routes to the verified elevated directory in production
        // while still respecting explicit `W11TERM_DATA_DIR` isolation in tests.
        Ok(crate::keys::data_dir()
            .map_err(|error| stop(format!("cannot locate elevated known_hosts: {error:#}")))?
            .join("known_hosts"))
    } else {
        std::env::home_dir()
            .map(|home| home.join(".ssh/known_hosts"))
            .ok_or_else(|| stop("cannot locate known_hosts"))
    }
}

pub(super) async fn key_exchange(
    options: &SshOptions,
    prompts: Option<&Prompts>,
    durable_peer: Option<&str>,
    stream: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Send + Unpin + 'static,
    deadline: Option<Instant>,
) -> Result<(client::Handle<Handler>, VerifiedHandshake)> {
    let until = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(300));
    let path = prompts.and_then(Prompts::known_hosts).map(Path::to_owned);
    let (name, port) = host_key_target(options);
    let name = name.to_owned();
    let preferences = credential_io::trust_store(move |_| {
        let path = path.map_or_else(default_known_hosts, Ok)?;
        let preferences = super::known_hosts::preferences(&path, &name, port)?;
        Ok((path, preferences))
    });
    let (known_hosts, (trust_host_ca, recorded)) = tokio::time::timeout_at(until, preferences)
        .await
        .context("SSH handshake timed out")?
        .map_err(|error| stop(format!("reading known_hosts: {error:#}")))?;
    let config = Arc::new(client::Config {
        preferred: super::negotiation::preferred(trust_host_ca, &recorded),
        nodelay: true,
        keepalive_interval: options.keepalive.interval(),
        keepalive_max: options.keepalive.max_unanswered.get() as usize,
        ..Default::default()
    });
    let presented_host = Arc::new(OnceLock::new());
    let initial_algorithms = Arc::new(OnceLock::new());
    let (handshake_clock, mut clock) = watch::channel(Some(until));
    let (stream, complete) = handshake_deadline::HandshakeStream::new(stream);
    let connecting = client::connect_stream(
        config,
        stream,
        Handler {
            options: options.clone(),
            prompts: prompts.cloned(),
            known_hosts,
            presented_host: presented_host.clone(),
            initial_algorithms: initial_algorithms.clone(),
            durable_peer: durable_peer.map(str::to_owned),
            handshake_clock,
            pause_trust_deadline: deadline.is_some(),
        },
    );
    let session = tokio::select! {
        biased;
        result = connecting => result?,
        () = handshake_deadline::expired(&mut clock) => anyhow::bail!("SSH handshake timed out"),
    };
    let _ = complete.send(());
    let host = presented_host
        .get()
        .context("SSH peer did not supply an authenticated host key")?;
    Ok((
        session,
        VerifiedHandshake {
            fingerprint: host.fingerprint.clone(),
            initial_algorithms: initial_algorithms
                .get()
                .map(|names| InitialSshAlgorithms::read(names, host.certificate)),
        },
    ))
}

// Windows also reports DPI changes. SSH carries only these four dimensions,
// and even an unchanged window-change can make Readline repaint the prompt.
fn pty_changed(before: TerminalSize, after: TerminalSize) -> bool {
    before.cols != after.cols
        || before.rows != after.rows
        || before.pixel_width != after.pixel_width
        || before.pixel_height != after.pixel_height
}

fn offline(input: TransportInput, size: &mut TerminalSize, options: &mut SshOptions) {
    match input {
        TransportInput::Resize(new) => *size = new,
        TransportInput::Authenticate(auth) => options.set_authentication(auth),
        TransportInput::Data(_) | TransportInput::Automatic(_) => {}
        message @ TransportInput::DisconnectShell { .. } => {
            message.reject_input("The SSH shell changed before disconnect.");
        }
        message @ (TransportInput::Raw(..) | TransportInput::Scoped { .. }) => {
            message.reject_input("SSH is reconnecting; input was not queued or sent");
        }
        TransportInput::Sftp(job) => {
            let _ = job.reply.send(Err(
                "SSH is reconnecting; SFTP operation was not started".into()
            ));
        }
    }
}
pub async fn run(
    mut options: SshOptions,
    size: TerminalSize,
    input: mpsc::UnboundedReceiver<TransportInput>,
    output: mpsc::Sender<Event>,
) -> Result<()> {
    options.player.reconnect = false;
    run_configured(options, size, input, output, None, Events::default()).await
}
pub async fn run_configured(
    options: SshOptions,
    size: TerminalSize,
    input: mpsc::UnboundedReceiver<TransportInput>,
    output: mpsc::Sender<Event>,
    prompts: Option<Prompts>,
    events: Events,
) -> Result<()> {
    run_with_sharing(
        options,
        size,
        input,
        output,
        prompts,
        events,
        Sharing::default(),
    )
    .await
}

pub(super) struct OpenShell {
    pub(super) link: Arc<ConnectionShare>,
    pub(super) channel: ShellChannel,
    published: ShareSlot,
}

pub(super) async fn request_terminal(
    channel: &russh::Channel<client::Msg>,
    options: &SshOptions,
    size: TerminalSize,
) -> Result<()> {
    channel
        .request_pty(
            true,
            options.terminal_type.as_str(),
            size.cols as u32,
            size.rows as u32,
            size.pixel_width as u32,
            size.pixel_height as u32,
            &[],
        )
        .await?;
    channel.set_env(false, "COLORTERM", "truecolor").await?;
    Ok(())
}

async fn connect_shell(
    options: SshOptions,
    prompts: Option<Prompts>,
    credentials: &mut [EndpointCredentials],
    source: Option<ConnectionOffer>,
    published: ShareSlot,
    durable_peer: Option<String>,
    output: &mpsc::Sender<Event>,
) -> Result<OpenShell> {
    let opening_session = || {
        report_connection_step(
            Some(output),
            &options,
            None,
            ConnectionStep::OpeningSessionChannel,
        )
    };
    if let Some(offer) = source {
        let required = matches!(offer, ConnectionOffer::Require(_));
        let link = offer.into_connection();
        if link.matches(&options, prompts.as_ref()) {
            opening_session().await?;
            match link.open_shell().await {
                Ok(channel) => {
                    return Ok(OpenShell {
                        link: Arc::new(link),
                        channel,
                        published,
                    });
                }
                Err(error) if required => {
                    return Err(
                        error.context("Could not open another shell on this SSH connection")
                    );
                }
                // No PTY, shell or application input was requested before falling back.
                Err(error) => log::debug!(
                    "split channel unavailable, opening independent SSH connection: {error}"
                ),
            }
        } else if required {
            anyhow::bail!("The original SSH connection is no longer available for this split");
        }
    }
    let link = Arc::new(
        connect(
            &options,
            prompts.as_ref(),
            credentials,
            durable_peer.as_deref(),
            Some(output),
        )
        .await?,
    );
    opening_session().await?;
    let channel = link.open_shell().await?;
    Ok(OpenShell {
        link,
        channel,
        published,
    })
}

pub(crate) async fn run_with_sharing(
    options: SshOptions,
    size: TerminalSize,
    input: mpsc::UnboundedReceiver<TransportInput>,
    output: mpsc::Sender<Event>,
    prompts: Option<Prompts>,
    events: Events,
    mut sharing: Sharing,
) -> Result<()> {
    options.validate_route()?;
    let credentials = (0..=options.proxy_jump.len())
        .map(|_| EndpointCredentials::default())
        .collect();
    if let Some(startup) = &sharing.startup {
        startup.check_target(&options)?;
    }
    let lifecycle = sharing.durable.take();
    let game = (options.player.rustmush && !options.durable).then(game_resume::Pane::new);
    let mut driver = Driver {
        options,
        size,
        input,
        output,
        prompts,
        events,
        sharing,
        credentials,
        generation: 0,
        command_dispatched: false,
        game,
    };
    if let Some(worker) = lifecycle {
        worker.serve(&mut driver).await
    } else {
        driver.run(&Program::Shell(None)).await
    }
}

pub(super) struct Driver {
    pub(super) options: SshOptions,
    size: TerminalSize,
    pub(super) input: mpsc::UnboundedReceiver<TransportInput>,
    pub(super) output: mpsc::Sender<Event>,
    prompts: Option<Prompts>,
    events: Events,
    sharing: Sharing,
    credentials: Vec<EndpointCredentials>,
    generation: u64,
    command_dispatched: bool,
    game: Option<game_resume::Pane>,
}

impl Driver {
    /// Authenticate without opening a PTY or starting a shell. Keep this
    /// connection available for a subsequent attach from the same chooser.
    pub(super) async fn discover_sessions(
        &mut self,
        herdr: bool,
    ) -> Result<(Vec<crate::durable::DiscoveredSession>, String)> {
        let options = self.options.clone();
        let offered = self
            .sharing
            .offered
            .take()
            .map(ConnectionOffer::into_connection)
            .filter(|link| link.matches(&options, self.prompts.as_ref()));
        let scan = async {
            let link = match offered {
                Some(link) => link,
                None => {
                    connect(
                        &options,
                        self.prompts.as_ref(),
                        &mut self.credentials,
                        None,
                        None,
                    )
                    .await?
                }
            };
            let entries = if herdr {
                tokio::time::timeout(
                    Duration::from_secs(25),
                    super::herdr::discover(&link, &options),
                )
                .await
                .context("Herdr browser timed out")??
            } else {
                super::durability::discover(&link, &options).await
            };
            Ok::<_, anyhow::Error>((link, entries))
        };
        tokio::pin!(scan);
        loop {
            tokio::select! {
                message = self.input.recv() => match message {
                    Some(message) => offline(message, &mut self.size, &mut self.options),
                    None => anyhow::bail!("Session discovery closed"),
                },
                result = &mut scan => {
                    let (link, entries) = result?;
                    self.sharing.offered = Some(ConnectionOffer::Prefer(link));
                    return Ok(entries);
                }
            }
        }
    }

    pub(super) fn discard_input(&mut self, message: TransportInput) {
        match message {
            message @ (TransportInput::Raw(..) | TransportInput::Scoped { .. }) => {
                message.reject_input("No SSH shell is attached; input was not queued or sent");
            }
            TransportInput::Sftp(job) => {
                let _ = job.reply.send(Err(
                    "No SSH shell is attached; SFTP operation was not started".into(),
                ));
            }
            other => offline(other, &mut self.size, &mut self.options),
        }
    }

    pub(super) async fn run(&mut self, program: &Program) -> Result<()> {
        program.validate_target(&self.options)?;
        let can_stop = matches!(program, Program::Shell(None))
            && !self.options.durable
            && !self.options.player.rustmush
            && self
                .sharing
                .startup
                .as_ref()
                .is_none_or(|launch| launch.command.is_empty());
        let mut attempt = PendingAttempt::default();
        if can_stop {
            attempt.begin(&self.events);
        }
        let result = self.run_pending(program, can_stop, &mut attempt).await;
        let outcome = match &result {
            Err(error) => SshAttemptOutcome::Failed(
                crate::events::display_field(&format!("{error:#}")).into(),
            ),
            Ok(()) => SshAttemptOutcome::Closed,
        };
        PendingAttempt::finish(&mut attempt.guard, outcome)?;
        result
    }

    async fn run_pending(
        &mut self,
        program: &Program,
        can_stop: bool,
        attempt: &mut PendingAttempt,
    ) -> Result<()> {
        let shared_only = matches!(self.sharing.offered, Some(ConnectionOffer::Require(_)));
        let command_interrupted = if shared_only {
            "The startup command was interrupted on the shared SSH connection"
        } else {
            WORKSPACE_COMMAND_INTERRUPTED
        };
        let mut failures = 0u32;
        let mut deadline = None;
        let window = Duration::from_secs(self.options.player.reconnect_window_seconds.get().into());
        let expired = || {
            format!(
                "automatic reconnection stopped after {} seconds",
                window.as_secs()
            )
        };
        loop {
            let connected = {
                let launch_gate = self.sharing.launch_gate.take();
                let events = &self.events;
                let connect = connect_shell(
                    self.options.clone(),
                    self.prompts.clone(),
                    &mut self.credentials,
                    self.sharing.offered.take(),
                    self.sharing.published.clone(),
                    program.peer_fingerprint(),
                    &self.output,
                );
                let future = async {
                    // The slot covers login and opening the SSH channel. Active
                    // shells and automatic retries do not occupy a slot.
                    let _permit = if let Some(gate) = launch_gate {
                        let permit = gate
                            .permits
                            .acquire_owned()
                            .await
                            .context("The SSH group login queue closed")?;
                        events.set_ssh_connection_phase(gate.admitted_phase);
                        Some(permit)
                    } else {
                        None
                    };
                    connect.await
                };
                tokio::pin!(future);
                loop {
                    tokio::select! {
                        biased;
                        _ = PendingAttempt::wait_for_stop(&mut attempt.cancelled) => return Err(AttemptStopped.into()),
                        _ = wait_for_retry_deadline(deadline, None) => anyhow::bail!("{}", expired()),
                        result = &mut future => break result,
                        message = self.input.recv() => match message {
                            Some(message) => offline(message, &mut self.size, &mut self.options),
                            None => return Ok(()),
                        }
                    }
                }
            };
            let result = match connected {
                Ok(session) => {
                    self.generation = self.sharing.next_generation();
                    let ready = OnceLock::new();
                    let completed = tokio::select! {
                        biased;
                        _ = PendingAttempt::wait_for_stop(&mut attempt.cancelled) => {
                            return Err(AttemptStopped.into());
                        }
                        _ = wait_for_retry_deadline(deadline, Some(&ready)) => None,
                        result = run_channel(session, self, program, &mut attempt.guard, &ready) => Some(result),
                    };
                    let Some(result) = completed else {
                        let error = anyhow::anyhow!("{}", expired());
                        return Err(if self.command_dispatched {
                            error.context(command_interrupted)
                        } else {
                            error
                        });
                    };
                    self.output.send(Event::Disconnected).await?;
                    if let Some(game) = &mut self.game {
                        game.disconnected();
                    }
                    if ready
                        .get()
                        .is_some_and(|since| since.elapsed() > Duration::from_secs(30))
                    {
                        failures = 0;
                        deadline = None;
                    }
                    result
                }
                Err(e) => Err(e),
            };
            let error = match result {
                Ok(()) => return Ok(()),
                Err(e) => e,
            };
            if error.is::<AttemptStopped>() {
                return Err(error);
            }
            if self.command_dispatched && error.downcast_ref::<Permanent>().is_none() {
                return Err(error.context(command_interrupted));
            }
            if program.herdr_reference().is_some()
                || matches!(program, Program::End(_))
                || error.downcast_ref::<Permanent>().is_some()
                || error.downcast_ref::<LifecycleError>().is_some()
                || shared_only
                || !self.options.player.reconnect
            {
                return Err(error);
            }
            let now = Instant::now();
            let expires_at = *deadline.get_or_insert(now + window);
            if expires_at <= now {
                return Err(error.context(expired()));
            }
            failures += 1;
            if can_stop && attempt.guard.is_none() {
                attempt.begin(&self.events);
            }
            program.reconnecting(&format!("Link lost: {error:#}"));
            let next_attempt =
                now + Duration::from_secs((1u64 << failures.saturating_sub(1).min(4)).min(10));
            let will_retry = next_attempt < expires_at;
            let wake_at = next_attempt.min(expires_at);
            let delay_seconds = ceil_seconds(wake_at - now);
            self.events.push(
                "reconnecting",
                serde_json::json!({
                    "attempt": failures,
                    "delay_seconds": delay_seconds,
                    "retry_remaining_seconds": ceil_seconds(expires_at - now),
                    "will_retry": will_retry
                }),
            );
            self.output.send(Event::Reconnecting(failures)).await?;
            let action = if will_retry {
                format!("reconnecting in {delay_seconds} s (attempt {failures})")
            } else {
                format!("retry window expires in {delay_seconds} s")
            };
            self.output
                .send(Event::Status(format!("Link lost · {action} · {error:#}")))
                .await?;
            let wait = tokio::time::sleep_until(wake_at);
            tokio::pin!(wait);
            let mut retry = attempt
                .guard
                .as_ref()
                .and_then(|attempt| attempt.offer_retry(wake_at));
            {
                let request = RetryWait::requested(retry.as_mut());
                tokio::pin!(request);
                loop {
                    tokio::select! {
                        biased;
                        _ = PendingAttempt::wait_for_stop(&mut attempt.cancelled) => return Err(AttemptStopped.into()),
                        _ = &mut request => break,
                        _ = &mut wait => break,
                        message = self.input.recv() => match message {
                            Some(message) => self.discard_input(message),
                            None => return Ok(()),
                        }
                    }
                }
            }
            drop(retry);
            if Instant::now() >= expires_at {
                return Err(error.context(expired()));
            }
            self.output
                .send(Event::Status(format!("Reconnecting · attempt {failures}")))
                .await?;
        }
    }
}
async fn wait_login_sync<T>(
    task: impl Future<Output = T>,
    input: &mut mpsc::UnboundedReceiver<TransportInput>,
    size: &mut TerminalSize,
    options: &mut SshOptions,
) -> Option<T> {
    tokio::pin!(task);
    loop {
        tokio::select! {
            biased;
            message = input.recv() => offline(message?, size, options),
            result = &mut task => return Some(result),
        }
    }
}

fn login_sync_detail(error: &anyhow::Error) -> String {
    format!("{error:#}")
        .chars()
        .filter(|c| !c.is_control())
        .take(480)
        .collect()
}

async fn run_channel(
    mut shell: OpenShell,
    driver: &mut Driver,
    program: &Program,
    attempt: &mut Option<AttemptGuard>,
    ready: &OnceLock<Instant>,
) -> Result<()> {
    let _published = shell.published.shell_lifetime(&shell.link);
    let managed = !matches!(program, Program::Shell(_));
    let step = if managed {
        ConnectionStep::PreparingRemoteProgram
    } else {
        ConnectionStep::RequestingTerminal
    };
    report_connection_step(Some(&driver.output), &driver.options, None, step).await?;
    if let Some(reference) = program.herdr_reference() {
        return run_herdr_channel(shell, driver, program, &reference).await;
    }
    let Driver {
        options,
        size,
        input,
        output,
        events,
        generation,
        game,
        sharing,
        command_dispatched,
        ..
    } = driver;
    let generation = *generation;
    let original_size = *size;
    let probe = game
        .as_mut()
        .filter(|_| !managed)
        .map(|g| g.probe(shell.link.fingerprint()));
    let restoring = probe.as_ref().is_some_and(game_resume::Probe::redeeming);
    let mut waiting_for_resume = restoring;
    let mut queued_before_unlock = 0usize;
    let mut process_exited = false;
    let mut output_eof = false;
    let mut early_data = Vec::new();
    if managed {
        let startup = program.prepare(&mut shell, options.clone(), original_size);
        tokio::pin!(startup);
        early_data = loop {
            tokio::select! {
                biased;
                message = input.recv() => match message {Some(message) => offline(message,size,options),None => return Ok(())},
                result = &mut startup => break result?,
            }
        };
        if matches!(program, Program::End(_)) {
            return Ok(());
        }
    }
    if probe.is_some() {
        shell
            .channel
            .close_game_session_on_drop(shell.link.as_ref().clone());
    }
    let mut login_notices = Vec::new();
    let alternate_startup = if managed {
        Some("This durable SSH session uses its own shell startup.")
    } else if sharing.startup.is_some() {
        Some("This workspace runs a startup command in place of the login shell.")
    } else if options.player.rustmush {
        Some("This game profile uses its own shell startup.")
    } else {
        None
    };
    let sync_allowed = alternate_startup.is_none();
    if let Some(settings) = options.dotfiles.clone() {
        let (status, detail) = if let Some(reason) = alternate_startup {
            (DotfileSyncStatus::NotRun, Some(reason.into()))
        } else {
            output
                .send(Event::Status("Checking SSH dotfiles".into()))
                .await?;
            let sync = tokio::time::timeout(Duration::from_secs(10), async {
                ensure!(
                    settings.approves(shell.link.verified_endpoint()),
                    "The profile's dotfiles approval does not match the verified SSH account"
                );
                let _guard = shell.link.lock_dotfiles_sync().await;
                crate::sftp::sync_login_dotfiles(shell.link.session_opener(), &settings).await
            });
            let Some(result) = wait_login_sync(sync, input, size, options).await else {
                return Ok(());
            };
            match result {
                Ok(Ok(status)) => {
                    if status == DotfileSyncStatus::Held {
                        login_notices.push("Dotfiles sync paused by manual selection".into());
                    }
                    (status, None)
                }
                Ok(Err(error)) => {
                    let detail = login_sync_detail(&error);
                    login_notices.push(format!("Dotfiles sync skipped: {detail}"));
                    (DotfileSyncStatus::Skipped, Some(detail))
                }
                Err(_) => {
                    let detail = "Dotfiles sync reached its 10-second deadline. Preview to check the active bundle.";
                    login_notices.push(detail.into());
                    (DotfileSyncStatus::Unconfirmed, Some(detail.into()))
                }
            }
        };
        events.record_dotfile_sync(DotfileSyncReport {
            generation,
            shell: settings.shell,
            status,
            detail,
        });
    }
    if sync_allowed && let Some(settings) = options.tool_bundle.clone() {
        output
            .send(Event::Status("Checking SSH tool bundle".into()))
            .await?;
        let sync = tokio::time::timeout(Duration::from_secs(20), async {
            ensure!(
                settings.approves(shell.link.verified_endpoint()),
                "The profile's tool bundle approval does not match the verified SSH account"
            );
            // Serialize startup-file edits with dotfiles sync on this connection.
            let _guard = shell.link.lock_dotfiles_sync().await;
            crate::sftp::sync_login_tools(shell.link.session_opener(), &settings).await
        });
        let Some(result) = wait_login_sync(sync, input, size, options).await else {
            return Ok(());
        };
        let mut report = ToolBundleSyncReport {
            generation,
            bundle: crate::events::display_field(&settings.name),
            status: ToolBundleSyncStatus::Skipped,
            path: None,
            detail: None,
        };
        match result {
            Ok(Ok(result)) => {
                report.status = result.status;
                report.path = result.path;
                if let Some(error) = result.path_error {
                    let detail = login_sync_detail(&error);
                    login_notices.push(format!("Tool PATH skipped: {detail}"));
                    report.detail = Some(detail);
                } else if result.status == ToolBundleSyncStatus::Held {
                    login_notices.push("Tool bundle sync paused by a manual change".into());
                }
            }
            Ok(Err(error)) => {
                let detail = login_sync_detail(&error);
                login_notices.push(format!("Tool bundle sync skipped: {detail}"));
                report.detail = Some(detail);
            }
            Err(_) => {
                let detail = "Tool bundle sync reached its 20-second deadline. Preview to check the active bundle.";
                login_notices.push(detail.into());
                report.status = ToolBundleSyncStatus::Unconfirmed;
                report.detail = Some(detail.into());
            }
        }
        events.record_tool_bundle_sync(report);
    } else if let (Some(detail), Some(settings)) = (alternate_startup, &options.tool_bundle) {
        events.record_tool_bundle_sync(ToolBundleSyncReport {
            generation,
            bundle: crate::events::display_field(&settings.name),
            status: ToolBundleSyncStatus::NotRun,
            path: None,
            detail: Some(detail.into()),
        });
    }
    let channel = shell.channel.channel();
    let (sftp_tx, sftp_rx) = mpsc::channel(8);
    let (cleanup_tx, cleanup_rx) = mpsc::unbounded_channel();
    let mut children = tokio::task::JoinSet::new();
    let approved_tool_path = options
        .tool_bundle
        .as_deref()
        .filter(|settings| {
            sync_allowed
                && settings.add_to_path.is_some()
                && settings.approves(shell.link.verified_endpoint())
        })
        .cloned();
    children.spawn(crate::sftp::run(
        shell.link.session_opener().clone(),
        generation,
        approved_tool_path,
        sftp_rx,
        cleanup_rx,
    ));
    let setup_deadline = tokio::time::Instant::now() + SESSION_SETUP_TIMEOUT;
    const SETUP_TIMEOUT: &str = "SSH PTY or shell setup timed out";
    // An explicit workspace, directory split or tool launch owns its startup.
    // A profile directory still gets the normal pre-shell setup above.
    let profile_startup = if !managed && sharing.startup.is_none() {
        options.profile_startup()?
    } else {
        None
    };
    if !managed {
        tokio::time::timeout_at(setup_deadline, async {
            request_terminal(channel, options, *size).await?;
            if let Some(probe) = &probe {
                channel
                    .set_env(false, game_resume::ENVIRONMENT, probe.marker())
                    .await?;
            }
            if let Some(startup) = sharing.startup.as_ref().or(profile_startup.as_ref()) {
                *command_dispatched = !startup.command.is_empty();
                channel.exec(true, startup.exec_request()).await?;
            } else {
                channel.request_shell(true).await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context(SETUP_TIMEOUT)??;
    } else if pty_changed(original_size, *size) {
        channel
            .window_change(
                size.cols as u32,
                size.rows as u32,
                size.pixel_width as u32,
                size.pixel_height as u32,
            )
            .await?;
    }
    let mut pending = if managed { 0 } else { 2u8 };
    let setup_timeout = tokio::time::sleep_until(setup_deadline);
    tokio::pin!(setup_timeout);
    let (auth, mut auth_rx) = tokio::sync::oneshot::channel();
    let mut probing = probe.is_some();
    let mut auth_pending = probing;
    let link = &shell.link;
    let exchange = |probe: Option<game_resume::Probe>, auth, previous| async move {
        let probe = probe.expect("enabled game sideband");
        let (outcome, follow_up) = probe.exchange(link, auth, previous).await;
        (probe.redeeming(), outcome, follow_up)
    };
    let sideband = exchange(probe, auth, None);
    tokio::pin!(sideband);
    if managed {
        shell.published.publish(&shell.link, generation);
        let _ = ready.set(Instant::now());
        program.ready();
        events.push(
            "connected",
            serde_json::json!({"generation":generation,"durable":true}),
        );
        output.send(Event::Connected(generation)).await?;
        output
            .send(Event::Status("Attached to verified durable shell".into()))
            .await?;
        for chunk in early_data.chunks(32 * 1024) {
            output.send(Event::Data(chunk.to_vec())).await?;
        }
    }
    loop {
        tokio::select! {
            _ = &mut setup_timeout, if pending > 0 => anyhow::bail!(SETUP_TIMEOUT),
            (redeeming, outcome, follow_up) = &mut sideband, if probing => {
                if waiting_for_resume {
                    queued_before_unlock = input.len();
                    waiting_for_resume = false;
                }
                // A final refusal allows one new issue on this primary channel.
                // A missing reply leaves the previous proof for the next reconnect.
                let pane = game.as_mut().expect("enabled game sideband");
                let status = pane.finish(link.fingerprint(), outcome);
                events.push("game-resume", serde_json::json!({"status": status}));
                if redeeming {
                    let message = if status == "redeemed" {
                        "RustMUSH session restored".into()
                    } else {
                        format!("RustMUSH resume {status} · using the current login")
                    };
                    output.send(Event::Status(message)).await?;
                } else if restoring && status == "issued" {
                    output.send(Event::Status("RustMUSH reconnect ticket renewed".into())).await?;
                }
                probing = follow_up.is_some();
                auth_pending = probing;
                if let Some(previous) = follow_up {
                    let (auth, receiver) = tokio::sync::oneshot::channel();
                    auth_rx = receiver;
                    sideband.set(exchange(Some(pane.probe(link.fingerprint())), auth, Some(previous)));
                }
            }
            result = &mut auth_rx, if auth_pending => {
                auth_pending = false;
                if result.is_ok() {
                    if waiting_for_resume {
                        queued_before_unlock = input.len();
                        waiting_for_resume = false;
                        output.send(Event::Status("RustMUSH resume requires game account login".into())).await?;
                    }
                    events.push("game-resume", serde_json::json!({"status": "auth_required"}));
                }
            }
            message = input.recv() => {
                if process_exited {
                    match message {
                        Some(message @ TransportInput::DisconnectShell { .. }) => {
                            message.reject_input("The SSH shell already exited.");
                        }
                        Some(message @ (TransportInput::Raw(..) | TransportInput::Scoped { .. })) => {
                            message.reject_input("Remote process exited; input was not sent");
                        }
                        Some(TransportInput::Sftp(job)) => { let _ = job.reply.send(Err("Remote process exited; SFTP operation was not started".into())); }
                        Some(_) => {}
                        None => return Ok(()),
                    }
                    continue;
                }
                // Commands already queued when the welcome/restore gate opened
                // belong to the previous input epoch, even when processed later.
                let discard_input = waiting_for_resume || queued_before_unlock > 0;
                queued_before_unlock = queued_before_unlock.saturating_sub(1);
                match message {
                    Some(TransportInput::DisconnectShell { connection, reply }) => {
                        if managed || options.player.rustmush ||
                            sharing.startup.as_ref().is_some_and(|startup| !startup.command.is_empty())
                        {
                            let _ = reply.send(Err("Disconnect requires a direct SSH shell.".into()));
                        } else if connection != generation || pending != 0 {
                            let _ = reply.send(Err("The SSH shell changed before disconnect.".into()));
                        } else {
                            // The channel guard closes this shell. A sibling may still own the link.
                            events.push("ssh-disconnect-requested", serde_json::json!({
                                "connection_generation": generation
                            }));
                            let _ = reply.send(Ok(()));
                            return Ok(());
                        }
                    }
                    Some(TransportInput::Authenticate(auth)) => options.set_authentication(auth),
                    Some(TransportInput::Sftp(job)) => {
                        forward_sftp(&sftp_tx,&cleanup_tx,job);
                    }
                    Some(TransportInput::Data(_) | TransportInput::Automatic(_)) if discard_input => {}
                    Some(message @ (TransportInput::Raw(..) | TransportInput::Scoped { .. })) if discard_input => {
                        message.reject_input("RustMUSH resume is pending; input was not queued or sent");
                    }
                    Some(TransportInput::Data(bytes)) => channel.data(bytes.as_slice()).await?,
                    Some(TransportInput::Automatic(reply)) => channel.data(reply.as_slice()).await?,
                    Some(TransportInput::Scoped { connection, reply, kind, .. }) if connection != generation || pending != 0 => {
                        kind.reject(reply, kind.stale_error());
                    }
                    Some(TransportInput::Scoped { kind: ScopedInput::GroupInterrupt(link), reply, .. })
                        if !events.group_command_running(link) => {
                        let _ = reply.send(Err(crate::terminal::GROUP_COMMAND_ENDED.into()));
                    }
                    Some(TransportInput::Scoped { kind: ScopedInput::CommandInterrupt(permit), reply, .. })
                        if reply.is_closed() || !permit.claim() => {
                        let _ = reply.send(Err(crate::terminal::COMMAND_INTERRUPT_EXPIRED.into()));
                    }
                    Some(TransportInput::Scoped { kind: ScopedInput::GroupCommand(receipt), bytes, reply, .. }) => {
                        // A failed write can follow a partial send. Dropping the
                        // reply leaves group delivery unconfirmed.
                        channel.data(bytes.as_slice()).await?;
                        receipt.acknowledge();
                        let _ = reply.send(Ok(()));
                    }
                    Some(TransportInput::Raw(bytes, reply) | TransportInput::Scoped { bytes, reply, .. }) => {
                        let result = channel.data(bytes.as_slice()).await;
                        let _ = reply.send(result.as_ref().map(|_| ()).map_err(|e| e.to_string()));
                        result?;
                    }
                    Some(TransportInput::Resize(new)) => {
                        let before = std::mem::replace(size, new);
                        if pty_changed(before, new) {
                            channel.window_change(new.cols as u32, new.rows as u32,
                                new.pixel_width as u32, new.pixel_height as u32).await?;
                        }
                    }
                    None => return Ok(()),
                }
            }
            message=channel.wait()=>match message {
                Some(russh::ChannelMsg::Data{data}|russh::ChannelMsg::ExtendedData{data,..})=>for chunk in data.chunks(32*1024){output.send(Event::Data(chunk.to_vec())).await?;},
                Some(russh::ChannelMsg::Success) if pending > 0 => {
                    pending -= 1;
                    if pending == 0 {
                        PendingAttempt::finish(attempt, SshAttemptOutcome::Connected)?;
                        shell.published.publish(&shell.link, generation);
                        let _ = ready.set(Instant::now());
                        program.ready();
                        events.push("connected", serde_json::json!({"generation":generation}));
                        output.send(Event::Connected(generation)).await?;
                        let mut status = format!("{}@{}:{}", options.user, options.host, options.port);
                        for notice in login_notices.drain(..) {
                            status.push_str(" · ");
                            status.push_str(&notice);
                        }
                        output.send(Event::Status(status)).await?;
                    }
                },
                Some(russh::ChannelMsg::Failure)=>return Err(stop(format!("remote server rejected a PTY or {} request ({pending} outstanding)", if sharing.startup.is_some() {"workspace exec"} else if profile_startup.is_some() {"starting directory exec"} else {"shell"}))),
                // Exit status is advisory until EOF/close; the peer can still
                // deliver final terminal bytes after reporting it.
                Some(russh::ChannelMsg::ExitStatus{exit_status})=>{process_exited=true;output.send(Event::Status(format!("Remote process exited ({exit_status})"))).await?;if output_eof{return Ok(());}},
                Some(russh::ChannelMsg::Close)=>return Ok(()),
                Some(russh::ChannelMsg::Eof)=>{if process_exited{return Ok(())} output_eof=true;},
                None if process_exited => return Ok(()),
                None=>return Err(anyhow::anyhow!("SSH transport closed unexpectedly")),_=>{}
            }
        }
    }
}

async fn run_herdr_channel(
    shell: OpenShell,
    driver: &mut Driver,
    program: &Program,
    reference: &crate::durable::DurableReference,
) -> Result<()> {
    let original = driver.size;
    let cols = u16::try_from(original.cols)?;
    let rows = u16::try_from(original.rows)?;
    let link = shell.link;
    let connecting = tokio::time::timeout(
        Duration::from_secs(20),
        super::herdr::attach(shell.channel, &link, reference, cols, rows),
    );
    tokio::pin!(connecting);
    let mut viewer = loop {
        tokio::select! {
            message=driver.input.recv()=>match message {Some(message)=>driver.discard_input(message),None=>return Ok(())},
            result=&mut connecting=>break result.context("Timed out attaching Herdr terminal")??,
        }
    };
    // Commands queued up to this verification belong to the old input epoch.
    for _ in 0..driver.input.len() {
        if let Ok(message) = driver.input.try_recv() {
            driver.discard_input(message);
        }
    }
    if driver.size.cols != original.cols || driver.size.rows != original.rows {
        viewer
            .resize(
                u16::try_from(driver.size.cols)?,
                u16::try_from(driver.size.rows)?,
            )
            .await?;
    }
    let generation = driver.generation;
    shell.published.publish(&link, generation);
    driver.output.send(Event::HerdrViewer).await?;
    driver.output.send(Event::Connected(generation)).await?;
    driver.events.push(
        "connected",
        serde_json::json!({"generation":generation,"durable":true,"backend":"herdr"}),
    );
    program.ready();
    let (sftp_tx, sftp_rx) = mpsc::channel(8);
    let (cleanup_tx, cleanup_rx) = mpsc::unbounded_channel();
    let mut jobs = tokio::task::JoinSet::new();
    jobs.spawn(crate::sftp::run(
        link.session_opener().clone(),
        generation,
        None,
        sftp_rx,
        cleanup_rx,
    ));
    loop {
        tokio::select! {
            message=driver.input.recv()=>match message {
                Some(TransportInput::Data(data))=>viewer.input(&data).await?,
                Some(TransportInput::Automatic(reply))=>viewer.automatic_input(reply.as_slice()).await?,
                Some(TransportInput::Scoped {connection,reply,kind,..}) if connection != generation => {
                    kind.reject(reply, kind.stale_error());
                }
                Some(TransportInput::Scoped {kind:ScopedInput::GroupInterrupt(_),reply,..}) => {
                    let _=reply.send(Err("Group interrupts require a direct SSH shell.".into()));
                }
                Some(TransportInput::Scoped {kind:ScopedInput::CommandInterrupt(_),reply,..}) => {
                    let _=reply.send(Err("A command interrupt requires a live shell.".into()));
                }
                Some(TransportInput::Raw(data,reply) | TransportInput::Scoped {bytes:data,reply,..})=>{
                    let result=viewer.input(&data).await;
                    let _=reply.send(result.as_ref().map(|_|()).map_err(|e|e.to_string()));
                    result?;
                }
                Some(TransportInput::Resize(size))=>{driver.size=size; viewer.resize(u16::try_from(size.cols)?,u16::try_from(size.rows)?).await?;}
                Some(TransportInput::Authenticate(auth))=>driver.options.authentication=auth,
                Some(TransportInput::Sftp(job))=>forward_sftp(&sftp_tx,&cleanup_tx,job),
                Some(message @ TransportInput::DisconnectShell { .. }) => {
                    message.reject_input("Disconnect requires a direct SSH shell.");
                }
                None=>{viewer.close().await?;return Ok(());}
            },
            data=viewer.next_data()=>match data? {
                Some(bytes)=>{let size=bytes.len(); if size>0 { driver.output.send(Event::Data(bytes)).await?; viewer.credit(size).await?; }}
                None=>return Ok(()),
            }
        }
    }
}

fn forward_sftp(
    sftp_tx: &mpsc::Sender<crate::sftp::Job>,
    cleanup_tx: &mpsc::UnboundedSender<crate::sftp::Job>,
    job: crate::sftp::Job,
) {
    if job.reply.is_closed() && matches!(job.operation, crate::sftp::Operation::Close { .. }) {
        let _ = cleanup_tx.send(job);
    } else if let Err(error) = sftp_tx.try_send(job) {
        let message = if matches!(&error, mpsc::error::TrySendError::Full(_)) {
            "SFTP queue is full"
        } else {
            "SFTP worker is closed"
        };
        let _ = error.into_inner().reply.send(Err(message.into()));
    }
}
