use crate::{
    diagnostic_history::{Artifact, Kind as DiagnosticKind},
    ssh::health::log_snapshot::archive::Side as LogSide,
    syscall_trace::TraceInput,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, Utc};
use russh::keys::{HashAlg, PublicKey, ssh_key::Fingerprint};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    num::{NonZeroU32, NonZeroUsize},
    path::{Path, PathBuf},
    time::Duration,
};
mod group_prompt;
mod launch_directory;
mod local;
mod profile_shortcut;
mod profile_text_size;
mod ssh_command;
mod ssh_destination;
mod tab_color;
pub use group_prompt::GroupPromptPattern;
pub use launch_directory::resolve_launch_directory;
pub use local::LocalOptions;
pub use profile_text_size::ProfileTextSize;
pub use ssh_command::SshCommand;
pub use tab_color::TabColor;

/// Base colors for a new terminal pane. Applications can override them with OSC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    #[default]
    Default,
    OneHalfDark,
    OneHalfLight,
    FollowWindows,
}

impl ColorScheme {
    pub const ALL: [Self; 4] = [
        Self::Default,
        Self::OneHalfDark,
        Self::OneHalfLight,
        Self::FollowWindows,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "w11term (default)",
            Self::OneHalfDark => "One Half Dark",
            Self::OneHalfLight => "One Half Light",
            Self::FollowWindows => "Follow Windows",
        }
    }

    pub(crate) fn resolve(
        self,
        appearance: impl FnOnce() -> crate::windows_appearance::WindowsAppearance,
    ) -> ResolvedColorScheme {
        use crate::windows_appearance::WindowsAppearance;
        match self {
            Self::Default => ResolvedColorScheme::Default,
            Self::OneHalfDark => ResolvedColorScheme::OneHalfDark,
            Self::OneHalfLight => ResolvedColorScheme::OneHalfLight,
            Self::FollowWindows => match appearance() {
                WindowsAppearance::Light => ResolvedColorScheme::OneHalfLight,
                WindowsAppearance::Dark => ResolvedColorScheme::OneHalfDark,
            },
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::Default
    }
}

/// Only concrete palettes enter a terminal's configuration and snapshots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedColorScheme {
    Default,
    OneHalfDark,
    OneHalfLight,
}

/// Initial automatic alerts for a new shell. Live overrides belong to the pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandNotifications {
    #[default]
    Off,
    Failed,
    Long,
    FailedOrLong,
}

impl CommandNotifications {
    pub fn includes_long(self) -> bool {
        matches!(self, Self::Long | Self::FailedOrLong)
    }

    pub(crate) fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

/// Minimum elapsed time for an automatic long-command notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "u32")]
pub struct LongCommandSeconds(u32);

impl LongCommandSeconds {
    pub const MAX: u32 = 86_400;

    pub fn duration(self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(self.0))
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for LongCommandSeconds {
    fn default() -> Self {
        Self(10)
    }
}

impl std::fmt::Display for LongCommandSeconds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<u32> for LongCommandSeconds {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self> {
        ensure!(
            (1..=Self::MAX).contains(&value),
            "Enter a whole number of seconds from 1 to {} for long commands",
            Self::MAX
        );
        Ok(Self(value))
    }
}

impl std::str::FromStr for LongCommandSeconds {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        value.trim().parse::<u32>().unwrap_or(0).try_into()
    }
}

/// Number of physical rows a pane retains above its primary screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "u32")]
pub struct ScrollbackLines(u16);

impl ScrollbackLines {
    pub const MAX: u16 = 32_767;

    pub fn get(self) -> usize {
        usize::from(self.0)
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for ScrollbackLines {
    fn default() -> Self {
        Self(10_000)
    }
}

impl std::fmt::Display for ScrollbackLines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<u32> for ScrollbackLines {
    type Error = anyhow::Error;

    fn try_from(value: u32) -> Result<Self> {
        ensure!(
            value <= u32::from(Self::MAX),
            "Scrollback lines must be between 0 and {}",
            Self::MAX
        );
        Ok(Self(value as u16))
    }
}

impl std::str::FromStr for ScrollbackLines {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        value
            .trim()
            .parse::<u32>()
            .with_context(|| {
                format!(
                    "Enter a whole number of scrollback lines between 0 and {}",
                    Self::MAX
                )
            })?
            .try_into()
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "auth", rename_all = "kebab-case")]
pub enum Authentication {
    Agent,
    AgentKey {
        agent_fingerprint: AgentFingerprint,
    },
    AgentCertificate {
        certificate: Box<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent_fingerprint: Option<AgentFingerprint>,
    },
    None,
    Identity {
        identity: Box<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        certificate: Option<Box<PathBuf>>,
    },
    Password,
    WindowsVault {
        credential_ref: crate::credential_vault::CredentialRef,
    },
    KeyboardInteractive,
}

/// An explicitly selected plain SSH agent key, identified by its OpenSSH SHA256 fingerprint.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct AgentFingerprint(Box<str>);

/// A local Windows SSH agent pipe or an explicit request for SSH_AUTH_SOCK.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct AgentPipe(Box<str>);

impl AgentPipe {
    pub const ENVIRONMENT: &str = "SSH_AUTH_SOCK";
    const LOCAL_PREFIX: &str = r"\\.\pipe\";

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn optional(value: &str) -> Result<Option<Self>> {
        let value = value.trim();
        (!value.is_empty()).then(|| value.parse()).transpose()
    }
}

impl std::str::FromStr for AgentPipe {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let value = value.trim();
        if matches!(value, "SSH_AUTH_SOCK" | "$SSH_AUTH_SOCK") {
            return Ok(Self(Self::ENVIRONMENT.into()));
        }
        let prefix = Self::LOCAL_PREFIX;
        let Some(name) = value.get(prefix.len()..).filter(|_| {
            value
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
        }) else {
            bail!(r"Enter a local Windows SSH agent pipe (\\.\pipe\name) or SSH_AUTH_SOCK");
        };
        ensure!(
            !name.is_empty()
                && !name.ends_with('.')
                && !name
                    .chars()
                    .any(|c| c.is_control() || "\\/:*?\"<>|".contains(c))
                && value.encode_utf16().count() <= 256,
            "Invalid Windows SSH agent pipe name"
        );
        Ok(Self(format!("{prefix}{name}").into_boxed_str()))
    }
}

impl TryFrom<String> for AgentPipe {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}

impl AgentFingerprint {
    pub(crate) fn for_key(key: &PublicKey) -> Self {
        Self(
            key.fingerprint(HashAlg::Sha256)
                .to_string()
                .into_boxed_str(),
        )
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::str::FromStr for AgentFingerprint {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let Ok(fingerprint @ Fingerprint::Sha256(_)) = value.trim().parse() else {
            bail!("Enter an OpenSSH SHA256 fingerprint for the SSH agent key");
        };
        Ok(Self(fingerprint.to_string().into_boxed_str()))
    }
}

impl TryFrom<String> for AgentFingerprint {
    type Error = anyhow::Error;

    fn try_from(value: String) -> Result<Self> {
        value.parse()
    }
}

impl Authentication {
    pub fn uses_agent(&self) -> bool {
        matches!(
            self,
            Self::Agent | Self::AgentKey { .. } | Self::AgentCertificate { .. }
        )
    }

    pub fn identity(identity: impl Into<PathBuf>, certificate: Option<PathBuf>) -> Self {
        Self::Identity {
            identity: Box::new(identity.into()),
            certificate: certificate.map(Box::new),
        }
    }

    pub fn agent_certificate(
        certificate: impl Into<PathBuf>,
        agent_fingerprint: Option<AgentFingerprint>,
    ) -> Self {
        Self::AgentCertificate {
            certificate: Box::new(certificate.into()),
            agent_fingerprint,
        }
    }

    pub(crate) fn identity_path(&self) -> Option<&Path> {
        match self {
            Self::Identity { identity, .. } => Some(identity.as_path()),
            _ => None,
        }
    }

    pub(crate) fn certificate_path(&self) -> Option<&Path> {
        match self {
            Self::Identity { certificate, .. } => certificate.as_deref().map(PathBuf::as_path),
            Self::AgentCertificate { certificate, .. } => Some(certificate.as_path()),
            _ => None,
        }
    }

    pub(crate) fn credential_paths_mut(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        let (identity, certificate) = match self {
            Self::Identity {
                identity,
                certificate,
            } => (Some(identity.as_mut()), certificate.as_deref_mut()),
            Self::AgentCertificate { certificate, .. } => (None, Some(certificate.as_mut())),
            _ => (None, None),
        };
        identity.into_iter().chain(certificate)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PlayerOptions {
    pub reconnect: bool,
    #[serde(skip_serializing_if = "default_reconnect_window")]
    pub reconnect_window_seconds: NonZeroU32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub notify_on_disconnect: bool,
    pub game_mode: bool,
    /// None follows game mode: compatible cursor-key scrolling outside games.
    pub alternate_scroll: Option<bool>,
    pub rustmush: bool,
    pub mute: bool,
    pub bell: String,
    pub sync_assets: Option<bool>,
    pub remote_sounds: Option<bool>,
    pub device_key: Option<Box<PathBuf>>,
}
impl Default for PlayerOptions {
    fn default() -> Self {
        Self {
            reconnect: true,
            reconnect_window_seconds: DEFAULT_RECONNECT_WINDOW,
            notify_on_disconnect: false,
            game_mode: false,
            alternate_scroll: None,
            rustmush: false,
            mute: false,
            bell: "system".into(),
            sync_assets: None,
            remote_sounds: None,
            device_key: None,
        }
    }
}

const DEFAULT_RECONNECT_WINDOW: NonZeroU32 = NonZeroU32::new(300).unwrap();

fn default_reconnect_window(seconds: &NonZeroU32) -> bool {
    *seconds == DEFAULT_RECONNECT_WINDOW
}

impl PlayerOptions {
    pub fn sync_assets_enabled(&self) -> bool {
        self.sync_assets.unwrap_or(self.game_mode || self.rustmush)
    }
    pub fn remote_sounds_enabled(&self) -> bool {
        self.remote_sounds
            .unwrap_or(self.game_mode || self.rustmush)
    }
    pub fn alternate_scroll_enabled(&self) -> bool {
        self.alternate_scroll.unwrap_or(!self.game_mode)
    }
}

/// The terminfo name sent in SSH's PTY request.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct TerminalType(Box<str>);

impl TerminalType {
    pub const DEFAULT: &str = "xterm-256color";
    pub const SIXEL: &str = "xterm-sixel";

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn is_default(&self) -> bool {
        self.as_str() == Self::DEFAULT
    }
}

impl Default for TerminalType {
    fn default() -> Self {
        Self(Self::DEFAULT.into())
    }
}

impl TryFrom<String> for TerminalType {
    type Error = anyhow::Error;

    fn try_from(name: String) -> Result<Self> {
        ensure!(
            name.len() <= 64
                && name
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b)),
            "Enter a terminal type of 1–64 ASCII characters starting with a letter or digit. Use letters, digits, dots, underscores, plus signs or hyphens."
        );
        Ok(Self(name.into_boxed_str()))
    }
}

/// A profile's saved IPv4 loopback port pair.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
pub struct LocalForwardPreset {
    pub local_port: std::num::NonZeroU16,
    pub remote_port: std::num::NonZeroU16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_on_connect: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl LocalForwardPreset {
    pub fn ports(&self) -> (u16, u16) {
        (self.local_port.get(), self.remote_port.get())
    }

    pub fn display_name(&self) -> Option<&str> {
        self.name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }
}

/// Transport keepalives for one authenticated SSH endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SshKeepalive {
    pub interval_seconds: u32,
    pub max_unanswered: NonZeroU32,
}

impl Default for SshKeepalive {
    fn default() -> Self {
        Self {
            interval_seconds: 5,
            max_unanswered: NonZeroU32::new(2).unwrap(),
        }
    }
}

impl SshKeepalive {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn interval(self) -> Option<Duration> {
        (self.interval_seconds != 0).then(|| Duration::from_secs(self.interval_seconds.into()))
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SshOptions {
    pub host: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_seconds: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "SshKeepalive::is_default")]
    pub keepalive: SshKeepalive,
    #[serde(default, skip_serializing_if = "TerminalType::is_default")]
    pub terminal_type: TerminalType,
    #[serde(default, skip_serializing_if = "CommandNotifications::is_off")]
    pub command_notifications: CommandNotifications,
    #[serde(default, skip_serializing_if = "LongCommandSeconds::is_default")]
    pub long_command_seconds: LongCommandSeconds,
    #[serde(default, skip_serializing_if = "ScrollbackLines::is_default")]
    pub scrollback_lines: ScrollbackLines,
    #[serde(default, skip_serializing_if = "ColorScheme::is_default")]
    pub color_scheme: ColorScheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<ProfileTextSize>,
    #[serde(default, skip_serializing_if = "TabColor::is_default")]
    pub tab_color: TabColor,
    #[serde(flatten)]
    pub authentication: Authentication,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_pipe: Option<AgentPipe>,
    pub host_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_host_key_alias"
    )]
    pub host_key_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proxy_jump: Vec<JumpHost>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_forwards: Vec<LocalForwardPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dotfiles: Option<Box<DotfileSync>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_bundle: Option<Box<ToolSync>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_prompt: Option<GroupPromptPattern>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remote_starting_directory: String,
    #[serde(default)]
    pub durable: bool,
    #[serde(default)]
    pub player: PlayerOptions,
}

pub const MAX_JUMPS: usize = 8;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DotfileSync {
    pub bundle: PathBuf,
    pub shell: crate::sftp::DotfileShell,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zdotdir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fish_config_dir: Option<String>,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub fingerprint: String,
    pub home: String,
}

impl DotfileSync {
    fn approves_account(&self, host: &str, user: &str, port: u16) -> bool {
        (self.host.as_str(), self.user.as_str(), self.port) == (host, user, port)
    }

    pub(crate) fn approves(
        &self,
        (host, user, port, fingerprint): (&str, &str, u16, &str),
    ) -> bool {
        self.approves_account(host, user, port) && self.fingerprint == fingerprint
    }

    pub fn validate_profile(&self, profile: &SshOptions) -> Result<()> {
        ensure!(
            self.approves_account(&profile.host, &profile.user, profile.port),
            "The dotfiles approval names a different SSH account"
        );
        ensure!(
            matches!(self.fingerprint.parse::<Fingerprint>(), Ok(fingerprint @ Fingerprint::Sha256(_)) if fingerprint.to_string() == self.fingerprint),
            "The dotfiles approval needs a SHA256 host-key fingerprint"
        );
        ensure!(
            profile
                .host_key
                .as_deref()
                .is_none_or(|pin| pin == self.fingerprint),
            "The dotfiles approval differs from the profile's host-key pin"
        );
        crate::sftp::validate_dotfiles_home(&self.home)?;
        crate::sftp::select_startup_directory(
            self.shell,
            self.zdotdir.as_deref(),
            self.fish_config_dir.as_deref(),
        )?;
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolSync {
    pub bundle: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_sha256: Option<String>,
    pub name: String,
    pub bin_directory: String,
    pub host: String,
    pub user: String,
    pub port: u16,
    pub fingerprint: String,
    pub home: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_to_path: Option<ToolPath>,
}

impl ToolSync {
    fn approves_account(&self, host: &str, user: &str, port: u16) -> bool {
        (self.host.as_str(), self.user.as_str(), self.port) == (host, user, port)
    }

    pub(crate) fn approves(
        &self,
        (host, user, port, fingerprint): (&str, &str, u16, &str),
    ) -> bool {
        self.approves_account(host, user, port) && self.fingerprint == fingerprint
    }

    pub fn validate_profile(&self, profile: &SshOptions) -> Result<()> {
        ensure!(
            self.approves_account(&profile.host, &profile.user, profile.port),
            "The tool approval names a different SSH account"
        );
        ensure!(
            matches!(self.fingerprint.parse::<Fingerprint>(), Ok(fingerprint @ Fingerprint::Sha256(_)) if fingerprint.to_string() == self.fingerprint),
            "The tool approval needs a SHA256 host-key fingerprint"
        );
        ensure!(
            profile
                .host_key
                .as_deref()
                .is_none_or(|pin| pin == self.fingerprint),
            "The tool approval differs from the profile's host-key pin"
        );
        crate::sftp::validate_dotfiles_home(&self.home)?;
        self.validate_bundle_destination()
    }

    pub(crate) fn manifest_pin(&self) -> Result<Option<String>> {
        self.manifest_sha256
            .as_deref()
            .map(crate::sftp::normalize_sha256)
            .transpose()
            .context("Invalid tool manifest SHA-256 pin")
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolPath {
    pub shell: crate::sftp::DotfileShell,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zdotdir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fish_config_dir: Option<String>,
}

impl ToolPath {
    pub(crate) fn startup_directory(&self, home: &str) -> Result<Option<&str>> {
        let directory = crate::sftp::select_startup_directory(
            self.shell,
            self.zdotdir.as_deref(),
            self.fish_config_dir.as_deref(),
        )?;
        ensure!(
            !home.contains(':'),
            "The account home contains a PATH separator"
        );
        Ok(directory)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct JumpHost {
    pub host: String,
    pub user: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_seconds: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "SshKeepalive::is_default")]
    pub keepalive: SshKeepalive,
    #[serde(flatten)]
    pub authentication: Authentication,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_pipe: Option<AgentPipe>,
    pub host_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_host_key_alias"
    )]
    pub host_key_alias: Option<String>,
}

impl From<JumpHost> for SshOptions {
    fn from(hop: JumpHost) -> Self {
        Self {
            host: hop.host,
            user: hop.user,
            port: hop.port,
            connect_timeout_seconds: hop.connect_timeout_seconds,
            keepalive: hop.keepalive,
            terminal_type: TerminalType::default(),
            command_notifications: Default::default(),
            long_command_seconds: Default::default(),
            scrollback_lines: ScrollbackLines::default(),
            color_scheme: ColorScheme::default(),
            font_size: None,
            tab_color: Default::default(),
            authentication: hop.authentication,
            agent_pipe: hop.agent_pipe,
            host_key: hop.host_key,
            host_key_alias: hop.host_key_alias,
            proxy_jump: Vec::new(),
            local_forwards: Vec::new(),
            dotfiles: None,
            tool_bundle: None,
            group_prompt: None,
            remote_starting_directory: String::new(),
            durable: false,
            player: PlayerOptions::default(),
        }
    }
}

/// A single literal lookup name that is safe to write to an OpenSSH known_hosts file.
pub fn validate_host_key_alias(alias: &str) -> Result<()> {
    // OpenSSH host patterns recognize only * and ? as wildcards. Brackets,
    // colons and internal punctuation remain literal, including in [host]:port.
    ensure!(
        !alias.is_empty()
            && !alias.starts_with(['!', '@', '#', '|'])
            && !alias
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "*,?".contains(c)),
        "HostKeyAlias must be a single literal known_hosts name"
    );
    Ok(())
}

/// Validate an SSH hostname or literal IP address so it cannot inject
/// `known_hosts` wildcards, multi-host lists, markers, options, or line breaks.
pub fn validate_ssh_host(host: &str) -> Result<()> {
    ensure!(
        !host.is_empty()
            && host.len() <= 255
            && !host.starts_with(['-', '!', '@', '#', '|'])
            && !host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "*,?/\\@#[]".contains(c)),
        "invalid SSH host {host:?}"
    );
    Ok(())
}

