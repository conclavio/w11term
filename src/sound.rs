//! Names-only sound commands. Audio never blocks the parser or changes focus.
use crate::{assets, events::Events, options::PlayerOptions};
use std::{
    io::Read,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
#[derive(Debug)]
pub enum Notice {
    Play(String),
    Pack(String),
}
pub struct Alerts {
    pub events: Events,
    pub notices: mpsc::Sender<Notice>,
    pub player: Arc<RwLock<PlayerOptions>>,
}
impl wezterm_term::AlertHandler for Alerts {
    fn refresh_shell_input(&mut self) -> bool {
        self.events.refresh_shell_input()
    }

    fn semantic_prompt(
        &mut self,
        marker: &wezterm_term::FinalTermSemanticPrompt,
        started: Option<(u64, Option<&str>)>,
        completed: Option<wezterm_term::ShellCommandCompletion<'_>>,
    ) {
        self.events.semantic_prompt(marker, started, completed);
    }

    fn kitty_notification(&mut self, metadata: &[u8], payload: &[u8]) -> Vec<String> {
        self.events.kitty_notification(metadata, payload)
    }

    fn terminal_reset(&mut self) {
        self.events.reset_notifications();
        self.events.reset_command_watch();
    }

    fn shell_command_line(&mut self, id: u64, label: Option<&str>) {
        self.events.group_command_line(id, label);
    }

    fn shell_command_started(&mut self, id: u64, start_token: u64, started_unix_ms: u64) {
        self.events
            .shell_command_started(id, start_token, started_unix_ms);
    }

    fn live_shell_output(
        &mut self,
        id: u64,
        label: Option<&str>,
        start_token: Option<u64>,
        output: wezterm_term::LiveCommandOutput<'_>,
    ) {
        self.events
            .live_shell_output(id, label, start_token, output);
    }

    fn alert(&mut self, alert: wezterm_term::Alert) {
        use wezterm_term::Alert;
        match alert {
            Alert::Bell => {
                if !self.events.ring_bell(std::time::Instant::now()) {
                    return;
                }
                let name = self.player.read().unwrap().bell.clone();
                if self.notices.try_send(Notice::Play(name)).is_err() {
                    self.events.push(
                        "sound-error",
                        serde_json::json!({"reason":"command queue full"}),
                    );
                }
            }
            Alert::WindowTitleChanged(title) => self
                .events
                .push("title", serde_json::json!({"title":title})),
            Alert::ToastNotification { title, body, .. } => self.events.push(
                "notification",
                serde_json::json!({"title":title,"body":body}),
            ),
            Alert::W11termOsc440(parts) => {
                let parsed = parse(&parts);
                if let Some(notice) = parsed {
                    let allowed = {
                        let player = self.player.read().unwrap();
                        match &notice {
                            Notice::Play(_) => player.remote_sounds_enabled(),
                            Notice::Pack(_) => player.sync_assets_enabled(),
                        }
                    };
                    if !allowed {
                        self.events.push(
                            "remote-extension-blocked",
                            serde_json::json!({"reason":"profile policy"}),
                        );
                        return;
                    }
                    if self.notices.try_send(notice).is_err() {
                        self.events.push(
                            "sound-error",
                            serde_json::json!({"reason":"command queue full"}),
                        );
                    }
                } else {
                    self.events.push(
                        "sound-error",
                        serde_json::json!({"reason":"invalid OSC 440 command"}),
                    );
                }
            }
            _ => {}
        }
    }
}
pub fn parse(parts: &[Vec<u8>]) -> Option<Notice> {
    if parts.len() != 4 || parts[0] != b"440" || parts[1] != b"1" {
        return None;
    }
    let value = std::str::from_utf8(&parts[3]).ok()?;
    if !assets::name(value) {
        return None;
    }
    match parts[2].as_slice() {
        b"play" => Some(Notice::Play(value.into())),
        b"pack" => Some(Notice::Pack(value.into())),
        _ => None,
    }
}
fn exact_local_sound(dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let wanted = format!("{name}.wav");
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .find(|entry| {
            entry.file_name().to_str() == Some(wanted.as_str())
                && entry.file_type().is_ok_and(|t| t.is_file())
        })
        .map(|entry| entry.path())
}
// PlaySoundW is process-wide. Share one lazily started worker. A queued
// request never keeps its originating pane alive or blocks its shutdown.
type Job = (std::sync::Weak<Worker>, String);

fn audio_queue() -> Option<&'static std::sync::mpsc::SyncSender<Job>> {
    static QUEUE: std::sync::OnceLock<Option<std::sync::mpsc::SyncSender<Job>>> =
        std::sync::OnceLock::new();
    QUEUE
        .get_or_init(|| {
            let (sender, receiver) = std::sync::mpsc::sync_channel::<Job>(16);
            match std::thread::Builder::new()
                .name("terminal-audio".into())
                .spawn(move || {
                    for (pane, name) in receiver {
                        if let Some(pane) = pane.upgrade() {
                            pane.play(&name);
                        }
                    }
                }) {
                Ok(_) => Some(sender),
                Err(error) => {
                    log::warn!("Starting the audio worker: {error}");
                    None
                }
            }
        })
        .as_ref()
}

