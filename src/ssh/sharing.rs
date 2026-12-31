//! A pane can explicitly lend an authenticated connection to a new shell
//! channel. No global host cache or saved authentication answers are involved.
use super::{
    Handler, InitialSshAlgorithms, SESSION_SETUP_TIMEOUT, VerifiedSshAuthentication,
    negotiation::VerifiedHandshake,
};
use crate::{events::SshConnectionPhase, options::SshOptions, prompts::Prompts};
use anyhow::{Context, Result};
use russh::{Channel, client};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::{collections::BTreeSet, path::PathBuf};
use tokio::{
    runtime,
    sync::{Semaphore, oneshot, watch},
};

// A socket and its russh driver must outlive whichever terminal opened it.
// Terminal parsing and presentation continue on each pane's own worker.
pub(crate) static NETWORK: LazyLock<runtime::Runtime> = LazyLock::new(|| {
    runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("w11term-ssh")
        .enable_all()
        .build()
        .expect("creating SSH network runtime")
});

const MAX_PENDING_SESSION_OPENS: usize = 8;

#[derive(Clone)]
pub(crate) struct SessionOpener {
    handle: Arc<client::Handle<Handler>>,
    runtime: runtime::Handle,
    pending: Arc<Semaphore>,
}

impl SessionOpener {
    pub(crate) async fn open(&self) -> Result<ShellChannel> {
        let permit = self
            .pending
            .clone()
            .acquire_owned()
            .await
            .context("SSH transport is closing")?;
        let handle = self.handle.clone();
        let (send, receive) = oneshot::channel();
        self.runtime.spawn(async move {
            let _permit = permit;
            if send.is_closed() {
                return;
            }
            // Keep waiting after dispatch so a late confirmation produces an
            // owning guard. Dropping an undelivered guard sends SSH CLOSE.
            let result = handle
                .channel_open_session()
                .await
                .map(|channel| ShellChannel {
                    channel: Some(channel),
                    game_connection: None,
                });
            let _ = send.send(result);
        });
        Ok(receive.await.context("SSH channel opener stopped")??)
    }
}

struct Link {
    // A forwarded connection owns its authenticated upstream transport.
    upstream: Option<ConnectionShare>,
    session_opener: SessionOpener,
    verified: VerifiedHandshake,
    authentication: VerifiedSshAuthentication,
    verified_route: OnceLock<Arc<VerifiedSshRoute>>,
    transport: watch::Sender<Arc<SshTransport>>,
    options: SshOptions,
    known_hosts: Option<PathBuf>,
    forward_channels: Arc<Semaphore>,
    dotfiles_sync: tokio::sync::Mutex<()>,
    diagnostic: tokio::sync::Mutex<()>,
    health: tokio::sync::Mutex<()>,
    tui_probe: tokio::sync::Mutex<Option<tokio::time::Instant>>,
    health_recording: tokio::sync::Mutex<()>,
    capture_jobs: super::triage::capture_job::ActiveJobs,
}

impl Drop for Link {
    fn drop(&mut self) {
        let opener = &self.session_opener;
        opener.pending.close();
        let handle = opener.handle.clone();
        opener.runtime.spawn(async move {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "Last pane closed", "en")
                .await;
        });
    }
}

#[derive(Clone)]
pub struct ConnectionShare(Arc<Link>);

static NEXT_TRANSPORT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct SshTransport {
    pub id: u64,
    pub pane_ids: BTreeSet<u64>,
}