pub(crate) fn deserialize_host_key_alias<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<String>, D::Error> {
    let mut alias = Option::<String>::deserialize(deserializer)?;
    if let Some(value) = &mut alias {
        validate_host_key_alias(value).map_err(serde::de::Error::custom)?;
        value.make_ascii_lowercase();
    }
    Ok(alias)
}

impl SshOptions {
    /// The destination as a single hop. The caller handles preceding hops separately.
    pub fn jump_endpoint(&self) -> JumpHost {
        JumpHost {
            host: self.host.clone(),
            user: self.user.clone(),
            port: self.port,
            authentication: self.authentication.clone(),
            agent_pipe: self.agent_pipe.clone(),
            host_key: self.host_key.clone(),
            host_key_alias: self.host_key_alias.clone(),
            connect_timeout_seconds: self.connect_timeout_seconds,
            keepalive: self.keepalive,
        }
    }

    /// Session browsers attach to a remote program with its own working directory.
    pub fn enable_discovery(&mut self) {
        self.durable = true;
        self.remote_starting_directory.clear();
    }

    /// Validate and build the remote directory startup requested by this profile.
    pub fn profile_startup(&self) -> Result<Option<crate::workspace::SshStartup>> {
        if self.remote_starting_directory.is_empty() {
            return Ok(None);
        }
        ensure!(
            !self.durable && !self.player.rustmush,
            "Clear the remote starting directory in Connection settings for durable or RustMUSH sessions"
        );
        crate::workspace::SshStartup::new(
            self,
            self.remote_starting_directory.clone(),
            String::new(),
        )
        .context("Remote starting directory in Connection settings")
        .map(Some)
    }

    pub fn set_authentication(&mut self, authentication: Authentication) {
        if !authentication.uses_agent() {
            self.agent_pipe = None;
        }
        self.authentication = authentication;
    }

    /// Validate a profile and resolve its key paths against the catalog location.
    pub fn prepare_profile_connection(&mut self, catalog: &Path) -> Result<()> {
        ensure!(
            crate::assets::name(&self.player.bell),
            "bell must be a sound name, system, or off"
        );
        ensure!(
            !self.host.is_empty() && !self.user.is_empty() && self.port != 0,
            "host, user, and port must be nonempty"
        );
        self.validate_route()?;
        let base = catalog.parent().unwrap_or(Path::new("."));
        if let Some(sync) = &mut self.dotfiles
            && sync.bundle.is_relative()
            && !sync.bundle.as_os_str().is_empty()
        {
            sync.bundle = base.join(&sync.bundle);
        }
        if let Some(sync) = &mut self.tool_bundle
            && sync.bundle.is_relative()
            && !sync.bundle.as_os_str().is_empty()
        {
            sync.bundle = base.join(&sync.bundle);
        }
        if let Some(key) = self.player.device_key.as_deref_mut()
            && key.is_relative()
        {
            *key = base.join(&*key);
        }
        for path in self
            .authentications_mut()
            .flat_map(Authentication::credential_paths_mut)
        {
            if path.is_relative() {
                *path = base.join(&*path);
            }
        }
        Ok(())
    }

    pub(crate) fn validate_route(&self) -> Result<()> {
        validate_ssh_host(&self.host)?;
        self.profile_startup()?;
        for (auth, agent_pipe) in std::iter::once((&self.authentication, &self.agent_pipe)).chain(
            self.proxy_jump
                .iter()
                .map(|hop| (&hop.authentication, &hop.agent_pipe)),
        ) {
            ensure!(
                agent_pipe.is_none() || auth.uses_agent(),
                "An SSH agent pipe requires SSH agent authentication"
            );
            ensure!(
                auth.identity_path()
                    .is_none_or(|path| !path.as_os_str().is_empty()),
                "identity path is empty"
            );
            ensure!(
                auth.certificate_path()
                    .is_none_or(|path| !path.as_os_str().is_empty()),
                "SSH user certificate path is empty"
            );
        }
        ensure!(
            self.proxy_jump.len() <= MAX_JUMPS,
            "at most {MAX_JUMPS} SSH jump hosts are supported"
        );
        if let Some(alias) = &self.host_key_alias {
            validate_host_key_alias(alias)?;
        }
        for hop in &self.proxy_jump {
            if let Some(alias) = &hop.host_key_alias {
                validate_host_key_alias(alias)
                    .with_context(|| format!("jump host {}", hop.host))?;
            }
            ensure!(
                !hop.host.trim().is_empty() && !hop.user.trim().is_empty() && hop.port != 0,
                "an SSH jump host requires a host, user and port"
            );
            validate_ssh_host(&hop.host).with_context(|| format!("jump host {}", hop.host))?;
        }
        Ok(())
    }

    pub(crate) fn authentications_mut(&mut self) -> impl Iterator<Item = &mut Authentication> {
        std::iter::once(&mut self.authentication).chain(
            self.proxy_jump
                .iter_mut()
                .map(|hop| &mut hop.authentication),
        )
    }
}

fn default_port() -> u16 {
    22
}

pub fn default_profiles_path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("profiles.json"))
}

pub type SshRecipientSets = BTreeMap<String, Vec<String>>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SshRosterOrder {
    Label,
    CheckedFirst,
    AttentionFirst,
    #[default]
    #[serde(other)]
    Tabs,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SshGroupParallelLimit {
    #[default]
    Unlimited,
    One,
    Two,
    Four,
    Eight,
    Sixteen,
}

impl SshGroupParallelLimit {
    pub fn concurrency(self) -> Option<usize> {
        match self {
            Self::Unlimited => None,
            Self::One => Some(1),
            Self::Two => Some(2),
            Self::Four => Some(4),
            Self::Eight => Some(8),
            Self::Sixteen => Some(16),
        }
    }
}

pub type SshGroupLoginLimit = SshGroupParallelLimit;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum SshGroupCommandInterval {
    #[default]
    #[serde(rename = "none")]
    None,
    #[serde(rename = "500ms")]
    HalfSecond,
    #[serde(rename = "1s")]
    OneSecond,
    #[serde(rename = "2s")]
    TwoSeconds,
    #[serde(rename = "5s")]
    FiveSeconds,
    #[serde(rename = "10s")]
    TenSeconds,
}

impl SshGroupCommandInterval {
    pub fn duration(self) -> Duration {
        match self {
            Self::None => Duration::ZERO,
            Self::HalfSecond => Duration::from_millis(500),
            Self::OneSecond => Duration::from_secs(1),
            Self::TwoSeconds => Duration::from_secs(2),
            Self::FiveSeconds => Duration::from_secs(5),
            Self::TenSeconds => Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum SshGroupQueueExpiry {
    #[default]
    #[serde(rename = "never")]
    Never,
    #[serde(rename = "5s")]
    FiveSeconds,
    #[serde(rename = "15s")]
    FifteenSeconds,
    #[serde(rename = "30s")]
    ThirtySeconds,
    #[serde(rename = "1m")]
    OneMinute,
    #[serde(rename = "5m")]
    FiveMinutes,
}

impl SshGroupQueueExpiry {
    pub fn duration(self) -> Option<Duration> {
        let seconds = match self {
            Self::Never => return None,
            Self::FiveSeconds => 5,
            Self::FifteenSeconds => 15,
            Self::ThirtySeconds => 30,
            Self::OneMinute => 60,
            Self::FiveMinutes => 300,
        };
        Some(Duration::from_secs(seconds))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SshRosterDefaults {
    pub order: SshRosterOrder,
    pub show_last_output: bool,
    pub show_terminal_line: bool,
    pub require_all_ready: bool,
    pub login_limit: SshGroupParallelLimit,
    pub command_limit: SshGroupParallelLimit,
    pub command_interval: SshGroupCommandInterval,
    pub command_queue_expiry: SshGroupQueueExpiry,
    pub stop_command_queue_on_failure: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profiles {
    pub profiles: BTreeMap<String, SshOptions>,
    pub local: BTreeMap<String, LocalOptions>,
    /// Each available name once, including discovered local shells.
    pub profile_order: Vec<String>,
    pub pinned_profiles: BTreeSet<String>,
    pub pinned_workspaces: BTreeSet<crate::workspace::WorkspaceIdentity>,
    pub startup_profile: Option<String>,
    pub startup_workspace: Option<crate::workspace::WorkspaceIdentity>,
    pub ssh_host_groups: BTreeMap<String, Vec<String>>,
    pub ssh_recipient_sets: BTreeMap<String, SshRecipientSets>,
    pub ssh_host_group_defaults: BTreeMap<String, SshRosterDefaults>,
    pub(crate) has_explicit_order: bool,
}

impl Default for Profiles {
    fn default() -> Self {
        let local = LocalOptions::installed();
        Self {
            profile_order: local.keys().cloned().collect(),
            profiles: BTreeMap::new(),
            local,
            pinned_profiles: BTreeSet::new(),
            pinned_workspaces: BTreeSet::new(),
            startup_profile: None,
            startup_workspace: None,
            ssh_host_groups: BTreeMap::new(),
            ssh_recipient_sets: BTreeMap::new(),
            ssh_host_group_defaults: BTreeMap::new(),
            has_explicit_order: false,
        }
    }
}

impl Profiles {
    pub fn copy_name(&self, original: &str) -> String {
        let mut name = format!("{original} copy");
        let mut index = 2;
        while self.profiles.contains_key(&name) || self.local.contains_key(&name) {
            name = format!("{original} copy {index}");
            index += 1;
        }
        name
    }

    fn cli_order(&self) -> Vec<&String> {
        if self.has_explicit_order {
            self.profile_order.iter().collect()
        } else {
            // --list-profiles historically prints local shells first.
            self.local.keys().chain(self.profiles.keys()).collect()
        }
    }

    pub fn source(&self, name: &str) -> Option<Source> {
        profile_source(&self.profiles, &self.local, name)
    }

    pub fn ssh_host_group_member(&self, name: &str) -> Option<&SshOptions> {
        self.profiles
            .get(name)
            .filter(|options| !options.durable && !options.player.rustmush)
    }

    pub fn ssh_roster_defaults(&self, name: &str) -> SshRosterDefaults {
        self.ssh_host_group_defaults
            .get(name)
            .copied()
            .unwrap_or_default()
    }

    pub fn resolve_ssh_host_group_members<'a>(
        &'a self,
        members: &[String],
    ) -> Result<Vec<&'a SshOptions>> {
        ensure!(!members.is_empty(), "Choose at least one SSH profile");
        let mut seen = std::collections::HashSet::new();
        members
            .iter()
            .map(|name| {
                ensure!(
                    seen.insert(name),
                    "SSH profile {name} appears more than once"
                );
                self.ssh_host_group_member(name)
                    .with_context(|| format!("SSH profile {name} is unavailable for groups"))
            })
            .collect()
    }
}

pub fn profile_source(
    ssh: &BTreeMap<String, SshOptions>,
    local: &BTreeMap<String, LocalOptions>,
    name: &str,
) -> Option<Source> {
    ssh.get(name)
        .cloned()
        .map(Source::Ssh)
        .or_else(|| local.get(name).cloned().map(Source::Local))
}

pub(crate) fn load_profiles(path: &Path) -> Result<Profiles> {
    let bytes = match std::fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Profiles::default());
        }
        result => result.with_context(|| format!("reading {}", path.display()))?,
    };
    parse_profiles(&bytes, path)
}

pub(crate) fn parse_profiles(bytes: &[u8], path: &Path) -> Result<Profiles> {
    #[derive(Deserialize)]
    struct Document {
        profiles: BTreeMap<String, serde_json::Value>,
        #[serde(default)]
        profile_order: Option<serde_json::Value>,
        #[serde(default)]
        pinned_profiles: BTreeSet<String>,
        #[serde(default)]
        pinned_workspaces: BTreeSet<crate::workspace::WorkspaceIdentity>,
        #[serde(default)]
        startup_profile: Option<String>,
        #[serde(default)]
        startup_workspace: Option<crate::workspace::WorkspaceIdentity>,
        #[serde(default)]
        ssh_host_groups: BTreeMap<String, Vec<String>>,
        #[serde(default)]
        ssh_recipient_sets: BTreeMap<String, SshRecipientSets>,
        #[serde(default)]
        ssh_host_group_defaults: BTreeMap<String, SshRosterDefaults>,
    }
    let document: Document =
        serde_json::from_slice(bytes).with_context(|| format!("parsing {}", path.display()))?;
    if let Some(workspace) = &document.startup_workspace {
        workspace
            .validate()
            .context("Invalid startup workspace identity")?;
    }
    for workspace in &document.pinned_workspaces {
        workspace
            .validate()
            .context("Invalid pinned workspace identity")?;
    }
    let explicit_order: Option<Vec<String>> = document
        .profile_order
        .map(serde_json::from_value)
        .transpose()
        .context("profile_order must be an array of profile names")?;
    let mut profiles = Profiles {
        has_explicit_order: explicit_order.is_some(),
        pinned_profiles: document.pinned_profiles,
        pinned_workspaces: document.pinned_workspaces,
        startup_profile: document.startup_profile,
        startup_workspace: document.startup_workspace,
        ssh_host_groups: document.ssh_host_groups,
        ssh_recipient_sets: document.ssh_recipient_sets,
        ssh_host_group_defaults: document.ssh_host_group_defaults,
        ..Profiles::default()
    };
    for (name, value) in document.profiles {
        if value.get("backend").and_then(|v| v.as_str()) == Some("local") {
            let mut local: LocalOptions =
                serde_json::from_value(value).with_context(|| format!("local profile {name}"))?;
            local.resolve_paths(path)?;
            profiles.local.insert(name, local);
        } else {
            let ssh =
                serde_json::from_value(value).with_context(|| format!("SSH profile {name}"))?;
            profiles.local.remove(&name);
            profiles.profiles.insert(name, ssh);
        }
    }
    for (name, ssh) in &mut profiles.profiles {
        ssh.prepare_profile_connection(path)
            .with_context(|| format!("profile {name}"))?;
    }
    let mut seen = std::collections::HashSet::new();
    let known = explicit_order
        .iter()
        .flatten()
        .filter(|name| profiles.profiles.contains_key(*name) || profiles.local.contains_key(*name));
    profiles.profile_order = known
        .chain(profiles.profiles.keys())
        .chain(profiles.local.keys())
        .filter(|name| seen.insert(name.as_str()))
        .cloned()
        .collect();
    Ok(profiles)
}

#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::large_enum_variant,
    reason = "Keep the commonly used SSH source inline and allocate startup approvals only when configured"
)]
pub enum Source {
    Demo,
    Replay(PathBuf),
    /// A raw capture opened in the recording viewer, with desktop effects suppressed.
    ViewRecording(PathBuf),
    TimedReplay(PathBuf),
    PausedReplay(PathBuf),
    WorkspaceRecording(crate::recorder::WorkspaceRecording),
    Local(LocalOptions),
    Ssh(SshOptions),
}

impl Source {
    pub fn start_paused(self) -> Result<Self> {
        match self {
            Self::TimedReplay(path) => Ok(Self::PausedReplay(path)),
            _ => bail!("Starting paused requires a timed recording with its .vt.jsonl file"),
        }
    }

    /// Choose the file's playback mode before opening a tab. An incomplete
    /// timed capture must report its error instead of silently skipping its index.
    pub fn open_recording(path: PathBuf) -> Result<Self> {
        let path = std::path::absolute(path)?;
        crate::recorder::check_raw_file(&path)?;
        if path.with_extension("vt.jsonl").try_exists()? {
            crate::recorder::TimedReplay::read_initial_size(&path)?;
            Ok(Self::TimedReplay(path))
        } else {
            crate::recorder::raw_grid(&path)?;
            Ok(Self::ViewRecording(path))
        }
    }