enum Playback {
    Idle,
    Pending,
    Finished(Instant),
}

impl Playback {
    fn reserve(&mut self, now: Instant) -> bool {
        if matches!(self, Self::Pending)
            || matches!(self, Self::Finished(last) if now.saturating_duration_since(*last) < Duration::from_millis(40))
        {
            return false;
        }
        *self = Self::Pending;
        true
    }
}

pub(crate) struct Worker {
    player: Arc<RwLock<PlayerOptions>>,
    store: assets::Store,
    events: Events,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
    playback: std::sync::Mutex<Playback>,
}

pub(crate) fn worker(
    player: Arc<RwLock<PlayerOptions>>,
    store: assets::Store,
    events: Events,
    shutdown: Arc<std::sync::atomic::AtomicBool>,
) -> Arc<Worker> {
    Arc::new(Worker {
        player,
        store,
        events,
        shutdown,
        playback: std::sync::Mutex::new(Playback::Idle),
    })
}

impl Worker {
    fn closed(&self) -> bool {
        self.shutdown.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn report(&self, name: &str, outcome: &str) {
        self.events
            .push("sound", serde_json::json!({"name":name,"outcome":outcome}));
    }

    pub(crate) fn submit(self: &Arc<Self>, name: String) {
        if self.closed() {
            return;
        }
        if !assets::name(&name) {
            return self.report(&name, "invalid");
        }
        if name == "off" || self.player.read().unwrap().mute {
            return self.report(&name, "muted");
        }
        // At most one outstanding request per pane. Never hold the lock
        // while queueing, reading assets, or playing audio.
        if !self.playback.lock().unwrap().reserve(Instant::now()) {
            return self.report(&name, "rate-limited");
        }
        let reason = match audio_queue() {
            Some(queue) => match queue.try_send((Arc::downgrade(self), name)) {
                Ok(()) => return,
                Err(std::sync::mpsc::TrySendError::Full(_)) => "audio queue full",
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => "audio worker unavailable",
            },
            None => "audio worker unavailable",
        };
        *self.playback.lock().unwrap() = Playback::Idle;
        self.events
            .push("sound-error", serde_json::json!({"reason":reason}));
    }

    fn play(&self, name: &str) {
        if self.closed() {
            return;
        }
        let outcome = if self.player.read().unwrap().mute {
            "muted"
        } else if name == "system" {
            use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_NODEFAULT, SND_SYNC};
            if unsafe {
                PlaySoundW(
                    windows::core::w!("SystemDefault"),
                    None,
                    SND_ALIAS | SND_NODEFAULT | SND_SYNC,
                )
            }
            .as_bool()
            {
                "played"
            } else {
                "failed"
            }
        } else {
            self.play_file(name)
        };
        *self.playback.lock().unwrap() = Playback::Finished(Instant::now());
        if !self.closed() {
            self.report(name, outcome);
        }
    }