pub(crate) type TransportWatch = watch::Receiver<Arc<SshTransport>>;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct VerifiedSshPeer {
    pub host: String,
    pub user: String,
    pub port: u16,
    pub key_fingerprint: String,
    pub authentication: VerifiedSshAuthentication,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_key_alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initial_algorithms: Option<InitialSshAlgorithms>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct VerifiedSshRoute {
    pub destination: VerifiedSshPeer,
    pub jump_hosts: Vec<VerifiedSshPeer>,
}

impl ConnectionShare {
    pub(super) fn new(
        handle: client::Handle<Handler>,
        options: SshOptions,
        prompts: Option<&Prompts>,
        verified: VerifiedHandshake,
        authentication: VerifiedSshAuthentication,
        upstream: Option<ConnectionShare>,
    ) -> Self {
        Self(Arc::new(Link {
            session_opener: SessionOpener {
                handle: Arc::new(handle),
                runtime: runtime::Handle::current(),
                pending: Arc::new(Semaphore::new(MAX_PENDING_SESSION_OPENS)),
            },
            verified,
            authentication,
            verified_route: OnceLock::new(),
            transport: watch::Sender::new(Arc::new(SshTransport {
                id: NEXT_TRANSPORT_ID.fetch_add(1, Ordering::SeqCst),
                pane_ids: BTreeSet::new(),
            })),
            upstream,
            options,
            known_hosts: prompts.and_then(Prompts::known_hosts).map(PathBuf::from),
            forward_channels: Arc::new(Semaphore::new(super::local_forward::MAX_CHANNELS_PER_LINK)),
            dotfiles_sync: tokio::sync::Mutex::new(()),
            diagnostic: tokio::sync::Mutex::new(()),
            health: tokio::sync::Mutex::new(()),
            tui_probe: Default::default(),
            health_recording: tokio::sync::Mutex::new(()),
            capture_jobs: Default::default(),
        }))
    }
    pub fn matches(&self, options: &SshOptions, prompts: Option<&Prompts>) -> bool {
        let connected = &self.0.options;
        !self.0.session_opener.handle.is_closed()
            && !connected.player.rustmush
            && !options.player.rustmush
            && connected.host == options.host
            && connected.port == options.port
            && connected.user == options.user
            && connected.keepalive == options.keepalive
            && connected.authentication == options.authentication
            && connected.agent_pipe == options.agent_pipe
            && connected.host_key == options.host_key
            && connected.host_key_alias == options.host_key_alias
            && connected.proxy_jump == options.proxy_jump
            && self.0.known_hosts.as_deref() == prompts.and_then(Prompts::known_hosts)
    }
    pub(super) fn handle(&self) -> Arc<client::Handle<Handler>> {
        self.session_opener().handle.clone()
    }
    pub(crate) fn session_opener(&self) -> &SessionOpener {
        &self.0.session_opener
    }
    pub(super) fn forward_channels(&self) -> &Arc<Semaphore> {
        &self.0.forward_channels
    }
    pub(super) fn fingerprint(&self) -> &str {
        &self.0.verified.fingerprint
    }
    pub(super) async fn lock_dotfiles_sync(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.dotfiles_sync.lock().await
    }
    pub(super) fn try_lock_diagnostic(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.0
            .diagnostic
            .try_lock()
            .context("A performance diagnostic is already running on this SSH transport")
    }

    pub(super) async fn lock_health(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.0.health.lock().await
    }

    pub(super) fn tui_probe(&self) -> &tokio::sync::Mutex<Option<tokio::time::Instant>> {
        &self.0.tui_probe
    }

    pub(super) fn try_lock_health_recording(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.0
            .health_recording
            .try_lock()
            .context("SSH Health is already recording on this SSH transport")
    }

    pub(super) fn capture_jobs(&self) -> &super::triage::capture_job::ActiveJobs {
        &self.0.capture_jobs
    }
    pub fn options(&self) -> &SshOptions {
        &self.0.options
    }
    /// Returns the host, user, port, and host-key fingerprint of this authenticated transport.
    pub fn verified_endpoint(&self) -> (&str, &str, u16, &str) {
        let options = &self.0.options;
        (
            &options.host,
            &options.user,
            options.port,
            self.fingerprint(),
        )
    }
    pub(super) fn verified_route(&self) -> Arc<VerifiedSshRoute> {
        self.0
            .verified_route
            .get_or_init(|| {
                let mut jump_hosts: Vec<_> =
                    std::iter::successors(self.0.upstream.as_ref(), |link| {
                        link.0.upstream.as_ref()
                    })
                    .map(Self::verified_peer)
                    .collect();
                jump_hosts.reverse();
                Arc::new(VerifiedSshRoute {
                    destination: self.verified_peer(),
                    jump_hosts,
                })
            })
            .clone()
    }
    /// Process-local ID shared by all shells on this authenticated SSH transport.
    pub fn transport_id(&self) -> u64 {
        self.0.transport.borrow().id
    }
    /// Observe the shells on this authenticated connection without keeping it open.
    pub fn transport_changes(&self) -> watch::Receiver<Arc<SshTransport>> {
        self.0.transport.subscribe()
    }
    /// The authenticated route and process-local transport ID for a saved forward.
    pub fn forwarding_identity(&self) -> (Arc<VerifiedSshRoute>, u64) {
        (self.verified_route(), self.transport_id())
    }

    /// Includes connections that authenticated just before an explicit forward stop.
    pub fn last_authenticated_transport_id() -> u64 {
        NEXT_TRANSPORT_ID.load(Ordering::SeqCst) - 1
    }
    fn register_pane(&self, pane: u64) {
        self.0
            .transport
            .send_if_modified(|transport| Arc::make_mut(transport).pane_ids.insert(pane));
    }
    fn unregister_pane(&self, pane: u64) {
        self.0
            .transport
            .send_if_modified(|transport| Arc::make_mut(transport).pane_ids.remove(&pane));
    }
    fn verified_peer(&self) -> VerifiedSshPeer {
        let (host, user, port, key_fingerprint) = self.verified_endpoint();
        VerifiedSshPeer {
            host: host.into(),
            user: user.into(),
            port,
            key_fingerprint: key_fingerprint.into(),
            authentication: self.0.authentication.clone(),
            host_key_alias: self.0.options.host_key_alias.clone(),
            initial_algorithms: self.0.verified.initial_algorithms.clone(),
        }
    }
    pub(super) async fn open_session(&self) -> Result<ShellChannel> {
        self.session_opener().open().await
    }
    pub(super) async fn open_shell(&self) -> Result<ShellChannel> {
        tokio::time::timeout(SESSION_SETUP_TIMEOUT, self.open_session())
            .await
            .context("SSH session channel open timed out")?
    }
}

pub(crate) struct ShellChannel {
    channel: Option<Channel<client::Msg>>,
    game_connection: Option<ConnectionShare>,
}

impl ShellChannel {
    pub(crate) fn into_stream(mut self) -> russh::ChannelStream<client::Msg> {
        self.channel.take().unwrap().into_stream()
    }
    pub(crate) fn channel(&mut self) -> &mut Channel<client::Msg> {
        self.channel.as_mut().unwrap()
    }
    pub(super) fn close_game_session_on_drop(&mut self, link: ConnectionShare) {
        self.game_connection = Some(link);
    }
    /// Queue CLOSE in order with the caller's next channel open. If the send
    /// is cancelled, the usual drop guard still releases the channel.
    pub(super) async fn close(mut self) {
        if self.channel().close().await.is_ok() {
            self.channel.take();
        }
    }
}

impl Drop for ShellChannel {
    fn drop(&mut self) {
        if let Some(mut channel) = self.channel.take() {
            if let Some(link) = self.game_connection.take() {
                // An explicit pane close revokes its game lease. Hold the
                // transport until EOF/CLOSE have been queued before DISCONNECT.
                let runtime = link.session_opener().runtime.clone();
                runtime.spawn(async move {
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), async {
                        let _ = channel.eof().await;
                        let _ = channel.close().await;
                        while let Some(message) = channel.wait().await {
                            if matches!(message, russh::ChannelMsg::Close) {
                                break;
                            }
                        }
                    })
                    .await;
                    drop(link);
                });
                return;
            }
            // ChannelStream supplies russh's asynchronous CLOSE guard. Pane
            // transports run on the shared runtime even during tab teardown.
            drop(channel.into_stream());
        }
    }
}