    pub fn is_timed_replay(&self) -> bool {
        self.recording_mode().is_some_and(|mode| mode.is_timed())
    }

    pub(crate) fn recording_mode(&self) -> Option<crate::recorder::WorkspaceRecordingMode> {
        use crate::recorder::WorkspaceRecordingMode as Mode;
        Some(match self {
            Self::Replay(_) => Mode::Replay,
            Self::ViewRecording(_) => Mode::View,
            Self::TimedReplay(_) => Mode::Timed,
            Self::PausedReplay(_) => Mode::Paused,
            Self::WorkspaceRecording(recording) => recording.mode(),
            Self::Demo | Self::Local(_) | Self::Ssh(_) => return None,
        })
    }

    pub fn color_scheme(&self) -> ColorScheme {
        match self {
            Self::Local(shell) => shell.color_scheme,
            Self::Ssh(ssh) => ssh.color_scheme,
            Self::Demo
            | Self::Replay(_)
            | Self::ViewRecording(_)
            | Self::TimedReplay(_)
            | Self::PausedReplay(_)
            | Self::WorkspaceRecording(_) => ColorScheme::default(),
        }
    }

    pub fn tab_color(&self) -> TabColor {
        match self {
            Self::Local(shell) => shell.tab_color,
            Self::Ssh(ssh) => ssh.tab_color,
            _ => TabColor::None,
        }
    }

    pub fn profile_font_size(&self) -> Option<ProfileTextSize> {
        match self {
            Self::Local(shell) => shell.font_size,
            Self::Ssh(ssh) => ssh.font_size,
            _ => None,
        }
    }

    pub fn command_notifications(&self) -> CommandNotifications {
        match self {
            Self::Local(shell) => shell.command_notifications,
            Self::Ssh(ssh) => ssh.command_notifications,
            _ => CommandNotifications::Off,
        }
    }

    pub fn long_command_seconds(&self) -> LongCommandSeconds {
        match self {
            Self::Local(shell) => shell.long_command_seconds,
            Self::Ssh(ssh) => ssh.long_command_seconds,
            _ => LongCommandSeconds::default(),
        }
    }