    fn play_file(&self, name: &str) -> &'static str {
        use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
        let Some(path) = self.store.sound(name).or_else(|| {
            crate::keys::data_dir()
                .ok()
                .and_then(|dir| exact_local_sound(&dir.join("sounds"), name))
        }) else {
            return "missing";
        };
        let Some(sound) = std::fs::File::open(path)
            .ok()
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take((assets::MAX_FILE + 1) as u64)
                    .read_to_end(&mut bytes)
                    .ok()?;
                Some(bytes)
            })
            .and_then(|b| crate::wav::ValidatedSound::parse(&b).ok())
        else {
            return "invalid";
        };
        if self.closed() || self.player.read().unwrap().mute {
            return "muted";
        }
        if unsafe {
            PlaySoundW(
                windows::core::PCWSTR(sound.as_bytes().as_ptr().cast()),
                None,
                SND_MEMORY | SND_NODEFAULT | SND_SYNC,
            )
        }
        .as_bool()
        {
            "played"
        } else {
            "failed"
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_cooldown_is_per_pane_and_starts_after_the_sound_finishes() {
        let mut playback = Playback::Idle;
        let now = Instant::now();
        assert!(playback.reserve(now));
        let end = now + Duration::from_secs(5);
        assert!(!playback.reserve(end));
        let mut other = Playback::Idle;
        assert!(other.reserve(end));
        playback = Playback::Finished(end);
        assert!(!playback.reserve(end + Duration::from_millis(39)));
        assert!(playback.reserve(end + Duration::from_millis(40)));
    }

    #[test]
    fn closing_a_pane_discards_queued_audio_without_touching_the_audio_device() {
        let pane = worker(
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
        );
        let queued = Arc::downgrade(&pane);
        assert!(pane.playback.lock().unwrap().reserve(Instant::now()));
        pane.shutdown
            .store(true, std::sync::atomic::Ordering::Relaxed);
        pane.play("off");
        pane.submit("off".into());
        assert!(pane.events.since(0).events.is_empty());
        drop(pane);
        assert!(queued.upgrade().is_none());
    }

    #[test]
    fn repeated_backspace_bells_enqueue_one_sound_and_keep_raw_events() {
        use wezterm_term::{Alert, AlertHandler};
        let (notices, mut receiver) = mpsc::channel(1);
        let mut alerts = Alerts {
            events: Events::default(),
            notices,
            player: Arc::new(RwLock::new(PlayerOptions::default())),
        };
        for _ in 0..19 {
            alerts.alert(Alert::Bell);
        }
        assert!(matches!(receiver.try_recv(), Ok(Notice::Play(_))));
        assert!(receiver.try_recv().is_err());
        let batch = alerts.events.since(0);
        assert_eq!(batch.events.len(), 19);
        assert!(
            batch
                .events
                .iter()
                .all(|e| e.kind == "bell" && e.data == serde_json::json!({}))
        );
    }

    #[test]
    fn osc440_requires_profile_policy_and_bell_overflow_is_reported() {
        use wezterm_term::{Alert, AlertHandler};
        let events = Events::default();
        let player = Arc::new(RwLock::new(PlayerOptions::default()));
        let (notices, mut receiver) = mpsc::channel(1);
        let mut alerts = Alerts {
            events: events.clone(),
            notices,
            player: player.clone(),
        };
        let command = || {
            Alert::W11termOsc440(vec![
                b"440".to_vec(),
                b"1".to_vec(),
                b"play".to_vec(),
                b"shot".to_vec(),
            ])
        };
        alerts.alert(command());
        assert!(receiver.try_recv().is_err());
        player.write().unwrap().remote_sounds = Some(true);
        alerts.alert(command());
        assert!(matches!(receiver.try_recv(),Ok(Notice::Play(name)) if name=="shot"));
        alerts.alert(command()); // occupy the only queue slot
        alerts.alert(Alert::Bell);
        assert!(
            events
                .since(0)
                .events
                .iter()
                .any(|event| event.kind == "sound-error")
        );
    }
    #[test]
    fn local_sound_names_are_case_sensitive_on_windows_too() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Shot.wav"), []).unwrap();
        assert!(exact_local_sound(dir.path(), "Shot").is_some());
        assert!(exact_local_sound(dir.path(), "shot").is_none());
    }
    #[test]
    fn osc_contract_is_strict() {
        let parse_text = |s: &str| {
            parse(
                &s.split(';')
                    .map(|s| s.as_bytes().to_vec())
                    .collect::<Vec<_>>(),
            )
        };
        assert!(matches!(
            parse_text("440;1;play;shot"),
            Some(Notice::Play(_))
        ));
        assert!(matches!(
            parse_text("440;1;pack;2026_10"),
            Some(Notice::Pack(_))
        ));
        for bad in [
            "440;2;play;shot",
            "440;1;play;../shot.wav",
            "440;1;play;https://x",
            "440;1;play;shot;extra",
            "440;1;exec;shot",
        ] {
            assert!(parse_text(bad).is_none());
        }
    }
}