#[derive(Default)]
struct Publication {
    generation: u64,
    current: Weak<ConnectionShare>,
}

#[derive(Clone)]
pub(crate) struct ShareSlot {
    pane_id: Option<u64>,
    publication: Arc<Mutex<Publication>>,
    changed: watch::Sender<()>,
    pub(super) forward_listeners: Arc<Semaphore>,
}

impl Default for ShareSlot {
    fn default() -> Self {
        Self {
            pane_id: None,
            publication: Default::default(),
            changed: Default::default(),
            forward_listeners: Arc::new(Semaphore::new(
                super::local_forward::MAX_LISTENERS_PER_PANE,
            )),
        }
    }
}

pub(super) struct PublishedShell {
    slot: ShareSlot,
    link: Weak<ConnectionShare>,
}

impl Drop for PublishedShell {
    fn drop(&mut self) {
        let mut state = self.slot.publication.lock().unwrap();
        if state.current.ptr_eq(&self.link) {
            if let (Some(pane), Some(link)) = (self.slot.pane_id, self.link.upgrade()) {
                link.unregister_pane(pane);
            }
            state.current = Weak::new();
            self.slot.changed.send_replace(());
        }
    }
}

impl ShareSlot {
    pub(crate) fn for_pane(pane_id: u64) -> Self {
        Self {
            pane_id: Some(pane_id),
            ..Self::default()
        }
    }
    /// Sample the published shell and subscribe under the publication lock: the
    /// next notification retires this authority, even if a sibling retains the transport.
    pub(super) fn forward_lease(
        &self,
        generation: u64,
    ) -> Option<(ConnectionShare, watch::Receiver<()>)> {
        let state = self.publication.lock().unwrap();
        let link = state.current.upgrade()?;
        (state.generation == generation && !link.session_opener().handle.is_closed())
            .then(|| ((*link).clone(), self.changed.subscribe()))
    }
    pub(crate) fn current(&self) -> Option<ConnectionShare> {
        self.generation().map(|(_, link)| link)
    }
    pub(crate) fn generation(&self) -> Option<(u64, ConnectionShare)> {
        let state = self.publication.lock().unwrap();
        state
            .current
            .upgrade()
            .filter(|share| !share.session_opener().handle.is_closed())
            .map(|share| (state.generation, (*share).clone()))
    }
    pub(crate) fn connection_at(&self, generation: u64) -> Option<ConnectionShare> {
        let (current, link) = self.generation()?;
        (current == generation).then_some(link)
    }
    pub(crate) fn inspect_transport(
        &self,
        generation: u64,
    ) -> Option<(Arc<VerifiedSshRoute>, Arc<SshTransport>, TransportWatch)> {
        let (link, snapshot, watch) = {
            let state = self.publication.lock().unwrap();
            let link = state.current.upgrade()?;
            if state.generation != generation || link.session_opener().handle.is_closed() {
                return None;
            }
            // Read membership before releasing this pane's publication. A
            // concurrent disconnect cannot remove it from this observation.
            let mut watch = link.transport_changes();
            let snapshot = watch.borrow_and_update().clone();
            (link, snapshot, watch)
        };
        Some((link.verified_route(), snapshot, watch))
    }
    pub(crate) fn subscribe(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }
    pub(super) fn shell_lifetime(&self, link: &Arc<ConnectionShare>) -> PublishedShell {
        PublishedShell {
            slot: self.clone(),
            link: Arc::downgrade(link),
        }
    }
    pub(super) fn publish(&self, local: &Arc<ConnectionShare>, generation: u64) {
        // Each pane owns its own outer Arc. Its offer expires on disconnect
        // even when other panes continue to use the underlying Link.
        let mut state = self.publication.lock().unwrap();
        if let Some(pane) = self.pane_id {
            if let Some(previous) = state.current.upgrade()
                && !Arc::ptr_eq(&previous.0, &local.0)
            {
                previous.unregister_pane(pane);
            }
            local.register_pane(pane);
        }
        state.generation = generation;
        state.current = Arc::downgrade(local);
        self.changed.send_replace(());
    }
}