    pub fn scrollback_lines(&self) -> ScrollbackLines {
        match self {
            Self::Local(shell) => shell.scrollback_lines,
            Self::Ssh(ssh) => ssh.scrollback_lines,
            Self::Demo
            | Self::Replay(_)
            | Self::ViewRecording(_)
            | Self::TimedReplay(_)
            | Self::PausedReplay(_)
            | Self::WorkspaceRecording(_) => ScrollbackLines::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureFiles {
    pub path: PathBuf,
    pub report: Option<PathBuf>,
}

#[derive(Default)]
pub(crate) struct DiagnosticReports {
    pub(crate) syscall: [Option<PathBuf>; 2],
    pub(crate) capture: [Option<PathBuf>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLocation {
    Line(NonZeroUsize),
    Time(DateTime<Utc>),
}

impl LogLocation {
    pub fn from_args(line: Option<NonZeroUsize>, at_time: Option<&str>) -> Result<Option<Self>> {
        ensure!(
            line.is_none() || at_time.is_none(),
            "Choose either --line or --at-time"
        );
        if let Some(at_time) = at_time {
            let instant =
                crate::ssh::health::parse_log_time(at_time, &Local).context("Invalid --at-time")?;
            return Ok(Some(Self::Time(instant)));
        }
        Ok(line.map(Self::Line))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticLaunch {
    Open(Artifact),
    TriageAt {
        path: PathBuf,
        location: crate::triage_search::Location,
    },
    HealthLogAt {
        path: PathBuf,
        location: LogLocation,
    },
    ArchivedHealthLog {
        path: PathBuf,
        side: LogSide,
        location: Option<LogLocation>,
    },
    Compare {
        before: Artifact,
        after: Artifact,
    },
    SyscallWithReports {
        before: TraceInput,
        after: Option<TraceInput>,
    },
    CpuWithReports {
        before: CaptureFiles,
        after: Option<CaptureFiles>,
    },
    PacketWithReports {
        before: CaptureFiles,
        after: Option<CaptureFiles>,
    },
    PacketExcerptFolder(PathBuf),
}

impl DiagnosticLaunch {
    pub(crate) fn from_paths(
        before: Artifact,
        comparison_paths: Vec<PathBuf>,
        reports: DiagnosticReports,
    ) -> Result<Self> {
        ensure!(
            before.valid(),
            "Supply absolute paths for a saved diagnostic"
        );
        let kind = before.kind;
        ensure!(
            comparison_paths.is_empty() || kind.supports_comparison(),
            "Open this saved diagnostic individually"
        );
        let after = (!comparison_paths.is_empty()).then_some(Artifact {
            kind,
            paths: comparison_paths,
        });
        ensure!(
            after.as_ref().is_none_or(Artifact::valid),
            "Supply up to {} absolute comparison paths for this diagnostic",
            kind.max_paths()
        );
        let [working_report, failing_report] = reports.syscall;
        let [before_report, after_report] = reports.capture;
        let has_capture_report = before_report.is_some() || after_report.is_some();
        ensure!(
            !has_capture_report
                || matches!(
                    kind,
                    DiagnosticKind::CpuProfile | DiagnosticKind::PacketCapture
                ),
            "--before-report and --after-report require a CPU profile or packet capture"
        );
        if working_report.is_some() || failing_report.is_some() {
            ensure!(
                kind == DiagnosticKind::SyscallTrace,
                "Capture reports require a syscall trace"
            );
            ensure!(
                [&working_report, &failing_report]
                    .into_iter()
                    .flatten()
                    .all(|path| path.is_absolute()),
                "Supply absolute syscall capture report paths"
            );
            ensure!(
                working_report.is_none() || before.paths.len() == 1,
                "--working-report requires exactly one working trace file"
            );
            ensure!(
                failing_report.is_none()
                    || after.as_ref().is_some_and(|after| after.paths.len() == 1),
                "--failing-report requires exactly one --compare-with trace file"
            );
            return Ok(Self::SyscallWithReports {
                before: TraceInput::new(before.paths, working_report),
                after: after.map(|after| TraceInput::new(after.paths, failing_report)),
            });
        }
        if has_capture_report {
            ensure!(
                [&before_report, &after_report]
                    .into_iter()
                    .flatten()
                    .all(|path| path.is_absolute()),
                "Supply absolute capture report paths"
            );
            ensure!(
                after_report.is_none() || after.is_some(),
                "--after-report requires a --compare-with capture"
            );
            let capture = |artifact: Artifact, report| -> Result<CaptureFiles> {
                Ok(CaptureFiles {
                    path: artifact
                        .paths
                        .into_iter()
                        .next()
                        .context("Missing capture file")?,
                    report,
                })
            };
            let before = capture(before, before_report)?;
            let after = after
                .map(|after| capture(after, after_report))
                .transpose()?;
            return Ok(if kind == DiagnosticKind::CpuProfile {
                Self::CpuWithReports { before, after }
            } else {
                Self::PacketWithReports { before, after }
            });
        }
        Ok(match after {
            Some(after) => Self::Compare { before, after },
            None => Self::Open(before),
        })
    }

    pub(crate) fn with_source_position(
        self,
        check: Option<&str>,
        stream: Option<&str>,
        line: Option<NonZeroUsize>,
        side: Option<LogSide>,
        at_time: Option<&str>,
    ) -> Result<Self> {
        if let Some(check) = check {
            ensure!(
                side.is_none() && at_time.is_none(),
                "--check cannot be combined with --side or --at-time"
            );
            return self
                .with_triage_location(crate::triage_search::Location::new(check, stream, line)?);
        }
        ensure!(stream.is_none(), "--stream requires --check");
        ensure!(
            self.kind() != DiagnosticKind::TriageReport || line.is_none(),
            "Use --check ID to choose the Linux triage output for --line"
        );
        self.with_log_location(side, LogLocation::from_args(line, at_time)?)
    }

    fn with_triage_location(self, location: crate::triage_search::Location) -> Result<Self> {
        let Self::Open(Artifact {
            kind: DiagnosticKind::TriageReport,
            paths,
        }) = self
        else {
            bail!("--check requires a single saved Linux triage report");
        };
        let [path]: [PathBuf; 1] = paths
            .try_into()
            .map_err(|_| anyhow::anyhow!("Provide exactly one Linux triage report path"))?;
        Ok(Self::TriageAt { path, location })
    }

    pub(crate) fn with_log_location(
        self,
        side: Option<LogSide>,
        location: Option<LogLocation>,
    ) -> Result<Self> {
        if let Some(side) = side {
            let Self::Open(Artifact {
                kind: DiagnosticKind::HealthLogComparison,
                paths,
            }) = self
            else {
                bail!("--side requires a saved SSH log comparison archive");
            };
            let path = paths
                .into_iter()
                .next()
                .context("Missing the SSH log comparison path")?;
            return Ok(Self::ArchivedHealthLog {
                path,
                side,
                location,
            });
        }
        let Some(location) = location else {
            return Ok(self);
        };
        ensure!(
            self.kind() != DiagnosticKind::HealthLogComparison,
            "Choose --side before or --side after to locate an entry in the comparison"
        );
        let Self::Open(Artifact {
            kind: DiagnosticKind::HealthLog,
            paths,
        }) = self
        else {
            bail!("--line and --at-time require a single saved SSH log snapshot");
        };
        let path = paths
            .into_iter()
            .next()
            .context("Missing the SSH log snapshot path")?;
        Ok(Self::HealthLogAt { path, location })
    }

    pub fn kind(&self) -> DiagnosticKind {
        match self {
            Self::Open(before) | Self::Compare { before, .. } => before.kind,
            Self::TriageAt { .. } => DiagnosticKind::TriageReport,
            Self::HealthLogAt { .. } => DiagnosticKind::HealthLog,
            Self::ArchivedHealthLog { .. } => DiagnosticKind::HealthLogComparison,
            Self::SyscallWithReports { .. } => DiagnosticKind::SyscallTrace,
            Self::CpuWithReports { .. } => DiagnosticKind::CpuProfile,
            Self::PacketWithReports { .. } | Self::PacketExcerptFolder(_) => {
                DiagnosticKind::PacketCapture
            }
        }
    }

    pub fn is_comparison(&self) -> bool {
        matches!(
            self,
            Self::Compare { .. }
                | Self::ArchivedHealthLog { .. }
                | Self::Open(Artifact {
                    kind: DiagnosticKind::FileComparison
                        | DiagnosticKind::TriageComparisonBundle
                        | DiagnosticKind::DeploymentComparisonBundle
                        | DiagnosticKind::GroupHealthCheck
                        | DiagnosticKind::GroupHealthWatchComparison
                        | DiagnosticKind::HealthComparison
                        | DiagnosticKind::HealthHistoryComparison
                        | DiagnosticKind::HealthProcessMemoryComparison
                        | DiagnosticKind::HealthProcessMemoryHistoryComparison
                        | DiagnosticKind::HealthProcessStorageComparison
                        | DiagnosticKind::HealthLogComparison,
                    ..
                })
                | Self::SyscallWithReports { after: Some(_), .. }
                | Self::CpuWithReports { after: Some(_), .. }
                | Self::PacketWithReports { after: Some(_), .. }
                | Self::PacketExcerptFolder(_)
        )
    }
}

/// Percentage of the Windows work area occupied by a drop-down terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropDownHeight(u8);

impl Default for DropDownHeight {
    fn default() -> Self {
        Self(50)
    }
}

impl DropDownHeight {
    pub fn percent(self) -> u8 {
        self.0
    }
}

impl std::str::FromStr for DropDownHeight {
    type Err = anyhow::Error;

    fn from_str(input: &str) -> Result<Self> {
        let percent = input
            .parse::<u8>()
            .ok()
            .filter(|n| (25..=90).contains(n) && input.bytes().all(|b| b.is_ascii_digit()))
            .context("Choose a drop-down height between 25 and 90 percent")?;
        Ok(Self(percent))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowFlags {
    pub focus_mode: bool,
    pub fullscreen: bool,
    pub always_on_top: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub source: Source,
    pub diagnostic: Option<DiagnosticLaunch>,
    pub workspace: Option<String>,
    pub workspace_selection: crate::workspace::WorkspaceSelection,
    pub workspace_import: Option<PathBuf>,
    pub switch_workspace: bool,
    pub workspace_shortcut: Option<crate::workspace::WorkspaceIdentity>,
    pub startup_workspace: Option<crate::workspace::WorkspaceIdentity>,
    pub expected_workspace_key: Option<String>,
    pub benchmark: bool,
    pub smoke_seconds: Option<u64>,
    pub profiles_path: PathBuf,
    pub initial_profile: Option<String>,
    pub extra_profiles: Vec<String>,
    pub window_name: Option<crate::tabs::TabTitle>,
    pub window_flags: WindowFlags,
    pub summon_key: Option<crate::shortcuts::Chord>,
    pub drop_down: Option<DropDownHeight>,
    pub drop_down_auto_hide: bool,
    pub cols: Option<usize>,
    pub rows: Option<usize>,
}

impl Options {
    pub fn parse() -> Result<Option<Self>> {
        Self::parse_from(std::env::args().skip(1))
    }

    pub fn parse_from(args: impl IntoIterator<Item = String>) -> Result<Option<Self>> {
        let mut args = args.into_iter();
        let mut source = Source::Demo;
        let mut diagnostic = None;
        let mut packet_excerpt_folder = None;
        let mut comparison_paths = Vec::new();
        let mut capture_reports = DiagnosticReports::default();
        let mut source_line = None;
        let mut triage_check = None;
        let mut triage_stream = None;
        let mut log_time = None;
        let mut log_side = None;
        let mut profile = None;
        let mut expected_profile_key = None;
        let mut directory = None;
        let mut primary_sources = 0;
        let mut workspace_name = None;
        let mut workspace_selection = crate::workspace::WorkspaceSelection::default();
        let mut workspace_import = None;
        let mut switch_workspace = false;
        let mut workspace_shortcut = None;
        let mut expected_workspace_key = None;
        let mut profiles_path: Option<PathBuf> = None;
        let mut list_profiles = false;
        let mut paused = false;
        let mut port = None;
        let mut authentication = None;
        let mut certificate = None;
        let mut agent_pipe = None;
        let mut host_key = None;
        let mut host_key_alias = None;
        let mut benchmark = false;
        let mut smoke_seconds = None;
        let mut extra_profiles = Vec::new();
        let mut window_name = None;
        let mut window_flags = WindowFlags::default();
        let mut summon_key = None;
        let mut drop_down = None;
        let mut drop_down_auto_hide = false;
        let mut cols = None;
        let mut rows = None;
        while let Some(arg) = args.next() {
            let diagnostic_kind = match arg.as_str() {
                "--open-cpu-profile" => Some(DiagnosticKind::CpuProfile),
                "--open-triage-report" => Some(DiagnosticKind::TriageReport),
                "--open-triage-batch" => Some(DiagnosticKind::TriageBatch),
                "--open-triage-comparison" => Some(DiagnosticKind::TriageComparisonBundle),
                "--open-deployment-evidence" => Some(DiagnosticKind::DeploymentEvidence),
                "--open-deployment-comparison" => Some(DiagnosticKind::DeploymentComparisonBundle),
                "--open-health-snapshot" => Some(DiagnosticKind::HealthSnapshot),
                "--open-group-health-report" => Some(DiagnosticKind::GroupHealthReport),
                "--open-group-health-rollout-setup" => {
                    Some(DiagnosticKind::GroupHealthRolloutSetup)
                }
                "--open-group-health-check" => Some(DiagnosticKind::GroupHealthCheck),
                "--open-group-health-watch" => Some(DiagnosticKind::GroupHealthWatch),
                "--open-group-health-watch-comparison" => {
                    Some(DiagnosticKind::GroupHealthWatchComparison)
                }
                "--open-health-comparison" => Some(DiagnosticKind::HealthComparison),
                "--open-health-history" => Some(DiagnosticKind::HealthHistory),
                "--open-health-oom-evidence" => Some(DiagnosticKind::HealthOomEvidence),
                "--open-health-history-comparison" => Some(DiagnosticKind::HealthHistoryComparison),
                "--open-health-handles" => Some(DiagnosticKind::HealthProcessHandles),
                "--open-health-process-memory" => Some(DiagnosticKind::HealthProcessMemory),
                "--open-health-process-memory-history" => {
                    Some(DiagnosticKind::HealthProcessMemoryHistory)
                }
                "--open-health-process-memory-history-comparison" => {
                    Some(DiagnosticKind::HealthProcessMemoryHistoryComparison)
                }
                "--open-health-process-memory-comparison" => {
                    Some(DiagnosticKind::HealthProcessMemoryComparison)
                }
                "--open-health-process-storage-history" => {
                    Some(DiagnosticKind::HealthProcessStorageHistory)
                }
                "--open-health-process-storage-comparison" => {
                    Some(DiagnosticKind::HealthProcessStorageComparison)
                }
                "--open-health-log" => Some(DiagnosticKind::HealthLog),
                "--open-health-log-comparison" => Some(DiagnosticKind::HealthLogComparison),
                "--open-health-log-timeline" => Some(DiagnosticKind::HealthLogTimeline),
                "--open-file-comparison" => Some(DiagnosticKind::FileComparison),
                "--open-packet-capture" => Some(DiagnosticKind::PacketCapture),
                "--open-syscall-trace" => Some(DiagnosticKind::SyscallTrace),
                _ => None,
            };
            if let Some(kind) = diagnostic_kind {
                let artifact = diagnostic.get_or_insert_with(|| Artifact {
                    kind,
                    paths: Vec::new(),
                });
                ensure!(
                    artifact.kind == kind,
                    "Choose one kind of saved diagnostic per launch"
                );
                ensure!(
                    artifact.paths.len() < kind.max_paths(),
                    "Too many {arg} paths (maximum {})",
                    kind.max_paths()
                );
                artifact.paths.push(launch_file_path(&mut args, &arg)?);
                continue;
            }
            if matches!(
                arg.as_str(),
                "--demo" | "--replay" | "--replay-timed" | "--profile" | "ssh"
            ) {
                primary_sources += 1;
            }
            match arg.as_str() {
                "--help" | "-h" => {
                    println!(
                        "w11term — Rust / Reactor SSH terminal prototype\n\n  w11term [--demo]\n  w11term --directory PATH   (Windows PowerShell)\n  w11term --profile NAME --directory PATH [--tab NAME]\n  w11term ssh user@host --directory /absolute/path\n  w11term --profile root|play-6789|play-6792 [--cols 170 --rows 48]\n  w11term --profile root --tab play-6789 --tab play-6792\n  w11term --list-profiles [--profiles profiles.json]\n  w11term --workspace NAME [--tab-index N] [--skip-ssh-commands] [--profiles profiles.json]\n    Choose one saved tab by zero-based index or skip saved SSH commands for this launch.\n  w11term --profile NAME [--window-name TITLE] [--summon-key Ctrl+Alt+F8]\n      [--focus-mode] [--always-on-top] [--fullscreen | --drop-down[=PERCENT] [--drop-down-auto-hide]]\n      (drop-down 25 to 90, default 50. Omit --cols and --rows for fullscreen and drop-down.)\n  w11term --switch-workspace NAME [--profiles profiles.json]\n  w11term --import-workspace PATH [--profiles profiles.json]\n  w11term --replay capture.vt\n  w11term --replay-timed capture.vt [--paused]\n  w11term --open-cpu-profile PATH [--compare-with PATH]\n      [--before-report PATH] [--after-report PATH]\n  w11term --open-triage-batch SUMMARY [--compare-with AFTER_SUMMARY]\n  w11term --open-triage-report PATH [--compare-with PATH | --check ID [--line N [--stream stdout|stderr]]]\n  w11term --open-triage-comparison PATH\n  w11term --open-health-snapshot PATH [--compare-with PATH]\n  w11term --open-group-health-report PATH [--compare-with PATH]\n  w11term --open-group-health-rollout-setup PATH\n  w11term --open-group-health-check PATH [--compare-with PATH]\n  w11term --open-group-health-watch PATH [--compare-with PATH]\n  w11term --open-group-health-watch-comparison PATH\n  w11term --open-health-comparison PATH\n  w11term --open-health-history PATH [--compare-with PATH]\n  w11term --open-health-history-comparison PATH\n  w11term --open-health-oom-evidence PATH [--compare-with PATH]\n  w11term --open-health-handles PATH [--compare-with PATH]\n  w11term --open-health-process-memory PATH [--compare-with PATH]\n  w11term --open-health-process-memory-history PATH [--compare-with PATH]\n  w11term --open-health-process-memory-history-comparison PATH\n  w11term --open-health-process-memory-comparison PATH\n  w11term --open-health-process-storage-history PATH [--compare-with PATH]\n  w11term --open-health-process-storage-comparison PATH\n  w11term --open-health-log PATH [--compare-with PATH | --line N | --at-time TIME]\n  w11term --open-health-log-comparison PATH [--side before|after [--line N | --at-time TIME]]\n  w11term --open-health-log-timeline PATH\n  w11term --open-file-comparison PATH\n  w11term --open-packet-capture PATH [--compare-with PATH]\n      [--before-report PATH] [--after-report PATH]\n  w11term --open-packet-excerpts FOLDER\n  w11term --open-syscall-trace PATH [--open-syscall-trace PATH ...] [--compare-with PATH ...]\n      [--working-report PATH] [--failing-report PATH]\n  w11term ssh user@host[:port] [--port 22] [--identity KEY | --agent-key SHA256:... | --auth none|agent|password|keyboard-interactive] [--certificate FILE]\n      [--host-key SHA256:...] [--host-key-alias NAME] [--agent-pipe PIPE]\n  w11term --benchmark\n  w11term --smoke-seconds 5\n\nAutomation: w11term-cli --help (named pipe, JSON replies, no focus changes).\nProfiles load from %LOCALAPPDATA%\\w11term\\profiles.json, or --profiles PATH.\nRelative identity and certificate paths in profiles resolve beside that file.\nSSH verifies OpenSSH known_hosts, or an explicitly supplied fingerprint.\nSSH destinations also accept ssh://user@host[:port] and bracketed IPv6.\nAuthentication defaults to the Windows OpenSSH agent; --auth none sends no key.\nCtrl+Shift+V: paste; Shift+PageUp/PageDown: scrollback; F5: reload demo."
                    );
                    return Ok(None);
                }
                "--demo" => {
                    source = Source::Demo;
                    profile = None;
                }
                "--replay" => {
                    source = Source::Replay(value(&mut args, &arg)?.into());
                    profile = None;
                }
                "--replay-timed" => {
                    source = Source::TimedReplay(value(&mut args, &arg)?.into());
                    profile = None;
                }
                "--open-packet-excerpts" => {
                    ensure!(packet_excerpt_folder.is_none(), "Specify {arg} only once");
                    packet_excerpt_folder = Some(launch_file_path(&mut args, &arg)?);
                }
                "--compare-with" => {
                    ensure!(
                        comparison_paths.len() < DiagnosticKind::SyscallTrace.max_paths(),
                        "Too many --compare-with paths"
                    );
                    comparison_paths.push(launch_file_path(&mut args, &arg)?);
                }
                "--side" => {
                    ensure!(log_side.is_none(), "Specify --side only once");
                    log_side = Some(value(&mut args, &arg)?.parse()?);
                }
                "--check" => {
                    ensure!(triage_check.is_none(), "Specify --check only once");
                    triage_check = Some(value(&mut args, &arg)?);
                }
                "--stream" => {
                    ensure!(triage_stream.is_none(), "Specify --stream only once");
                    triage_stream = Some(value(&mut args, &arg)?);
                }
                "--line" => {
                    ensure!(source_line.is_none(), "Specify --line only once");
                    source_line = Some(
                        value(&mut args, &arg)?
                            .parse::<NonZeroUsize>()
                            .context("Provide a positive --line number")?,
                    );
                }
                "--at-time" => {
                    ensure!(log_time.is_none(), "Specify --at-time only once");
                    log_time = Some(value(&mut args, &arg)?);
                }
                "--working-report" | "--failing-report" => {
                    let report =
                        &mut capture_reports.syscall[usize::from(arg == "--failing-report")];
                    ensure!(report.is_none(), "Specify {arg} only once");
                    *report = Some(launch_file_path(&mut args, &arg)?);
                }
                "--before-report" | "--after-report" => {
                    let report = &mut capture_reports.capture[usize::from(arg == "--after-report")];
                    ensure!(report.is_none(), "Specify {arg} only once");
                    *report = Some(launch_file_path(&mut args, &arg)?);
                }
                "--profile" => profile = Some(value(&mut args, &arg)?),
                "--expected-profile-key" => {
                    ensure!(expected_profile_key.is_none(), "Specify {arg} only once");
                    expected_profile_key = Some(value(&mut args, &arg)?);
                }
                "--directory" => {
                    ensure!(directory.is_none(), "Specify --directory only once");
                    directory = Some(value(&mut args, &arg)?);
                }
                "--import-workspace" => {
                    ensure!(workspace_import.is_none(), "Specify {arg} only once");
                    workspace_import = Some(launch_file_path(&mut args, &arg)?);
                }
                "--workspace" | "--switch-workspace" => {
                    ensure!(
                        workspace_name.is_none() && workspace_shortcut.is_none(),
                        "Choose one workspace"
                    );
                    let name = value(&mut args, &arg)?;
                    crate::workspace::validate_name(&name)?;
                    workspace_name = Some(name);
                    switch_workspace = arg == "--switch-workspace";
                }
                "--tab-index" => {
                    ensure!(
                        workspace_selection.tab_index.is_none(),
                        "Specify {arg} only once"
                    );
                    let index = value(&mut args, &arg)?
                        .parse::<usize>()
                        .context("--tab-index requires a zero-based saved tab index")?;
                    ensure!(
                        index < crate::workspace::MAX_WORKSPACE_TABS,
                        "--tab-index must be between 0 and {}",
                        crate::workspace::MAX_WORKSPACE_TABS - 1
                    );
                    workspace_selection.tab_index = Some(index);
                }
                "--skip-ssh-commands" => {
                    ensure!(
                        !workspace_selection.skip_ssh_commands,
                        "Specify {arg} only once"
                    );
                    workspace_selection.skip_ssh_commands = true;
                }
                "--switch-workspace-id" => {
                    ensure!(
                        workspace_name.is_none() && workspace_shortcut.is_none(),
                        "Choose one workspace"
                    );
                    workspace_shortcut =
                        Some(crate::workspace::WorkspaceIdentity::from_shortcut_argument(
                            value(&mut args, &arg)?,
                        )?);
                    switch_workspace = true;
                }
                "--expected-workspace-key" => {
                    expected_workspace_key = Some(value(&mut args, &arg)?);
                }
                "--tab" => extra_profiles.push(value(&mut args, &arg)?),
                "--focus-mode" | "--fullscreen" | "--always-on-top" => {
                    let flag = match arg.as_str() {
                        "--focus-mode" => &mut window_flags.focus_mode,
                        "--fullscreen" => &mut window_flags.fullscreen,
                        _ => &mut window_flags.always_on_top,
                    };
                    ensure!(!*flag, "Specify {arg} only once");
                    *flag = true;
                }
                "--drop-down-auto-hide" => {
                    ensure!(
                        !drop_down_auto_hide,
                        "Specify --drop-down-auto-hide only once"
                    );
                    drop_down_auto_hide = true;
                }
                "--drop-down" => {
                    ensure!(drop_down.is_none(), "Specify --drop-down only once");
                    drop_down = Some(DropDownHeight::default());
                }
                _ if let Some(height) = arg.strip_prefix("--drop-down=") => {
                    ensure!(drop_down.is_none(), "Specify --drop-down only once");
                    drop_down = Some(height.parse().context("Invalid --drop-down height")?);
                }
                flag if flag == "--window-name" || flag.starts_with("--window-name=") => {
                    ensure!(window_name.is_none(), "Specify --window-name only once");
                    // Shortcuts can carry a user-assigned name beginning with "--".
                    let name = if let Some(literal) = flag.strip_prefix("--window-name=") {
                        literal.to_owned()
                    } else {
                        let name = value(&mut args, &arg)?;
                        ensure!(!name.starts_with("--"), "--window-name requires a name");
                        name
                    };
                    window_name = Some(
                        crate::tabs::TabTitle::try_from(name)
                            .map_err(|error| anyhow::anyhow!("--window-name: {error}"))?,
                    );
                }
                "--summon-key" => {
                    ensure!(summon_key.is_none(), "Specify --summon-key only once");
                    summon_key = Some(
                        value(&mut args, &arg)?
                            .parse::<crate::shortcuts::Chord>()
                            .and_then(crate::shortcuts::Chord::validate_summon)
                            .context("Invalid --summon-key")?,
                    );
                }
                "--cols" => cols = Some(value(&mut args, &arg)?.parse::<usize>()?),
                "--rows" => rows = Some(value(&mut args, &arg)?.parse::<usize>()?),
                "--profiles" => profiles_path = Some(value(&mut args, &arg)?.into()),
                "--list-profiles" => list_profiles = true,
                "--paused" => paused = true,
                "--benchmark" => benchmark = true,
                "--smoke-seconds" => smoke_seconds = Some(value(&mut args, &arg)?.parse()?),
                "ssh" => {
                    let target = value(&mut args, &arg)?;
                    profile = None;
                    source = Source::Ssh(SshOptions::from_destination(&target)?);
                }
                "--port" => port = Some(value(&mut args, &arg)?.parse::<u16>()?),
                "--identity" => {
                    ensure!(
                        authentication.is_none(),
                        "choose only one of --identity, --agent-key, and --auth"
                    );
                    authentication = Some(Authentication::identity(value(&mut args, &arg)?, None));
                }
                "--agent-key" => {
                    ensure!(
                        authentication.is_none(),
                        "choose only one of --identity, --agent-key, and --auth"
                    );
                    authentication = Some(Authentication::AgentKey {
                        agent_fingerprint: value(&mut args, &arg)?.parse()?,
                    });
                }
                "--certificate" => {
                    ensure!(certificate.is_none(), "specify --certificate only once");
                    certificate = Some(PathBuf::from(value(&mut args, &arg)?));
                }
                "--agent-pipe" => {
                    ensure!(agent_pipe.is_none(), "specify --agent-pipe only once");
                    agent_pipe = Some(value(&mut args, &arg)?.parse::<AgentPipe>()?);
                }
                "--auth" => {
                    ensure!(
                        authentication.is_none(),
                        "choose only one of --identity, --agent-key, and --auth"
                    );
                    authentication = Some(match value(&mut args, &arg)?.as_str() {
                        "none" => Authentication::None,
                        "agent" => Authentication::Agent,
                        "password" => Authentication::Password,
                        "keyboard-interactive" => Authentication::KeyboardInteractive,
                        other => bail!(
                            "unknown authentication method {other}; use none, agent, password, keyboard-interactive, or --identity KEY"
                        ),
                    });
                }
                "--host-key" => host_key = Some(value(&mut args, &arg)?),
                "--host-key-alias" => {
                    let alias = value(&mut args, &arg)?;
                    validate_host_key_alias(&alias)?;
                    host_key_alias = Some(alias.to_ascii_lowercase());
                }
                _ => bail!("unknown argument: {arg}; use --help"),
            }
        }
        ensure!(
            packet_excerpt_folder.is_none()
                || (diagnostic.is_none()
                    && comparison_paths.is_empty()
                    && capture_reports.syscall.iter().all(Option::is_none)
                    && capture_reports.capture.iter().all(Option::is_none)),
            "--open-packet-excerpts cannot be combined with other diagnostic or report options"
        );
        ensure!(
            diagnostic.is_some() || comparison_paths.is_empty(),
            "--compare-with requires a saved baseline from an --open-* option"
        );
        ensure!(
            triage_stream.is_none() || triage_check.is_some(),
            "--stream requires --check and --line"
        );
        ensure!(
            triage_check.is_none() || diagnostic.is_some(),
            "--check requires --open-triage-report"
        );
        ensure!(
            diagnostic.is_some() || (source_line.is_none() && log_time.is_none()),
            "Choose a saved SSH log for --line or --at-time, or a Linux triage report and --check for --line"
        );
        ensure!(
            diagnostic.is_some() || log_side.is_none(),
            "--side requires --open-health-log-comparison"
        );
        ensure!(
            diagnostic.is_some() || capture_reports.syscall.iter().all(Option::is_none),
            "--working-report and --failing-report require --open-syscall-trace"
        );
        ensure!(
            diagnostic.is_some() || capture_reports.capture.iter().all(Option::is_none),
            "--before-report and --after-report require --open-cpu-profile or --open-packet-capture"
        );
        let diagnostic = diagnostic
            .map(|before| {
                DiagnosticLaunch::from_paths(before, comparison_paths, capture_reports)?
                    .with_source_position(
                        triage_check.as_deref(),
                        triage_stream.as_deref(),
                        source_line,
                        log_side,
                        log_time.as_deref(),
                    )
            })
            .transpose()?
            .or_else(|| packet_excerpt_folder.map(DiagnosticLaunch::PacketExcerptFolder));
        let workspace_launch = workspace_name.is_some() || workspace_shortcut.is_some();
        ensure!(
            workspace_selection.is_full() || (workspace_name.is_some() && !switch_workspace),
            "--tab-index and --skip-ssh-commands require an explicit --workspace NAME"
        );
        if drop_down_auto_hide {
            drop_down.get_or_insert_with(DropDownHeight::default);
        }
        ensure!(
            window_flags == WindowFlags::default() || !(benchmark || list_profiles),
            "--focus-mode, --fullscreen and --always-on-top require a GUI window"
        );
        ensure!(
            !window_flags.fullscreen || drop_down.is_none(),
            "Choose either fullscreen or drop-down mode"
        );
        ensure!(
            !window_flags.fullscreen || (cols.is_none() && rows.is_none()),
            "--fullscreen uses the entire monitor. Omit --cols and --rows."
        );
        ensure!(
            drop_down.is_none() || !(benchmark || list_profiles),
            "--drop-down requires a GUI window"
        );
        ensure!(
            drop_down.is_none() || (cols.is_none() && rows.is_none()),
            "--drop-down uses the monitor work area. Omit --cols and --rows."
        );
        ensure!(
            (window_name.is_none() && summon_key.is_none()) || !(benchmark || list_profiles),
            "--window-name and --summon-key require a GUI window"
        );
        ensure!(
            !workspace_launch || workspace_import.is_none(),
            "Choose a saved workspace or a workspace file to review"
        );
        let workspace_requested = workspace_launch || workspace_import.is_some();
        ensure!(
            expected_profile_key.is_none()
                || (profile.is_some()
                    && primary_sources == 1
                    && !list_profiles
                    && !benchmark
                    && extra_profiles.is_empty()),
            "A Windows profile shortcut requires exactly one --profile"
        );
        let explicit_source =
            primary_sources != 0 || !extra_profiles.is_empty() || directory.is_some();
        ensure!(
            directory.is_none()
                || (primary_sources <= 1
                    && !list_profiles
                    && !benchmark
                    && !workspace_requested
                    && diagnostic.is_none()),
            "--directory requires a single initial shell, optionally followed by --tab profiles"
        );
        ensure!(
            diagnostic.is_none()
                || !(explicit_source || workspace_requested || list_profiles || benchmark),
            "A saved diagnostic launch cannot be combined with a terminal source, workspace, --tab, --list-profiles or --benchmark"
        );
        ensure!(
            !workspace_requested || !(explicit_source || list_profiles || benchmark),
            "{} cannot be combined with a terminal source, --tab, --list-profiles or --benchmark",
            if workspace_import.is_some() {
                "--import-workspace"
            } else {
                "--workspace"
            }
        );
        ensure!(
            !paused
                || (!list_profiles
                    && !workspace_requested
                    && matches!(&source, Source::TimedReplay(_))
                    && profile.is_none()),
            "--paused requires --replay-timed"
        );
        let profiles_path = match profiles_path {
            Some(path) => path,
            None => default_profiles_path()?,
        };
        if paused {
            source = source.start_paused()?;
        }
        if list_profiles {
            let catalog = load_profiles(&profiles_path)?;
            for name in catalog.cli_order() {
                if let Some(shell) = catalog.local.get(name) {
                    println!("{name:16} {} (local)", shell.executable.display());
                } else if let Some(ssh) = catalog.profiles.get(name) {
                    println!(
                        "{name:16} {}@{}:{} ({})",
                        ssh.user,
                        ssh.host,
                        ssh.port,
                        match ssh.authentication {
                            Authentication::None => "none",
                            Authentication::Agent => "agent",
                            Authentication::AgentKey { .. } => "agent-key",
                            Authentication::AgentCertificate { .. } => "agent-certificate",
                            Authentication::Identity { .. } => "identity",
                            Authentication::Password => "password",
                            Authentication::WindowsVault { .. } => "windows-vault",
                            Authentication::KeyboardInteractive => "keyboard-interactive",
                        }
                    );
                }
            }
            return Ok(None);
        }
        let ssh_override = port.is_some()
            || authentication.is_some()
            || certificate.is_some()
            || agent_pipe.is_some()
            || host_key.is_some()
            || host_key_alias.is_some();
        let mut initial_profile = profile.clone().filter(|_| !ssh_override);
        let mut startup_workspace = None;
        if !extra_profiles.is_empty() {
            let profiles = load_profiles(&profiles_path)?;
            for name in &extra_profiles {
                ensure!(profiles.source(name).is_some(), "unknown profile {name}");
            }
        }
        if let Some(name) = profile {
            source = load_profiles(&profiles_path)?
                .source(&name)
                .with_context(|| format!("unknown profile {name}; use --list-profiles"))?;
            if let Some(key) = expected_profile_key {
                ensure!(
                    !ssh_override,
                    "A Windows profile shortcut cannot override SSH settings"
                );
                source.check_profile_shortcut(&name, directory.as_deref(), &key)?;
            }
        } else if directory.is_some() && primary_sources == 0 {
            // An Explorer or command-line folder launch must never inherit an
            // SSH startup profile or a similarly named user-defined profile.
            source = Source::Local(
                LocalOptions::windows_powershell()
                    .context("Windows PowerShell is unavailable. Choose a local --profile.")?,
            );
        } else if !explicit_source
            && !ssh_override
            && diagnostic.is_none()
            && !workspace_requested
            && !benchmark
            && smoke_seconds.is_none()
            && let Ok(profiles) = load_profiles(&profiles_path)
        {
            if let Some(name) = &profiles.startup_profile
                && let Some(startup) = profiles.source(name)
            {
                source = startup;
                initial_profile = Some(name.clone());
            }
            startup_workspace = profiles.startup_workspace;
        }
        if let Source::Ssh(ssh) = &mut source {
            if let Some(port) = port {
                ssh.port = port;
            }
            if let Some(authentication) = authentication {
                ssh.set_authentication(authentication);
            }
            if let Some(path) = certificate {
                match &mut ssh.authentication {
                    Authentication::Identity { certificate, .. } => {
                        *certificate = Some(Box::new(path))
                    }
                    Authentication::AgentCertificate { certificate, .. } => **certificate = path,
                    Authentication::Agent => {
                        ssh.authentication = Authentication::agent_certificate(path, None);
                    }
                    Authentication::AgentKey { agent_fingerprint } => {
                        ssh.authentication = Authentication::agent_certificate(
                            path,
                            Some(agent_fingerprint.clone()),
                        );
                    }
                    _ => bail!("--certificate requires private-key or SSH agent authentication"),
                }
            }
            if let Some(host_key) = host_key {
                ssh.host_key = Some(host_key);
            }
            if let Some(agent_pipe) = agent_pipe {
                ssh.agent_pipe = Some(agent_pipe);
            }
            if let Some(alias) = host_key_alias {
                ssh.host_key_alias = Some(alias);
            }
            ensure!(ssh.port != 0, "SSH port must be nonzero");
            ssh.validate_route()?;
        } else {
            ensure!(
                !ssh_override,
                "SSH options require ssh user@host or --profile NAME"
            );
        }
        if let Some(directory) = directory {
            source = source.with_launch_directory(resolve_launch_directory(directory)?)?;
        }
        if let Source::TimedReplay(path) | Source::PausedReplay(path) = &source {
            let size = crate::recorder::TimedReplay::read_initial_size(path)?;
            // The initial window may be smaller than the recorded terminal grid.
            cols.get_or_insert(size.cols.min(1000));
            rows.get_or_insert(size.rows.min(500));
        } else if let Source::Replay(path) = &source {
            let metadata = path.with_extension("vt.json");
            if metadata.is_file() {
                let metadata: serde_json::Value =
                    serde_json::from_slice(&crate::recorder::read_geometry_file(&metadata)?)
                        .context("reading VT recording geometry")?;
                ensure!(
                    metadata["version"] == 1,
                    "unsupported recording metadata version"
                );
                if cols.is_none() {
                    cols = Some(usize::try_from(
                        metadata["cols"]
                            .as_u64()
                            .context("invalid recording columns")?,
                    )?);
                }
                if rows.is_none() {
                    rows = Some(usize::try_from(
                        metadata["rows"]
                            .as_u64()
                            .context("invalid recording rows")?,
                    )?);
                }
            }
        }
        ensure!(
            cols.is_none_or(|n| (1..=1000).contains(&n)),
            "--cols must be 1..1000"
        );
        ensure!(
            rows.is_none_or(|n| (1..=500).contains(&n)),
            "--rows must be 1..500"
        );
        ensure!(
            expected_workspace_key.is_none() || (switch_workspace && workspace_name.is_some()),
            "--expected-workspace-key requires --switch-workspace"
        );
        Ok(Some(Self {
            source,
            diagnostic,
            workspace: workspace_name,
            workspace_selection,
            workspace_import,
            switch_workspace,
            workspace_shortcut,
            startup_workspace,
            expected_workspace_key,
            benchmark,
            smoke_seconds,
            profiles_path,
            initial_profile,
            extra_profiles,
            window_name,
            window_flags,
            summon_key,
            drop_down,
            drop_down_auto_hide,
            cols,
            rows,
        }))
    }
}

fn launch_file_path(args: &mut impl Iterator<Item = String>, option: &str) -> Result<PathBuf> {
    let path = value(args, option)?;
    std::path::absolute(Path::new(&path))
        .with_context(|| format!("Resolving the {option} file path"))
}

fn value(args: &mut impl Iterator<Item = String>, option: &str) -> Result<String> {
    args.next()
        // A missing argument must never turn a restore restriction into a name or path.
        .filter(|value| !matches!(value.as_str(), "--tab-index" | "--skip-ssh-commands"))
        .ok_or_else(|| anyhow::anyhow!("{option} requires a value"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_views_combine_independent_settings_and_reject_incompatible_layouts() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().copied().map(String::from));
        let plain = parse(&["--demo"]).unwrap().unwrap();
        assert_eq!(plain.window_flags, WindowFlags::default());
        let all = parse(&["--focus-mode", "--demo", "--always-on-top", "--fullscreen"])
            .unwrap()
            .unwrap();
        assert_eq!(plain.source, all.source);
        assert_eq!(
            all.window_flags,
            WindowFlags {
                focus_mode: true,
                fullscreen: true,
                always_on_top: true
            }
        );
        let compact = parse(&[
            "--demo",
            "--focus-mode",
            "--always-on-top",
            "--cols",
            "121",
            "--rows",
            "42",
        ])
        .unwrap()
        .unwrap();
        assert_eq!((compact.cols, compact.rows), (Some(121), Some(42)));
        let docked = parse(&[
            "--demo",
            "--focus-mode",
            "--drop-down=40",
            "--always-on-top",
        ])
        .unwrap()
        .unwrap();
        assert!(docked.window_flags.focus_mode && docked.window_flags.always_on_top);
        assert_eq!(docked.drop_down.unwrap().percent(), 40);
        for flag in ["--fullscreen", "--always-on-top", "--focus-mode"] {
            for other in [flag, "--list-profiles", "--benchmark"] {
                assert!(parse(&[flag, other]).is_err(), "{flag} {other}");
            }
        }
        for conflict in [
            &["--drop-down"][..],
            &["--drop-down-auto-hide"],
            &["--drop-down=60"],
            &["--rows", "30"],
            &["--cols", "90"],
        ] {
            let mut args = vec!["--demo", "--fullscreen"];
            args.extend_from_slice(conflict);
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn auto_hide_requires_explicit_opt_in_and_accepts_either_option_order() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().copied().map(String::from));
        assert!(
            !parse(&["--demo", "--drop-down"])
                .unwrap()
                .unwrap()
                .drop_down_auto_hide
        );
        for (args, percent) in [
            (&["--demo", "--drop-down-auto-hide"][..], 50),
            (&["--drop-down=35", "--drop-down-auto-hide", "--demo"], 35),
            (&["--drop-down-auto-hide", "--drop-down=65", "--demo"], 65),
        ] {
            let options = parse(args).unwrap().unwrap();
            assert!(options.drop_down_auto_hide);
            assert_eq!(options.drop_down.unwrap().percent(), percent);
        }
        assert!(parse(&["--drop-down-auto-hide", "--cols", "82"]).is_err());
        assert!(parse(&["--drop-down-auto-hide", "--drop-down-auto-hide"]).is_err());
    }

    #[test]
    fn drop_down_launch_accepts_a_bounded_work_area_percentage_or_half_by_default() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().copied().map(String::from));
        let plain = parse(&["--demo"]).unwrap().unwrap();
        assert_eq!(plain.drop_down, None);
        let half = parse(&["--drop-down", "--demo"]).unwrap().unwrap();
        assert_eq!(half.drop_down.unwrap().percent(), 50);
        assert_eq!(plain.source, half.source);
        for height in [25, 40, 75, 90] {
            let launch = parse(&[
                "--workspace",
                "Fleet",
                &format!("--drop-down={height}"),
                "--summon-key",
                "Ctrl+Alt+F8",
            ])
            .unwrap()
            .unwrap();
            assert_eq!(launch.drop_down.unwrap().percent(), height);
            assert!(launch.summon_key.is_some());
        }
        for args in [
            &["--demo", "--drop-down="][..],
            &["--demo", "--drop-down=24"],
            &["--demo", "--drop-down=91"],
            &["--demo", "--drop-down=5.5"],
            &["--demo", "--drop-down=+50"],
            &["--demo", "--drop-down=50%"],
            &["--drop-down", "--drop-down=40"],
            &["--drop-down=40", "--drop-down"],
            &["--drop-down", "--rows", "32"],
            &["--cols", "100", "--drop-down=60"],
            &["--drop-down", "--benchmark"],
            &["--list-profiles", "--drop-down"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn window_launch_options_preserve_the_source_and_require_valid_explicit_values() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().copied().map(String::from));
        let ordinary = parse(&["--demo"]).unwrap().unwrap();
        assert!(ordinary.window_name.is_none() && ordinary.summon_key.is_none());
        let named = parse(&[
            "--window-name",
            "Build console",
            "--demo",
            "--summon-key",
            "alt+ctrl+f8",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(ordinary.source, named.source);
        assert_eq!(named.window_name.unwrap().as_str(), "Build console");
        assert_eq!(named.summon_key.unwrap().to_string(), "Ctrl+Alt+F8");
        let workspace = parse(&["--workspace", "Dev", "--window-name", "Pilot"])
            .unwrap()
            .unwrap();
        assert_eq!(workspace.workspace.as_deref(), Some("Dev"));
        assert!(workspace.summon_key.is_none());
        for args in [
            &["--window-name"][..],
            &["--window-name", "--demo"],
            &["--window-name", "bad\nname"],
            &["--window-name", "one", "--window-name", "two"],
            &["--summon-key"],
            &["--summon-key", "Ctrl+T"],
            &["--summon-key", "Ctrl+Alt+F12"],
            &["--summon-key", "Ctrl+F7", "--summon-key", "Ctrl+F8"],
            &["--benchmark", "--summon-key", "Ctrl+F8"],
            &["--list-profiles", "--window-name", "One"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn host_key_alias_is_one_literal_identity_on_the_destination_or_each_hop() {
        for valid in [
            "router",
            "MiXeD.example.",
            "127.0.0.1",
            "fe80::1%12",
            "[2001:db8::1]:2222",
            "[host]:22",
            "[::1]",
            "route+name=3",
            "cluster@blue!node#3|old",
            "[legacy]:blue",
            "%h-%p",
            "none",
        ] {
            assert!(validate_host_key_alias(valid).is_ok(), "{valid:?}");
        }
        for bad in [
            "",
            "prefix,suffix",
            "@revoked",
            "#comment",
            "|1|hash",
            "!inverse",
            "wild*card",
            "wild?",
            "a b",
            "a\nb",
            "a\0b",
        ] {
            assert!(validate_host_key_alias(bad).is_err(), "{bad:?}");
        }
        let ssh = serde_json::json!({"host":"127.0.0.1","user":"pilot","auth":"none"});
        let parse = |value: serde_json::Value| {
            parse_profiles(
                &serde_json::to_vec(&serde_json::json!({"profiles":{"test":value}})).unwrap(),
                Path::new("profiles.json"),
            )
        };
        let old = parse(ssh.clone()).unwrap();
        assert!(old.profiles["test"].host_key_alias.is_none());
        assert!(
            serde_json::to_value(&old.profiles["test"])
                .unwrap()
                .get("host_key_alias")
                .is_none()
        );
        let mut dest = ssh.clone();
        dest["host_key_alias"] = "Cockpit".into();
        let mut hop = ssh;
        hop["host_key_alias"] = "[GATE]:2202".into();
        dest["proxy_jump"] = serde_json::json!([hop]);
        let document = parse(dest.clone()).unwrap();
        let options = &document.profiles["test"];
        assert_eq!(options.host_key_alias.as_deref(), Some("cockpit"));
        assert_eq!(
            SshOptions::from(options.proxy_jump[0].clone())
                .host_key_alias
                .as_deref(),
            Some("[gate]:2202")
        );
        dest["proxy_jump"][0]["host_key_alias"] = "*.example.com".into();
        assert!(parse(dest.clone()).is_err());
        dest["proxy_jump"] = serde_json::json!([]);
        dest["host_key_alias"] = "!host".into();
        assert!(parse(dest).is_err());
    }

    #[test]
    fn ssh_agent_pipes_are_local_and_travel_with_each_endpoint() {
        const GATEWAY: &str = r"\\.\pipe\agent-jump";
        const DESTINATION: &str = r"\\.\pipe\agent-destination";
        for invalid in [
            r"\\server\pipe\relay",
            r"\\?\pipe\alternate",
            r"\\.\pipe\nested\socket",
            r"\\.\pipe\..",
            r"\\.\pipe\",
            "/tmp/agent",
            "$OTHER_AGENT",
        ] {
            assert!(invalid.parse::<AgentPipe>().is_err(), "{invalid}");
        }
        assert_eq!(
            "$SSH_AUTH_SOCK".parse::<AgentPipe>().unwrap().as_str(),
            "SSH_AUTH_SOCK"
        );
        let mut profile = serde_json::json!({
            "host": "destination", "user": "pilot", "auth": "agent", "agent_pipe": DESTINATION,
            "proxy_jump": [{ "host": "jump", "user": "pilot", "auth": "agent", "agent_pipe": GATEWAY }]
        });
        let options: SshOptions = serde_json::from_value(profile.clone()).unwrap();
        assert!(options.validate_route().is_ok());
        assert_eq!(options.agent_pipe.unwrap().as_str(), DESTINATION);
        let hop = SshOptions::from(options.proxy_jump[0].clone());
        assert_eq!(hop.agent_pipe.unwrap().as_str(), GATEWAY);
        profile["proxy_jump"][0]["auth"] = "password".into();
        assert!(
            serde_json::from_value::<SshOptions>(profile)
                .unwrap()
                .validate_route()
                .is_err()
        );

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profiles.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"profiles":{"pilot":{
                "host":"destination","user":"pilot","auth":"agent","agent_pipe":DESTINATION
            }}}))
            .unwrap(),
        )
        .unwrap();
        let parse = |args: &[&str]| {
            Options::parse_from(
                args.iter()
                    .map(|arg| arg.to_string())
                    .chain(["--profiles".into(), path.to_string_lossy().into_owned()]),
            )
        };
        let Source::Ssh(ssh) = parse(&["--profile", "pilot", "--agent-pipe", GATEWAY])
            .unwrap()
            .unwrap()
            .source
        else {
            panic!("expected SSH");
        };
        assert_eq!(ssh.agent_pipe.unwrap().as_str(), GATEWAY);
        let Source::Ssh(ssh) = parse(&["--profile", "pilot", "--auth", "none"])
            .unwrap()
            .unwrap()
            .source
        else {
            panic!("expected SSH");
        };
        assert!(ssh.agent_pipe.is_none());
        assert!(
            parse(&[
                "ssh",
                "pilot@localhost",
                "--auth",
                "password",
                "--agent-pipe",
                GATEWAY
            ])
            .is_err()
        );
    }

    #[test]
    fn explicit_agent_key_requires_and_round_trips_an_openssh_fingerprint() {
        const KEY: &str = "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let expected = Authentication::AgentKey {
            agent_fingerprint: KEY.parse().unwrap(),
        };
        let mut profile = serde_json::json!({
            "host": "destination", "user": "pilot", "auth": "agent-key", "agent_fingerprint": KEY,
            "proxy_jump":[{"host": "jump", "user": "pilot", "auth": "agent-key", "agent_fingerprint": KEY}]
        });
        let decoded: SshOptions = serde_json::from_value(profile.clone()).unwrap();
        assert_eq!(decoded.authentication, expected);
        assert_eq!(decoded.proxy_jump[0].authentication, expected);
        let encoded = serde_json::to_value(&decoded).unwrap();
        assert_eq!(encoded["agent_fingerprint"], KEY);
        assert_eq!(encoded["proxy_jump"][0]["agent_fingerprint"], KEY);

        profile.as_object_mut().unwrap().remove("agent_fingerprint");
        assert!(serde_json::from_value::<SshOptions>(profile.clone()).is_err());
        profile["agent_fingerprint"] = KEY.into();
        profile["proxy_jump"][0]["agent_fingerprint"] = "SHA256:short".into();
        assert!(serde_json::from_value::<SshOptions>(profile).is_err());
        assert!(
            serde_json::from_value::<Authentication>(serde_json::json!({"auth":"agent"})).is_ok()
        );

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profiles.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({"profiles":{"pilot": {
                "host":"localhost","user":"pilot","auth":"password"
            }}}))
            .unwrap(),
        )
        .unwrap();
        let parse = |args: &[&str]| {
            Options::parse_from(
                args.iter()
                    .map(|arg| arg.to_string())
                    .chain(["--profiles".into(), path.to_string_lossy().into_owned()]),
            )
        };
        for base in [["ssh", "pilot@localhost"], ["--profile", "pilot"]] {
            let Source::Ssh(ssh) = parse(&[base[0], base[1], "--agent-key", KEY])
                .unwrap()
                .unwrap()
                .source
            else {
                panic!("expected SSH");
            };
            assert_eq!(ssh.authentication, expected);
        }
        for extra in [["--auth", "agent"], ["--identity", "id"]] {
            assert!(
                parse(&[
                    "ssh",
                    "pilot@localhost",
                    "--agent-key",
                    KEY,
                    extra[0],
                    extra[1]
                ])
                .is_err()
            );
        }
        let Source::Ssh(ssh) = parse(&[
            "ssh",
            "pilot@localhost",
            "--agent-key",
            KEY,
            "--certificate",
            "id-cert.pub",
        ])
        .unwrap()
        .unwrap()
        .source
        else {
            panic!("expected SSH");
        };
        assert_eq!(
            ssh.authentication,
            Authentication::agent_certificate("id-cert.pub", Some(KEY.parse().unwrap()))
        );
        assert!(parse(&["--demo", "--agent-key", KEY]).is_err());
    }

    #[test]
    fn explicitly_configured_user_certificates_follow_identity_path_rules() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profiles.json");
        std::fs::write(&path, br#"{"profiles":{"pilot":{"host":"localhost","user":"pilot",
            "auth":"identity","identity":"id","certificate":"id-cert.pub",
            "proxy_jump":[{"host":"gate","user":"pilot","auth":"identity","identity":"hop","certificate":"hop-cert.pub"}]}}}"#).unwrap();
        let profile = load_profiles(&path)
            .unwrap()
            .profiles
            .remove("pilot")
            .unwrap();
        assert_eq!(
            profile.authentication,
            Authentication::identity(
                directory.path().join("id"),
                Some(directory.path().join("id-cert.pub"))
            )
        );
        assert_eq!(
            profile.proxy_jump[0].authentication,
            Authentication::identity(
                directory.path().join("hop"),
                Some(directory.path().join("hop-cert.pub"))
            )
        );
        let parse = |args: &[&str]| {
            Options::parse_from(
                args.iter()
                    .map(|arg| arg.to_string())
                    .chain(["--profiles".into(), path.to_string_lossy().into_owned()]),
            )
        };
        let options = parse(&[
            "ssh",
            "pilot@localhost",
            "--identity",
            "id",
            "--certificate",
            "cert.pub",
        ])
        .unwrap()
        .unwrap();
        let Source::Ssh(ssh) = options.source else {
            panic!("expected SSH")
        };
        assert_eq!(
            ssh.authentication,
            Authentication::identity("id", Some("cert.pub".into()))
        );
        let replaced = parse(&["--profile", "pilot", "--identity", "unrelated"])
            .unwrap()
            .unwrap();
        let Source::Ssh(ssh) = replaced.source else {
            panic!("expected SSH")
        };
        assert_eq!(
            ssh.authentication,
            Authentication::identity("unrelated", None)
        );
        let Source::Ssh(ssh) = parse(&["ssh", "pilot@localhost", "--certificate", "cert.pub"])
            .unwrap()
            .unwrap()
            .source
        else {
            panic!("expected SSH");
        };
        assert_eq!(
            ssh.authentication,
            Authentication::agent_certificate("cert.pub", None)
        );
        assert!(
            parse(&[
                "ssh",
                "pilot@localhost",
                "--auth",
                "password",
                "--certificate",
                "cert.pub"
            ])
            .is_err()
        );
    }

    #[test]
    fn host_key_alias_cli_preserves_endpoint_and_makes_profile_override_ad_hoc() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        let launch = parse(&[
            "ssh",
            "pilot@localhost",
            "--port",
            "2200",
            "--host-key-alias",
            "DEV",
        ])
        .unwrap()
        .unwrap();
        let Source::Ssh(ssh) = launch.source else {
            panic!("expected SSH")
        };
        assert_eq!(
            (ssh.host.as_str(), ssh.port, ssh.host_key_alias.as_deref()),
            ("localhost", 2200, Some("dev"))
        );
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profiles.json");
        std::fs::write(&path, r#"{"profiles":{"pilot":{"host":"localhost","user":"pilot","auth":"none","host_key_alias":"old"}}}"#).unwrap();
        let launch = parse(&[
            "--profiles",
            path.to_str().unwrap(),
            "--profile",
            "pilot",
            "--host-key-alias",
            "[work]:2233",
        ])
        .unwrap()
        .unwrap();
        assert!(launch.initial_profile.is_none());
        let Source::Ssh(ssh) = launch.source else {
            panic!("expected SSH")
        };
        assert_eq!(ssh.host_key_alias.as_deref(), Some("[work]:2233"));
        assert!(parse(&["ssh", "pilot@localhost", "--host-key-alias", "*"]).is_err());
        assert!(parse(&["--demo", "--host-key-alias", "work"]).is_err());
    }

    #[test]
    fn normalized_menu_and_cli_orders_preserve_their_defaults_without_an_explicit_order() {
        let mut doc = serde_json::json!({"profiles":{
            "Zulu":{"host":"z.test","user":"z","auth":"none"},
            "Alpha":{"host":"a.test","user":"a","auth":"none"},
            "Lima":{"backend":"local","executable":"cmd.exe"}
        }});
        let read = |doc: &serde_json::Value| {
            parse_profiles(
                &serde_json::to_vec(doc).unwrap(),
                Path::new("profiles.json"),
            )
        };
        let default = read(&doc).unwrap();
        assert_eq!(
            default.profile_order,
            default
                .profiles
                .keys()
                .chain(default.local.keys())
                .cloned()
                .collect::<Vec<_>>()
        );
        assert_eq!(
            default.cli_order(),
            default
                .local
                .keys()
                .chain(default.profiles.keys())
                .collect::<Vec<_>>()
        );
        doc["profile_order"] = serde_json::json!(["Lima", "missing", "Zulu", "Lima"]);
        let custom = read(&doc).unwrap();
        assert_eq!(&custom.profile_order[..3], &["Lima", "Zulu", "Alpha"]);
        assert_eq!(
            custom.cli_order(),
            custom.profile_order.iter().collect::<Vec<_>>()
        );
        assert_eq!(custom.profile_order.len(), default.profile_order.len());
        for bad in [serde_json::json!("Lima"), serde_json::json!(["Zulu", 42])] {
            doc["profile_order"] = bad;
            assert!(
                read(&doc)
                    .unwrap_err()
                    .to_string()
                    .contains("profile_order must be an array of profile names")
            );
        }
    }

    #[test]
    fn startup_profile_applies_only_to_implicit_launch_and_falls_back_when_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let mut doc = serde_json::json!({
            "profiles":{
                "Remote":{"host":"ssh.test","user":"pilot","auth":"none"},
                "Local":{"backend":"local","executable":"cmd.exe"}
            },
            "startup_profile":"Remote",
            "startup_workspace":{"legacy":"Original desk"}
        });
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", path.to_str().unwrap()]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
            .unwrap()
            .unwrap()
        };
        std::fs::write(&path, doc.to_string()).unwrap();
        let implicit = parse(&["--cols", "100", "--rows", "30"]);
        assert!(matches!(implicit.source, Source::Ssh(ssh) if ssh.host == "ssh.test"));
        assert_eq!(implicit.initial_profile.as_deref(), Some("Remote"));
        assert_eq!(
            implicit.startup_workspace,
            Some(crate::workspace::WorkspaceIdentity::Legacy(
                "Original desk".into()
            ))
        );
        assert_eq!((implicit.cols, implicit.rows), (Some(100), Some(30)));
        let explicit_profile = parse(&["--profile", "Local"]);
        assert!(matches!(explicit_profile.source, Source::Local(_)));
        assert!(explicit_profile.startup_workspace.is_none());
        for args in [
            &["--demo"][..],
            &["--tab", "Local"],
            &["--workspace", "desk"],
            &["--import-workspace", "shared desk.json"],
            &["--smoke-seconds", "1"],
            &["--benchmark"],
        ] {
            let explicit = parse(args);
            assert_eq!(explicit.source, Source::Demo);
            assert!(explicit.startup_workspace.is_none(), "{args:?}");
        }
        let replay = parse(&["--replay", "sample.vt"]);
        assert_eq!(replay.source, Source::Replay("sample.vt".into()));
        assert!(replay.startup_workspace.is_none());
        for (option, kind) in [
            ("--open-cpu-profile", DiagnosticKind::CpuProfile),
            ("--open-triage-report", DiagnosticKind::TriageReport),
            ("--open-triage-batch", DiagnosticKind::TriageBatch),
            (
                "--open-triage-comparison",
                DiagnosticKind::TriageComparisonBundle,
            ),
            (
                "--open-deployment-evidence",
                DiagnosticKind::DeploymentEvidence,
            ),
            (
                "--open-deployment-comparison",
                DiagnosticKind::DeploymentComparisonBundle,
            ),
            ("--open-health-snapshot", DiagnosticKind::HealthSnapshot),
            (
                "--open-group-health-report",
                DiagnosticKind::GroupHealthReport,
            ),
            (
                "--open-group-health-check",
                DiagnosticKind::GroupHealthCheck,
            ),
            (
                "--open-group-health-watch-comparison",
                DiagnosticKind::GroupHealthWatchComparison,
            ),
            (
                "--open-health-handles",
                DiagnosticKind::HealthProcessHandles,
            ),
            (
                "--open-health-process-storage-history",
                DiagnosticKind::HealthProcessStorageHistory,
            ),
            (
                "--open-health-process-storage-comparison",
                DiagnosticKind::HealthProcessStorageComparison,
            ),
            (
                "--open-health-process-memory-comparison",
                DiagnosticKind::HealthProcessMemoryComparison,
            ),
            (
                "--open-health-process-memory-history-comparison",
                DiagnosticKind::HealthProcessMemoryHistoryComparison,
            ),
            ("--open-health-comparison", DiagnosticKind::HealthComparison),
            ("--open-health-history", DiagnosticKind::HealthHistory),
            (
                "--open-health-oom-evidence",
                DiagnosticKind::HealthOomEvidence,
            ),
            ("--open-health-log", DiagnosticKind::HealthLog),
            ("--open-file-comparison", DiagnosticKind::FileComparison),
            (
                "--open-health-log-comparison",
                DiagnosticKind::HealthLogComparison,
            ),
            (
                "--open-health-history-comparison",
                DiagnosticKind::HealthHistoryComparison,
            ),
            ("--open-packet-capture", DiagnosticKind::PacketCapture),
            ("--open-syscall-trace", DiagnosticKind::SyscallTrace),
        ] {
            let launch = parse(&[option, "saved diagnostic.42"]);
            assert_eq!(launch.initial_profile, None);
            assert_eq!(launch.source, Source::Demo);
            assert!(launch.startup_workspace.is_none());
            let diagnostic = launch.diagnostic.expect("saved diagnostic launch");
            assert_eq!(
                diagnostic.is_comparison(),
                kind == DiagnosticKind::GroupHealthCheck || !kind.supports_comparison(),
                "{option}",
            );
            let DiagnosticLaunch::Open(artifact) = diagnostic else {
                panic!("Expected to open {kind:?}");
            };
            assert_eq!(artifact.kind, kind);
            assert_eq!(
                artifact.paths,
                [std::path::absolute("saved diagnostic.42").unwrap()]
            );
        }

        let setup = parse(&["--open-group-health-rollout-setup", "setup.json"]);
        assert_eq!(setup.source, Source::Demo);
        assert!(setup.initial_profile.is_none());
        let setup = setup.diagnostic.unwrap();
        assert!(!setup.is_comparison());
        assert!(matches!(setup, DiagnosticLaunch::Open(Artifact {
            kind: DiagnosticKind::GroupHealthRolloutSetup,
            paths
        }) if paths == [std::path::absolute("setup.json").unwrap()]));

        let batches = parse(&[
            "--open-triage-batch",
            "before/summary.json",
            "--compare-with",
            "after/summary.json",
        ]);
        assert!(batches.initial_profile.is_none() && batches.startup_workspace.is_none());
        assert!(
            matches!(batches.diagnostic, Some(DiagnosticLaunch::Compare { before, after })
            if before.kind == DiagnosticKind::TriageBatch && after.kind == before.kind
                && before.paths == [std::path::absolute("before/summary.json").unwrap()]
                && after.paths == [std::path::absolute("after/summary.json").unwrap()])
        );
        let watch = parse(&["--open-group-health-watch", "watch.json"]);
        let diagnostic = watch.diagnostic.unwrap();
        assert!(!diagnostic.is_comparison());
        assert!(matches!(diagnostic, DiagnosticLaunch::Open(Artifact {
            kind: DiagnosticKind::GroupHealthWatch,
            paths
        }) if paths == [std::path::absolute("watch.json").unwrap()]));
        let watch_pair = parse(&[
            "--open-group-health-watch",
            "before-watch.json",
            "--compare-with",
            "after-watch.json",
        ]);
        assert!(matches!(
            watch_pair.diagnostic,
            Some(DiagnosticLaunch::Compare { before, after })
                if before.kind == DiagnosticKind::GroupHealthWatch
                    && before.paths == [std::path::absolute("before-watch.json").unwrap()]
                    && after.paths == [std::path::absolute("after-watch.json").unwrap()]
        ));

        let memory = parse(&["--open-health-process-memory", "memory.json"]);
        assert_eq!(memory.initial_profile, None);
        assert!(memory.startup_workspace.is_none());
        let diagnostic = memory.diagnostic.unwrap();
        assert!(!diagnostic.is_comparison());
        assert!(matches!(diagnostic, DiagnosticLaunch::Open(Artifact {
            kind: DiagnosticKind::HealthProcessMemory,
            paths
        }) if paths == [std::path::absolute("memory.json").unwrap()]));
        let history = parse(&[
            "--open-health-process-memory-history",
            "memory history.json",
        ]);
        assert!(history.initial_profile.is_none() && history.startup_workspace.is_none());
        let diagnostic = history.diagnostic.unwrap();
        assert!(!diagnostic.is_comparison());
        assert!(matches!(diagnostic, DiagnosticLaunch::Open(Artifact {
            kind: DiagnosticKind::HealthProcessMemoryHistory,
            paths
        }) if paths == [std::path::absolute("memory history.json").unwrap()]));
        let histories = parse(&[
            "--open-health-process-memory-history",
            "memory history.json",
            "--compare-with",
            "later history.json",
        ])
        .diagnostic
        .unwrap();
        let DiagnosticLaunch::Compare { before, after } = histories else {
            panic!("Expected a process memory history comparison");
        };
        assert_eq!(before.kind, DiagnosticKind::HealthProcessMemoryHistory);
        assert_eq!(after.kind, before.kind);
        assert_eq!(
            before.paths,
            [std::path::absolute("memory history.json").unwrap()]
        );
        assert_eq!(
            after.paths,
            [std::path::absolute("later history.json").unwrap()]
        );
        let pair = parse(&[
            "--open-health-process-memory",
            "memory.json",
            "--compare-with",
            "later.json",
        ])
        .diagnostic
        .unwrap();
        assert!(pair.is_comparison());
        let DiagnosticLaunch::Compare { before, after } = pair else {
            panic!("Expected a process memory comparison");
        };
        assert_eq!(before.kind, DiagnosticKind::HealthProcessMemory);
        assert_eq!(after.kind, before.kind);
        assert_eq!(before.paths, [std::path::absolute("memory.json").unwrap()]);
        assert_eq!(after.paths, [std::path::absolute("later.json").unwrap()]);

        doc["startup_profile"] = "Local".into();
        std::fs::write(&path, doc.to_string()).unwrap();
        assert!(matches!(parse(&[]).source, Source::Local(_)));
        doc["startup_profile"] = "unavailable".into();
        std::fs::write(&path, doc.to_string()).unwrap();
        let no_fallback = parse(&[]);
        assert_eq!(no_fallback.source, Source::Demo);
        assert!(no_fallback.startup_workspace.is_some());
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(parse(&[]).source, Source::Demo);
    }

    #[test]
    fn diagnostic_launch_preserves_split_order_and_rejects_conflicting_sources() {
        let flag = "--open-syscall-trace";
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let launch = parse(&[flag, "run.98", flag, "run.32"]).unwrap().unwrap();
        let Some(DiagnosticLaunch::Open(artifact)) = launch.diagnostic else {
            panic!("Expected a saved trace")
        };
        assert_eq!(
            artifact.paths,
            ["run.98", "run.32"].map(|path| std::path::absolute(path).unwrap())
        );
        for args in [
            &[flag][..],
            &[flag, ""],
            &[flag, "run.32", "--open-cpu-profile", "report.folded"],
            &[
                "--open-triage-report",
                "before.json",
                "--open-triage-report",
                "after.json",
            ],
            &["--profile", "Remote", flag, "run.32"],
            &[flag, "run.32", "--tab", "Remote"],
            &["--switch-workspace", "admin", flag, "run.32"],
            &[flag, "run.32", "--demo"],
            &[flag, "run.32", "--benchmark"],
            &["--replay", "session.vt", flag, "run.32"],
            &[flag, "run.32", "--list-profiles"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        let oversized = [flag, "run.32"].repeat(DiagnosticKind::SyscallTrace.max_paths() + 1);
        assert!(parse(&oversized).is_err());
    }

    #[test]
    fn packet_excerpt_launch_accepts_one_folder_and_no_other_diagnostic_source() {
        let open = "--open-packet-excerpts";
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let options = parse(&[open, "copied packet pair"]).unwrap().unwrap();
        assert_eq!(options.initial_profile, None);
        let launch = options.diagnostic.unwrap();
        assert_eq!(launch.kind(), DiagnosticKind::PacketCapture);
        assert!(launch.is_comparison());
        assert_eq!(
            launch,
            DiagnosticLaunch::PacketExcerptFolder(
                std::path::absolute("copied packet pair").unwrap()
            )
        );
        for invalid in [
            &[open][..],
            &[open, ""],
            &[open, "pair", open, "another pair"],
            &["--open-packet-capture", "before.pcap", open, "pair"],
            &[open, "pair", "--compare-with", "after.pcap"],
            &[open, "pair", "--before-report", "before.json"],
            &[open, "pair", "--profile", "Local"],
        ] {
            assert!(parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn startup_diagnostics_pair_capture_reports_with_their_trace() {
        let open = "--open-syscall-trace";
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let launch = parse(&[
            open,
            "before.strace",
            "--working-report",
            "before report.json",
            "--compare-with",
            "after.strace",
            "--failing-report",
            "after report.json",
        ])
        .unwrap()
        .unwrap();
        let Some(DiagnosticLaunch::SyscallWithReports {
            before,
            after: Some(after),
        }) = launch.diagnostic
        else {
            panic!("Expected a syscall comparison with capture reports");
        };
        assert_eq!(
            before.paths,
            [std::path::absolute("before.strace").unwrap()]
        );
        assert_eq!(
            before,
            TraceInput::new(
                vec![std::path::absolute("before.strace").unwrap()],
                Some(std::path::absolute("before report.json").unwrap()),
            )
        );
        assert_eq!(
            after,
            TraceInput::new(
                vec![std::path::absolute("after.strace").unwrap()],
                Some(std::path::absolute("after report.json").unwrap()),
            )
        );
        let standalone = parse(&[open, "before.strace", "--working-report", "before.json"])
            .unwrap()
            .unwrap();
        assert!(matches!(
            standalone.diagnostic,
            Some(DiagnosticLaunch::SyscallWithReports { after: None, .. })
        ));

        for args in [
            &["--working-report", "before.json"][..],
            &[
                "--open-cpu-profile",
                "before.folded",
                "--working-report",
                "before.json",
            ],
            &[open, "before.strace", "--failing-report", "after.json"],
            &[
                open,
                "before.strace",
                open,
                "another.strace",
                "--working-report",
                "before.json",
            ],
            &[
                open,
                "before.strace",
                "--compare-with",
                "after.strace",
                "--compare-with",
                "another.strace",
                "--failing-report",
                "after.json",
            ],
            &[
                open,
                "before.strace",
                "--working-report",
                "before.json",
                "--working-report",
                "another.json",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        let raw = Artifact {
            kind: DiagnosticKind::SyscallTrace,
            paths: before.paths,
        };
        assert!(
            DiagnosticLaunch::from_paths(
                raw,
                Vec::new(),
                DiagnosticReports {
                    syscall: [Some("relative.json".into()), None],
                    ..DiagnosticReports::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn startup_opens_one_ssh_log_at_an_original_line_number() -> Result<()> {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let options = parse(&["--line", "1015", "--open-health-log", "journal.txt"])?
            .context("Missing startup options")?;
        let launch = options.diagnostic.context("Missing diagnostic launch")?;
        assert_eq!(launch.kind(), DiagnosticKind::HealthLog);
        assert!(!launch.is_comparison());
        let DiagnosticLaunch::HealthLogAt {
            path,
            location: LogLocation::Line(line),
        } = launch
        else {
            panic!("Expected a saved log at a line");
        };
        assert_eq!(line.get(), 1015);
        assert_eq!(path, std::path::absolute("journal.txt")?);
        for args in [
            &["--line", "1015"][..],
            &["--open-health-log", "journal.txt", "--line", "0"],
            &["--open-health-history", "report.json", "--line", "1"],
            &[
                "--open-health-log",
                "before.txt",
                "--compare-with",
                "after.txt",
                "--line",
                "1",
            ],
            &[
                "--open-health-log",
                "journal.txt",
                "--line",
                "1",
                "--line",
                "2",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn startup_opens_a_triage_check_or_an_original_stream_line() -> Result<()> {
        use crate::triage_search::Stream;
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let open = "--open-triage-report";
        let report = "test report.json";
        for (extra, stream, line) in [
            (&[][..], Stream::Stdout, None),
            (&["--line", "161"], Stream::Stdout, Some(161)),
            (
                &["--stream", "stderr", "--line", "3"],
                Stream::Stderr,
                Some(3),
            ),
        ] {
            let args = [extra, &["--check", "pidstat", open, report]].concat();
            let launch = parse(&args)?
                .context("Missing startup options")?
                .diagnostic
                .context("Missing triage launch")?;
            assert_eq!(launch.kind(), DiagnosticKind::TriageReport);
            assert!(!launch.is_comparison());
            let DiagnosticLaunch::TriageAt { path, location } = launch else {
                panic!("Expected a positioned Linux triage report");
            };
            assert_eq!(path, std::path::absolute(report)?);
            assert_eq!(location.check, "pidstat");
            assert_eq!(location.stream, stream);
            assert_eq!(location.line.map(NonZeroUsize::get), line);
        }
        for args in [
            &["--check", "pidstat"][..],
            &[open, report, "--line", "1"],
            &[open, report, "--stream", "stdout", "--line", "1"],
            &[open, report, "--check", "unknown"],
            &[open, report, "--check", "top", "--line", "0"],
            &[open, report, "--check", "top", "--check", "free"],
            &[open, report, "--check", "top", "--side", "after"],
            &[
                open,
                report,
                "--check",
                "top",
                "--at-time",
                "2025-01-01T00:00:00Z",
            ],
            &[open, report, "--check", "top", "--stream", "stdout"],
            &[
                open, report, "--check", "top", "--line", "1", "--stream", "other",
            ],
            &[
                open, report, "--check", "top", "--line", "1", "--stream", "stdout", "--stream",
                "stderr",
            ],
            &[
                open,
                report,
                "--compare-with",
                "after.json",
                "--check",
                "top",
            ],
            &["--open-health-log", "log.txt", "--check", "top"],
            &[
                "--open-triage-comparison",
                "comparison.w11triage",
                "--check",
                "top",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn startup_opens_an_archived_log_by_saved_side() -> Result<()> {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let archive = "--open-health-log-comparison";
        let path = "pair.w11log";
        for (role, side, extra, location) in [
            ("before", LogSide::Before, &[][..], None),
            (
                "after",
                LogSide::After,
                &["--line", "42"],
                NonZeroUsize::new(42).map(LogLocation::Line),
            ),
            (
                "before",
                LogSide::Before,
                &["--at-time", "2026-10-05T01:30:00-07:00"],
                Some(LogLocation::Time("2026-10-05T08:30:00Z".parse()?)),
            ),
        ] {
            let mut args = vec!["--side", role, archive, path];
            args.extend_from_slice(extra);
            let launch = parse(&args)?
                .and_then(|o| o.diagnostic)
                .context("Missing launch")?;
            assert_eq!(launch.kind(), DiagnosticKind::HealthLogComparison);
            assert!(launch.is_comparison());
            assert_eq!(
                launch,
                DiagnosticLaunch::ArchivedHealthLog {
                    path: std::path::absolute(path)?,
                    side,
                    location,
                }
            );
        }
        for args in [
            &["--side", "before"][..],
            &["--open-health-log", "journal.txt", "--side", "after"],
            &[archive, path, "--line", "4"],
            &[archive, path, "--side", "left"],
            &[archive, path, "--side", "before", "--side", "after"],
            &[
                archive,
                path,
                "--side",
                "before",
                "--line",
                "2",
                "--at-time",
                "2026-10-05T08:30:00Z",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn startup_opens_one_ssh_log_at_an_absolute_time() -> Result<()> {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let time = "2026-11-01T01:30:00.25-07:00";
        let launch = parse(&["--open-health-log", "journal.txt", "--at-time", time])?
            .and_then(|options| options.diagnostic)
            .context("Missing timed log launch")?;
        let DiagnosticLaunch::HealthLogAt {
            path,
            location: LogLocation::Time(instant),
        } = launch
        else {
            panic!("Expected a saved log at a timestamp");
        };
        assert_eq!(path, std::path::absolute("journal.txt")?);
        assert_eq!(
            instant,
            DateTime::parse_from_rfc3339("2026-11-01T08:30:00.25Z")?.to_utc()
        );
        for args in [
            &["--at-time", time][..],
            &["--open-health-log", "journal.txt", "--at-time", "tomorrow"],
            &[
                "--open-health-log",
                "journal.txt",
                "--at-time",
                time,
                "--line",
                "1",
            ],
            &[
                "--open-health-log",
                "before.txt",
                "--compare-with",
                "after.txt",
                "--at-time",
                time,
            ],
            &[
                "--open-health-log",
                "journal.txt",
                "--at-time",
                time,
                "--at-time",
                time,
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn startup_diagnostics_pair_cpu_reports_with_their_profiles() {
        let open = "--open-cpu-profile";
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let launch = parse(&[
            "--before-report",
            "before report.json",
            open,
            "before.folded",
            "--compare-with",
            "after.folded",
            "--after-report",
            "after report.json",
        ])
        .unwrap()
        .unwrap()
        .diagnostic
        .unwrap();
        assert_eq!(launch.kind(), DiagnosticKind::CpuProfile);
        assert!(launch.is_comparison());
        let files = |path, report| CaptureFiles {
            path: std::path::absolute(path).unwrap(),
            report: Some(std::path::absolute(report).unwrap()),
        };
        assert_eq!(
            launch,
            DiagnosticLaunch::CpuWithReports {
                before: files("before.folded", "before report.json"),
                after: Some(files("after.folded", "after report.json")),
            }
        );
        for args in [
            &["--before-report", "before.json"][..],
            &[open, "before.folded", "--after-report", "after.json"],
            &[
                open,
                "before.folded",
                "--before-report",
                "first.json",
                "--before-report",
                "second.json",
            ],
            &[
                "--open-syscall-trace",
                "working.strace",
                "--before-report",
                "before.json",
                "--working-report",
                "working.json",
            ],
            &[
                "--open-triage-report",
                "triage.json",
                "--before-report",
                "before.json",
            ],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        let raw = Artifact {
            kind: DiagnosticKind::CpuProfile,
            paths: vec![std::path::absolute("before.folded").unwrap()],
        };
        let error = DiagnosticLaunch::from_paths(
            raw,
            Vec::new(),
            DiagnosticReports {
                capture: [Some("relative.json".into()), None],
                ..DiagnosticReports::default()
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Supply absolute capture report paths");
    }

    #[test]
    fn packet_launch_pairs_a_report_with_each_requested_capture() {
        let parse = |arguments: &[&str]| {
            Options::parse_from(
                [
                    "--profiles",
                    "profiles.json",
                    "--open-packet-capture",
                    "before.pcap",
                ]
                .into_iter()
                .chain(arguments.iter().copied())
                .map(str::to_owned),
            )
        };
        let launch = parse(&[
            "--compare-with",
            "after.pcapng",
            "--after-report",
            "after report.json",
        ])
        .unwrap()
        .unwrap()
        .diagnostic
        .unwrap();
        assert_eq!(launch.kind(), DiagnosticKind::PacketCapture);
        assert!(launch.is_comparison());
        assert_eq!(
            launch,
            DiagnosticLaunch::PacketWithReports {
                before: CaptureFiles {
                    path: std::path::absolute("before.pcap").unwrap(),
                    report: None,
                },
                after: Some(CaptureFiles {
                    path: std::path::absolute("after.pcapng").unwrap(),
                    report: Some(std::path::absolute("after report.json").unwrap()),
                }),
            },
        );
        assert!(parse(&["--after-report", "after.json"]).is_err());
        assert!(parse(&["--working-report", "working.json"]).is_err());
    }

    #[test]
    fn diagnostic_comparisons_preserve_each_side_and_require_compatible_inputs() {
        let open = "--open-syscall-trace";
        let compare = "--compare-with";
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let launch = parse(&[
            compare, "fail.79", open, "work.42", open, "work.41", compare, "fail.78",
        ])
        .unwrap()
        .unwrap();
        let Some(DiagnosticLaunch::Compare { before, after }) = launch.diagnostic else {
            panic!("Expected a saved comparison");
        };
        assert_eq!(before.kind, DiagnosticKind::SyscallTrace);
        assert_eq!(after.kind, before.kind);
        assert_eq!(
            before.paths,
            ["work.42", "work.41"].map(|p| std::path::absolute(p).unwrap())
        );
        assert_eq!(
            after.paths,
            ["fail.79", "fail.78"].map(|p| std::path::absolute(p).unwrap())
        );
        let packet = parse(&[
            "--open-packet-capture",
            "before.pcap",
            compare,
            "after.pcapng",
        ])
        .unwrap()
        .unwrap();
        let Some(DiagnosticLaunch::Compare { before, after }) = packet.diagnostic else {
            panic!("Expected a packet capture comparison");
        };
        assert_eq!(before.kind, DiagnosticKind::PacketCapture);
        assert_eq!(after.kind, before.kind);
        assert_eq!(before.paths, [std::path::absolute("before.pcap").unwrap()]);
        assert_eq!(after.paths, [std::path::absolute("after.pcapng").unwrap()]);
        for (flag, kind, extension) in [
            (
                "--open-group-health-check",
                DiagnosticKind::GroupHealthCheck,
                "json",
            ),
            (
                "--open-health-snapshot",
                DiagnosticKind::HealthSnapshot,
                "json",
            ),
            (
                "--open-health-history",
                DiagnosticKind::HealthHistory,
                "json",
            ),
            (
                "--open-health-oom-evidence",
                DiagnosticKind::HealthOomEvidence,
                "w11oom",
            ),
        ] {
            let before_name = format!("before.{extension}");
            let after_name = format!("after.{extension}");
            let health = parse(&[flag, &before_name, compare, &after_name])
                .unwrap()
                .unwrap();
            let Some(DiagnosticLaunch::Compare { before, after }) = health.diagnostic else {
                panic!("Expected an SSH Health comparison for {flag}");
            };
            assert_eq!(before.kind, kind);
            assert_eq!(after.kind, before.kind);
            assert_eq!(before.paths, [std::path::absolute(before_name).unwrap()]);
            assert_eq!(after.paths, [std::path::absolute(after_name).unwrap()]);
        }
        for args in [
            &[compare, "after.folded"][..],
            &["--open-cpu-profile", "before.folded", compare],
            &[
                "--open-health-comparison",
                "comparison.json",
                compare,
                "after.json",
            ],
            &[
                "--open-group-health-rollout-setup",
                "setup.json",
                compare,
                "after.json",
            ],
            &[
                "--open-packet-capture",
                "before.pcap",
                compare,
                "after.pcap",
                compare,
                "extra.pcapng",
            ],
            &[
                "--open-triage-report",
                "before.json",
                compare,
                "after.json",
                compare,
                "extra.json",
            ],
            &[open, "work.42", compare, "fail.78", "--profile", "Remote"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        let mut oversized = vec![open, "work.42"];
        oversized.extend([compare, "fail.78"].repeat(DiagnosticKind::SyscallTrace.max_paths() + 1));
        assert!(parse(&oversized).is_err());
    }

    #[test]
    fn direct_workspace_launch_selects_saved_tabs_and_skips_commands_independently() {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
            .unwrap()
            .unwrap()
        };
        let plain = parse(&["--workspace", "Fleet Ops"]);
        assert!(plain.workspace_selection.is_full());
        let first = parse(&["--workspace", "Fleet Ops", "--tab-index", "0"]);
        assert_eq!(first.workspace_selection.tab_index, Some(0));
        assert!(!first.workspace_selection.skip_ssh_commands);
        let shells = parse(&["--workspace", "Fleet Ops", "--skip-ssh-commands"]);
        assert_eq!(shells.workspace_selection.tab_index, None);
        assert!(shells.workspace_selection.skip_ssh_commands);
        let last = parse(&[
            "--skip-ssh-commands",
            "--tab-index",
            "63",
            "--workspace",
            "Fleet Ops",
        ]);
        assert_eq!(last.workspace.as_deref(), Some("Fleet Ops"));
        assert_eq!(last.workspace_selection.tab_index, Some(63));
        assert!(last.workspace_selection.skip_ssh_commands);
        assert!(!last.switch_workspace);
        assert!(last.startup_workspace.is_none());
    }

    #[test]
    fn workspace_restore_flags_require_an_explicit_workspace_and_unambiguous_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        std::fs::write(
            &path,
            br#"{"profiles":{},"startup_workspace":{"legacy":"Desk"}}"#,
        )
        .unwrap();
        let parse = |line: &str| {
            Options::parse_from(
                ["--profiles", path.to_str().unwrap()]
                    .into_iter()
                    .chain(line.split_whitespace())
                    .map(str::to_owned),
            )
        };
        assert!(parse("").unwrap().unwrap().startup_workspace.is_some());
        for mode in [
            "",
            "--switch-workspace Desk",
            "--switch-workspace-id legacy:Desk",
            "--import-workspace desk.json",
            "--profile Desk",
            "--demo",
            "--open-cpu-profile saved.json",
            "--list-profiles",
            "--benchmark",
        ] {
            for flag in ["--tab-index 0", "--skip-ssh-commands"] {
                let args = format!("{mode} {flag}");
                let error = parse(&args).unwrap_err().to_string();
                assert!(error.contains("explicit --workspace"), "{args}: {error}");
            }
        }
        for args in [
            "--workspace Desk --tab-index",
            "--workspace Desk --tab-index -1",
            "--workspace Desk --tab-index 64",
            "--workspace Desk --tab-index first",
            "--workspace Desk --tab-index 1 --tab-index 1",
            "--workspace Desk --skip-ssh-commands --skip-ssh-commands",
            "--workspace Desk --skip-ssh-commands false",
            "--workspace Desk --tab-index 0 --tab Prod",
            "--workspace Desk --skip-ssh-commands --import-workspace desk.json",
            "--workspace Desk --skip-ssh-commands --switch-workspace Desk",
            "--workspace --skip-ssh-commands",
            "--workspace --tab-index",
            "--workspace Desk --profiles --skip-ssh-commands",
            "--import-workspace --skip-ssh-commands",
        ] {
            assert!(parse(args).is_err(), "{args}");
        }
    }

    #[test]
    fn a_workspace_shortcut_selects_one_valid_saved_identity() {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "profiles.json"]
                    .iter()
                    .chain(args)
                    .map(|arg| arg.to_string()),
            )
        };
        let flag = "--switch-workspace-id";
        let id = "f8758c134c514a74bbe026f13a9916ca";
        let options = parse(&[flag, id]).unwrap().unwrap();
        assert_eq!(
            options.workspace_shortcut,
            Some(crate::workspace::WorkspaceIdentity::Unique(id.into()))
        );
        assert!(options.workspace.is_none());
        assert!(options.switch_workspace);
        assert!(matches!(options.source, Source::Demo));
        for args in [
            vec![flag, "invalid"],
            vec![flag, "legacy:"],
            vec![flag, id, flag, id],
            vec!["--workspace", "Desk", flag, id],
            vec![flag, id, "--switch-workspace", "Desk"],
            vec![flag, id, "--expected-workspace-key", "key"],
            vec![flag, id, "--demo"],
            vec![flag, id, "--list-profiles"],
            vec![flag, id, "--benchmark"],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn direct_workspace_review_resolves_a_path_and_rejects_other_launch_sources() {
        let parse = |args: &[&str]| {
            Options::parse_from(
                ["--profiles", "fixture-profiles.json"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(str::to_owned),
            )
        };
        let options = parse(&["--import-workspace", "shared desk.json"])
            .unwrap()
            .unwrap();
        assert_eq!(
            options.workspace_import,
            Some(std::path::absolute("shared desk.json").unwrap())
        );
        assert_eq!(options.source, Source::Demo);
        assert!(options.initial_profile.is_none());
        assert!(parse(&["--import-workspace"]).is_err());
        for args in [
            &["--workspace", "named"][..],
            &["--switch-workspace", "named"],
            &["--switch-workspace-id", "legacy:named"],
            &["--import-workspace", "another.json"],
            &["--open-cpu-profile", "capture.folded"],
            &["--profile", "Default"],
            &["--replay", "capture.vt"],
            &["--tab", "Default"],
            &["--list-profiles"],
            &["--benchmark"],
        ] {
            let args: Vec<_> = ["--import-workspace", "shared desk.json"]
                .into_iter()
                .chain(args.iter().copied())
                .collect();
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn a_workspace_is_the_only_launch_source_and_overridden_profiles_are_ad_hoc() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        assert!(parse(&["--workspace", "desk", "--expected-workspace-key", "key"]).is_err());
        let guarded = parse(&[
            "--switch-workspace",
            "desk",
            "--expected-workspace-key",
            "key",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(guarded.expected_workspace_key.as_deref(), Some("key"));
        for source in [
            vec!["--demo"],
            vec!["--profile", "root"],
            vec!["--tab", "root"],
            vec!["ssh", "alice@localhost"],
        ] {
            let mut args = vec!["--workspace", "desk"];
            args.extend(source);
            assert!(
                parse(&args)
                    .unwrap_err()
                    .to_string()
                    .contains("--workspace cannot")
            );
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("profiles.json");
        std::fs::write(&path, include_str!("../profiles.json")).unwrap();
        let mut args = vec!["--profiles", path.to_str().unwrap(), "--profile", "root"];
        assert_eq!(
            parse(&args).unwrap().unwrap().initial_profile.as_deref(),
            Some("root")
        );
        args.extend(["--port", "2222"]);
        let launch = parse(&args).unwrap().unwrap();
        assert!(launch.initial_profile.is_none());
        assert!(matches!(launch.source, Source::Ssh(ssh) if ssh.port == 2222));
    }

    #[test]
    fn remote_extensions_follow_game_profiles_with_explicit_overrides() {
        let mut options = PlayerOptions::default();
        assert!(!options.sync_assets_enabled() && !options.remote_sounds_enabled());
        options.game_mode = true;
        assert!(options.sync_assets_enabled() && options.remote_sounds_enabled());
        options.sync_assets = Some(false);
        options.remote_sounds = Some(false);
        assert!(!options.sync_assets_enabled() && !options.remote_sounds_enabled());
        options.game_mode = false;
        options.sync_assets = Some(true);
        options.remote_sounds = Some(true);
        assert!(options.sync_assets_enabled() && options.remote_sounds_enabled());
    }
    #[test]
    fn profile_paths_are_relative_to_config_and_games_never_offer_keys() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("profiles.json");
        std::fs::write(&config, include_str!("../profiles.json")).unwrap();
        let profiles = load_profiles(&config).unwrap().profiles;
        assert_eq!(
            profiles["root"].authentication,
            Authentication::identity(directory.path().join("hostinger"), None)
        );
        for (name, port) in [("play-6789", 6789), ("play-6792", 6792)] {
            assert_eq!(profiles[name].authentication, Authentication::None);
            assert_eq!(profiles[name].port, port);
            assert_eq!(profiles[name].user, "play");
            assert!(
                !profiles[name].player.alternate_scroll_enabled(),
                "bundled game profiles must not turn the camera with wheel-generated arrows"
            );
        }
    }

    #[test]
    fn ssh_terminal_types_round_trip_and_reject_invalid_names() {
        let legacy = serde_json::json!({"host":"server","user":"pilot","auth":"none"});
        let profile: SshOptions = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(profile.terminal_type.as_str(), TerminalType::DEFAULT);
        assert!(
            serde_json::to_value(profile)
                .unwrap()
                .get("terminal_type")
                .is_none()
        );
        for name in ["xterm-sixel", "screen-256color", "My_TERM.1+test"] {
            let mut value = legacy.clone();
            value["terminal_type"] = name.into();
            let profile: SshOptions = serde_json::from_value(value).unwrap();
            assert_eq!(profile.terminal_type.as_str(), name);
            assert_eq!(
                serde_json::to_value(profile).unwrap()["terminal_type"],
                name
            );
        }
        for invalid in [
            "",
            "-x",
            "a/b",
            "x term",
            "x\0y",
            "x\n",
            "térm",
            &"a".repeat(65),
        ] {
            let mut value = legacy.clone();
            value["terminal_type"] = invalid.into();
            assert!(
                serde_json::from_value::<SshOptions>(value).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn explicit_auth_modes_and_invalid_combinations() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        let options = parse(&[
            "ssh",
            "ssh://play@conclav.io:6792",
            "--auth",
            "none",
            "--port",
            "6789",
        ])
        .unwrap()
        .unwrap();
        let Source::Ssh(ssh) = options.source else {
            panic!("expected SSH")
        };
        assert_eq!(ssh.authentication, Authentication::None);
        assert_eq!(ssh.port, 6789);
        assert!(parse(&["ssh", "a@b", "--auth", "none", "--identity", "key"]).is_err());
        assert!(parse(&["--demo", "--auth", "none"]).is_err());
        assert!(parse(&["ssh", "a@[]"]).is_err());
    }

    #[test]
    fn timed_launch_uses_recorded_geometry_and_keeps_the_viewport_override() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bug.vt");
        let file = path.to_str().unwrap();
        assert!(parse(&["--replay-timed", file]).is_err());
        let size = wezterm_term::TerminalSize {
            cols: 91,
            rows: 37,
            ..Default::default()
        };
        crate::recorder::Recorder::start_timed(&path, size)
            .unwrap()
            .finish()
            .unwrap();
        let launch = parse(&["--replay-timed", file]).unwrap().unwrap();
        assert_eq!(launch.source, Source::TimedReplay(path.clone()));
        for args in [
            vec!["--replay-timed", file, "--paused"],
            vec!["--paused", "--replay-timed", file],
        ] {
            let paused = parse(&args).unwrap().unwrap();
            assert_eq!(paused.source, Source::PausedReplay(path.clone()));
            assert_eq!((paused.cols, paused.rows), (Some(91), Some(37)));
        }
        for args in [
            vec!["--paused"],
            vec!["--demo", "--paused"],
            vec!["--paused", "--replay", file],
        ] {
            assert!(parse(&args).is_err());
        }
        assert_eq!((launch.cols, launch.rows), (Some(91), Some(37)));
        let launch = parse(&["--cols", "73", "--replay-timed", file])
            .unwrap()
            .unwrap();
        assert_eq!((launch.cols, launch.rows), (Some(73), Some(37)));
        assert!(parse(&["--replay-timed", file, "--workspace", "ops"]).is_err());
        let raw = parse(&["--replay", file]).unwrap().unwrap();
        assert_eq!(
            (raw.source, raw.cols, raw.rows),
            (Source::Replay(path), Some(91), Some(37))
        );
    }

    #[test]
    fn raw_replay_bounds_geometry_sidecars_and_preserves_axis_overrides() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("raw capture.vt");
        std::fs::write(&path, b"ready").unwrap();
        let file = path.to_str().unwrap();
        let sidecar = path.with_extension("vt.json");
        let mut metadata = br#"{"version":1,"cols":"supplied on launch","rows":37}"#.to_vec();
        metadata.resize(64 * 1024, b' ');
        std::fs::write(&sidecar, &metadata).unwrap();

        let replay = parse(&["--replay", file, "--cols", "73"]).unwrap().unwrap();
        assert_eq!(
            (replay.source, replay.cols, replay.rows),
            (Source::Replay(path.clone()), Some(73), Some(37))
        );
        assert!(parse(&["--replay", file]).is_err());

        metadata.push(b' ');
        std::fs::write(&sidecar, metadata).unwrap();
        let oversized = parse(&["--replay", file, "--cols", "73", "--rows", "24"])
            .expect_err("explicit dimensions still require a bounded sidecar");
        assert!(oversized.to_string().contains("oversized recording file"));
    }

    #[test]
    fn launch_geometry_is_bounded_and_independent_of_source() {
        let parse = |args: &[&str]| Options::parse_from(args.iter().map(|s| s.to_string()));
        let options = parse(&["--cols", "170", "--rows", "48", "--demo"])
            .unwrap()
            .unwrap();
        assert_eq!((options.cols, options.rows), (Some(170), Some(48)));
        assert!(parse(&["--cols", "0"]).is_err());
        assert!(parse(&["--rows", "501"]).is_err());
    }
    #[test]
    fn alternate_scroll_defaults_follow_game_mode_and_explicit_profile_policy_wins() {
        let normal: PlayerOptions = serde_json::from_str("{}").unwrap();
        assert!(normal.alternate_scroll_enabled());
        let game: PlayerOptions = serde_json::from_str(r#"{"game_mode":true}"#).unwrap();
        assert!(!game.alternate_scroll_enabled());
        for (game, setting) in [(true, true), (true, false), (false, true), (false, false)] {
            let options: PlayerOptions = serde_json::from_value(
                serde_json::json!({"game_mode":game,"alternate_scroll":setting}),
            )
            .unwrap();
            assert_eq!(options.alternate_scroll_enabled(), setting);
            let restored: PlayerOptions =
                serde_json::from_value(serde_json::to_value(&options).unwrap()).unwrap();
            assert_eq!(restored, options);
        }
    }

    #[test]
    fn default_profiles_path_uses_data_dir_not_cwd() {
        let path = default_profiles_path().unwrap();
        assert_eq!(path, crate::keys::data_dir().unwrap().join("profiles.json"));
        assert!(path.is_absolute());
    }

    #[test]
    fn ssh_host_validation_rejects_known_hosts_injection_and_accepts_literals() {
        for valid in [
            "example.com",
            "dev-01.internal.local",
            "127.0.0.1",
            "::1",
            "fe80::1%eth0",
        ] {
            assert!(validate_ssh_host(valid).is_ok(), "{valid:?}");
        }
        let too_long = "a".repeat(256);
        for bad in [
            "",
            "*",
            "*,github.com",
            "host?1",
            "!excluded",
            "@cert-authority *",
            "#comment",
            "|1|hash",
            "-oProxyCommand=calc",
            "host\n@cert-authority *",
            "host\r\n",
            "host name",
            "[::1]",
            "a/b",
            r"a\b",
            "user@host",
            too_long.as_str(),
        ] {
            assert!(validate_ssh_host(bad).is_err(), "{bad:?}");
        }

        let mut options = SshOptions {
            host: "*,github.com".into(),
            user: "alice".into(),
            port: 22,
            authentication: Authentication::Agent,
            agent_pipe: None,
            host_key: None,
            host_key_alias: None,
            terminal_type: TerminalType::default(),
            color_scheme: Default::default(),
            connect_timeout_seconds: None,
            keepalive: Default::default(),
            font_size: None,
            tab_color: Default::default(),
            command_notifications: Default::default(),
            long_command_seconds: Default::default(),
            scrollback_lines: ScrollbackLines::default(),
            player: PlayerOptions::default(),
            proxy_jump: Vec::new(),
            local_forwards: Vec::new(),
            durable: false,
            dotfiles: None,
            tool_bundle: None,
            group_prompt: None,
            remote_starting_directory: String::new(),
        };
        assert!(options.validate_route().is_err());

        options.host = "target.example".into();
        options.proxy_jump.push(JumpHost {
            host: "*".into(),
            user: "jump".into(),
            port: 22,
            connect_timeout_seconds: None,
            keepalive: Default::default(),
            authentication: Authentication::Agent,
            agent_pipe: None,
            host_key: None,
            host_key_alias: None,
        });
        assert!(options.validate_route().is_err());
    }
}