pub(crate) struct LoginGate {
    pub permits: Arc<Semaphore>,
    pub admitted_phase: SshConnectionPhase,
}

pub(crate) enum ConnectionOffer {
    Prefer(ConnectionShare),
    Require(ConnectionShare),
}

impl ConnectionOffer {
    pub(crate) fn into_connection(self) -> ConnectionShare {
        match self {
            Self::Prefer(connection) | Self::Require(connection) => connection,
        }
    }
}

#[derive(Default)]
pub(crate) struct Sharing {
    pub startup: Option<crate::workspace::SshStartup>,
    pub published: ShareSlot,
    pub offered: Option<ConnectionOffer>,
    pub durable: Option<super::durability::Worker>,
    pub launch_gate: Option<LoginGate>,
    generations: Arc<std::sync::atomic::AtomicU64>,
}

impl Sharing {
    pub(crate) fn new(
        published: ShareSlot,
        offered: Option<ConnectionOffer>,
        durable: Option<super::durability::Worker>,
        startup: Option<crate::workspace::SshStartup>,
    ) -> Self {
        Self {
            published,
            offered,
            durable,
            startup,
            ..Default::default()
        }
    }

    /// Only the original launch can consume a shared connection or attach worker.
    pub(crate) fn for_launch(&mut self) -> Self {
        Self {
            published: self.published.clone(),
            offered: self.offered.take(),
            durable: self.durable.take(),
            startup: self.startup.clone(),
            launch_gate: self.launch_gate.take(),
            generations: self.generations.clone(),
        }
    }

    pub(crate) fn next_generation(&self) -> u64 {
        self.generations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1
    }
}
