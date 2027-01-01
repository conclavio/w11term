//! Curated terminal font choices and per-user appearance preferences.
use crate::stored_json::wait_before_retry;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions, TryLockError},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
    },
    core::{BOOL, w},
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultCursorStyle {
    #[default]
    SteadyBlock,
    SteadyBar,
    SteadyUnderline,
    BlinkingBlock,
    BlinkingBar,
    BlinkingUnderline,
}

impl DefaultCursorStyle {
    pub const CHOICES: [(Self, &'static str); 6] = [
        (Self::SteadyBlock, "Steady block"),
        (Self::SteadyBar, "Steady bar"),
        (Self::SteadyUnderline, "Steady underline"),
        (Self::BlinkingBlock, "Blinking block"),
        (Self::BlinkingBar, "Blinking bar"),
        (Self::BlinkingUnderline, "Blinking underline"),
    ];

    pub fn shape(self) -> termwiz::surface::CursorShape {
        use termwiz::surface::CursorShape;
        match self {
            Self::SteadyBlock => CursorShape::Default,
            Self::SteadyBar => CursorShape::SteadyBar,
            Self::SteadyUnderline => CursorShape::SteadyUnderline,
            Self::BlinkingBlock => CursorShape::BlinkingBlock,
            Self::BlinkingBar => CursorShape::BlinkingBar,
            Self::BlinkingUnderline => CursorShape::BlinkingUnderline,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorGuide {
    #[default]
    Off,
    On,
    FollowApplications,
}

impl CursorGuide {
    pub const CHOICES: [(Self, &'static str); 3] = [
        (Self::Off, "Off"),
        (Self::On, "On"),
        (Self::FollowApplications, "Follow applications"),
    ];

    pub fn shown(self, application_requested: bool) -> bool {
        match self {
            Self::Off => false,
            Self::On => true,
            Self::FollowApplications => application_requested,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub font_family: String,
    pub ligatures: bool,
    pub font_size: f32,
    pub follow_windows_text_size: bool,
    pub default_cursor_style: DefaultCursorStyle,
    pub cursor_guide: CursorGuide,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_health_width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_sidebar_width: Option<u16>,
    #[serde(skip, default = "default_text_scale")]
    windows_text_scale: f32,
    pub interaction: crate::interaction::Interaction,
    pub shortcuts: crate::shortcuts::Shortcuts,
    #[serde(skip_serializing_if = "crate::hints::Patterns::is_empty")]
    pub hint_patterns: crate::hints::Patterns,
    #[serde(flatten)]
    extra: BTreeMap<String, serde_json::Value>,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            font_family: "Cascadia Mono".into(),
            ligatures: true,
            font_size: 16.0,
            follow_windows_text_size: true,
            default_cursor_style: DefaultCursorStyle::default(),
            cursor_guide: CursorGuide::default(),
            ssh_health_width: None,
            tab_sidebar_width: None,
            windows_text_scale: default_text_scale(),
            interaction: crate::interaction::Interaction::default(),
            shortcuts: Default::default(),
            hint_patterns: Default::default(),
            extra: BTreeMap::new(),
        }
    }
}
impl Appearance {
    pub fn pane_preferences(&self) -> crate::session::PanePreferences {
        crate::session::PanePreferences {
            clipboard_policy: self.interaction.remote_clipboard_policy(),
            default_cursor_shape: self.default_cursor_style.shape(),
        }
    }

    pub fn set_windows_text_scale(&mut self, factor: f64) {
        self.windows_text_scale = if (1.0..=2.25).contains(&factor) {
            factor as f32
        } else {
            default_text_scale()
        };
    }

    pub fn terminal_font_size(&self) -> f32 {
        self.terminal_font_size_for(None)
    }

    pub fn terminal_font_size_for(&self, base: Option<f32>) -> f32 {
        let size = base.unwrap_or(self.font_size);
        if self.follow_windows_text_size {
            size * self.windows_text_scale
        } else {
            size
        }
    }

    pub fn path() -> Result<PathBuf> {
        if let Some(path) = std::env::var_os("W11TERM_SETTINGS_PATH")
            && crate::keys::environment_overrides_allowed()?
        {
            return std::path::absolute(path).context("Resolving settings path");
        }
        Ok(crate::keys::data_dir()?.join("settings.json"))
    }
    pub fn load(path: &Path) -> Result<Self> {
        read_settings(path)?.map_or_else(|| Ok(Self::default()), |bytes| Self::decode(&bytes))
    }

    /// Save the changes between two snapshots of the same window's settings.
    pub fn save_changes(&self, path: &Path, updated: &Self) -> Result<()> {
        let _lock = lock_settings(path, wait_before_retry)?;
        let original = read_settings(path)?;
        if let Some(bytes) = original.as_deref() {
            Self::decode(bytes)?;
        }
        self.write_changes(path, updated, original.as_deref())
    }

    pub fn reset_shortcuts(
        path: &Path,
        reviewed: &crate::shortcuts::Shortcuts,
    ) -> Result<crate::shortcuts::Shortcuts> {
        Self::apply_shortcuts(path, reviewed, &crate::shortcuts::Shortcuts::default())
    }

    /// Compare every effective binding under the same lock used for the write.
    /// Preserve unrelated settings and unknown actions edited in other windows.
    pub fn apply_shortcuts(
        path: &Path,
        reviewed: &crate::shortcuts::Shortcuts,
        proposed: &crate::shortcuts::Shortcuts,
    ) -> Result<crate::shortcuts::Shortcuts> {
        let _lock = lock_settings(path, wait_before_retry)?;
        let original = read_settings(path)?;
        let current = original
            .as_deref()
            .map(Self::decode)
            .transpose()?
            .unwrap_or_default();
        ensure!(
            crate::shortcuts::BINDINGS
                .iter()
                .all(|binding| reviewed.get(binding) == current.shortcuts.get(binding)),
            "Saved shortcuts changed. Reload shortcuts and review the changes again."
        );
        let mut updated = current.clone();
        updated.shortcuts = current.shortcuts.with_layout(proposed)?;
        current.write_changes(path, &updated, original.as_deref())?;
        Ok(updated.shortcuts)
    }

    fn write_changes(&self, path: &Path, updated: &Self, original: Option<&[u8]>) -> Result<()> {
        let before = self.editable_fields()?;
        let after = updated.editable_fields()?;
        let mut document = match original {
            Some(bytes) => {
                serde_json::from_slice(bytes).context("Expected an appearance settings object")?
            }
            None => Map::new(),
        };
        if before == after {
            return Ok(());
        }
        merge_fields(&mut document, &before, &after)?;
        let merged = Value::Object(document);
        Self::deserialize(&merged)
            .context("Checking merged appearance settings")?
            .validate()?;

        let parent = settings_parent(path)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut file, &merged)?;
        file.write_all(b"\n")?;
        file.as_file().sync_all()?;
        persist_settings(file, path, original, wait_before_retry)
    }

    fn editable_fields(&self) -> Result<Map<String, Value>> {
        let Value::Object(mut fields) = serde_json::to_value(self)? else {
            anyhow::bail!("Expected an appearance settings object");
        };
        for key in self.extra.keys() {
            fields.remove(key);
        }
        Ok(fields)
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let settings: Self =
            serde_json::from_slice(bytes).context("Reading appearance settings")?;
        settings.validate()?;
        Ok(settings)
    }

    fn validate(&self) -> Result<()> {
        self.shortcuts
            .keymap()
            .context("Checking keyboard shortcuts")?;
        Ok(())
    }
}

fn read_settings(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn settings_parent(path: &Path) -> Result<&Path> {
    path.parent()
        .context("Settings path has no parent directory")
}

fn lock_settings(path: &Path, mut wait: impl FnMut(Duration)) -> Result<File> {
    std::fs::create_dir_all(settings_parent(path)?)?;
    let mut lock_path = path.as_os_str().to_owned();
    lock_path.push(".w11term.lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .context("Opening appearance settings lock")?;
    let mut delays_ms = [10, 25, 50].into_iter();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::WouldBlock) => {
                let Some(delay) = delays_ms.next() else {
                    anyhow::bail!("Another window is updating settings. Try again.");
                };
                wait(Duration::from_millis(delay));
            }
            Err(error) => return Err(error).context("Locking appearance settings"),
        }
    }
}

fn merge_fields(
    document: &mut Map<String, Value>,
    before: &Map<String, Value>,
    after: &Map<String, Value>,
) -> Result<()> {
    for key in before.keys().filter(|key| !after.contains_key(*key)) {
        document.remove(key);
    }
    for (key, value) in after {
        let old = before.get(key);
        if old == Some(value) {
            continue;
        }
        if let (Some(Value::Object(before)), Value::Object(after)) = (old, value) {
            let fields = document
                .entry(key.clone())
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .context("Expected nested appearance settings to be an object")?;
            merge_fields(fields, before, after)?;
        } else {
            document.insert(key.clone(), value.clone());
        }
    }
    Ok(())
}

fn persist_settings(
    file: tempfile::NamedTempFile,
    path: &Path,
    original: Option<&[u8]>,
    wait: impl FnMut(Duration),
) -> Result<()> {
    crate::stored_json::persist_with_retry(
        file,
        path,
        "appearance settings",
        || {
            ensure!(
                read_settings(path)?.as_deref() == original,
                "Appearance settings changed while saving. Try again."
            );
            Ok(())
        },
        wait,
    )
}

fn default_text_scale() -> f32 {
    1.0
}

fn family_order(name: &str) -> Option<usize> {
    let normalized: String = name
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect();
    match normalized.as_str() {
        "cascadiacode" => Some(0),
        "cascadiamono" => Some(1),
        "consolas" => Some(2),
        "jetbrainsmono" => Some(3),
        name if name.starts_with("monaspace") => Some(4),
        "firacode" => Some(5),
        _ => None,
    }
}

pub fn installed_fonts() -> Result<Vec<String>> {
    // SAFETY: DirectWrite owns its font collection; all indices and output buffers are
    // obtained from that collection and remain on this calling thread.
    unsafe {
        let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut collection = None;
        factory.GetSystemFontCollection(&mut collection, true)?;
        let collection = collection.context("DirectWrite returned no font collection")?;
        let mut fonts = Vec::new();
        for index in 0..collection.GetFontFamilyCount() {
            let names = collection.GetFontFamily(index)?.GetFamilyNames()?;
            let mut name_index = 0;
            let mut found = BOOL::default();
            names.FindLocaleName(w!("en-us"), &mut name_index, &mut found)?;
            if !found.as_bool() {
                name_index = 0;
            }
            let mut name = vec![0u16; names.GetStringLength(name_index)? as usize + 1];
            names.GetString(name_index, &mut name)?;
            let name = String::from_utf16(&name[..name.len() - 1])?;
            if family_order(&name).is_some() {
                fonts.push(name);
            }
        }
        fonts.sort_by_key(|name| (family_order(name), name.to_lowercase()));
        fonts.dedup();
        Ok(fonts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interaction::{TabNumbers, TabWidth, ToolbarMode};
    use crate::shortcuts::Action;
    use serde_json::json;

    #[test]
    fn windows_text_size_combines_with_zoom_and_only_saves_the_preference() {
        let mut appearance: Appearance = serde_json::from_str(r#"{"font_size":20.0}"#).unwrap();
        assert!(appearance.follow_windows_text_size);
        assert_eq!(appearance.terminal_font_size(), 20.0);
        appearance.set_windows_text_scale(1.5);
        assert_eq!(appearance.terminal_font_size(), 30.0);
        appearance.font_size = 16.0;
        assert_eq!(appearance.terminal_font_size(), 24.0);
        appearance.follow_windows_text_size = false;
        assert_eq!(appearance.terminal_font_size(), 16.0);
        let saved = serde_json::to_value(&appearance).unwrap();
        assert!(!saved["follow_windows_text_size"].as_bool().unwrap());
        assert!(saved.get("windows_text_scale").is_none());
        let mut restored: Appearance = serde_json::from_value(saved).unwrap();
        restored.follow_windows_text_size = true;
        assert_eq!(restored.terminal_font_size(), 16.0);
        restored.set_windows_text_scale(2.25);
        assert_eq!(restored.terminal_font_size(), 36.0);
        restored.set_windows_text_scale(f64::NAN);
        assert_eq!(restored.terminal_font_size(), 16.0);
    }

    #[test]
    fn curated_families_include_aliases_and_monaspace_variants_only() {
        for name in [
            "Cascadia Code",
            "Cascadia Mono",
            "Consolas",
            "JetBrains Mono",
            "JetBrainsMono",
            "Fira Code",
            "FiraCode",
            "Monaspace Neon",
            "Monaspace Argon Var",
            "MonaspaceKrypton NF",
        ] {
            assert!(family_order(name).is_some(), "{name}");
        }
        for name in [
            "Arial",
            "Courier New",
            "Lucida Console",
            "JetBrains Mono Nerd Font",
            "Cascadia Code PL",
        ] {
            assert!(family_order(name).is_none(), "{name}");
        }
    }
    #[test]
    fn saving_preferences_roundtrips_and_preserves_future_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{
                "font_family":"Consolas",
                "interaction":{"copyOnSelect":false,"multiLinePasteWarning":false,"future":42},
                "other_setting":42
            }"#,
        )
        .unwrap();
        let before = Appearance::load(&path).unwrap();
        let mut appearance = before.clone();
        assert!(appearance.ligatures);
        assert!(!appearance.interaction.application_tab_titles);
        assert_eq!(appearance.interaction.tab_width, TabWidth::Standard);
        assert_eq!(appearance.interaction.tab_numbers, TabNumbers::Duplicates);
        assert!(!appearance.interaction.tab_sidebar);
        assert!(!appearance.interaction.restore_window_on_tab_switch);
        assert!(!appearance.interaction.focus_follows_mouse);
        assert_eq!(appearance.interaction.toolbar_mode, ToolbarMode::Automatic);
        assert!(appearance.interaction.failed_command_marks);
        assert!(appearance.interaction.sticky_command_context);
        assert!(!appearance.interaction.visual_bell);
        assert!(!appearance.interaction.copy_on_select);
        assert!(!appearance.interaction.send_ctrl_v_to_terminal);
        appearance.interaction.send_ctrl_v_to_terminal = true;
        appearance.font_family = "Fira Code".into();
        appearance.ligatures = false;
        appearance.interaction.application_tab_titles = true;
        appearance.interaction.tab_width = TabWidth::Wide;
        appearance.interaction.tab_numbers = TabNumbers::Always;
        appearance.interaction.tab_sidebar = true;
        appearance.interaction.restore_window_on_tab_switch = true;
        appearance.interaction.focus_follows_mouse = true;
        appearance.interaction.toolbar_mode = ToolbarMode::Minimal;
        appearance.interaction.failed_command_marks = false;
        appearance.interaction.sticky_command_context = false;
        appearance.interaction.visual_bell = true;
        before.save_changes(&path, &appearance).unwrap();
        let saved = Appearance::load(&path).unwrap();
        assert_eq!(saved.font_family, "Fira Code");
        assert!(!saved.ligatures);
        assert!(saved.interaction.application_tab_titles);
        assert_eq!(saved.interaction.tab_width, TabWidth::Wide);
        assert_eq!(saved.interaction.tab_numbers, TabNumbers::Always);
        assert!(saved.interaction.tab_sidebar);
        assert!(saved.interaction.restore_window_on_tab_switch);
        assert!(saved.interaction.focus_follows_mouse);
        assert_eq!(saved.interaction.toolbar_mode, ToolbarMode::Minimal);
        assert!(!saved.interaction.failed_command_marks);
        assert!(!saved.interaction.sticky_command_context);
        assert!(saved.interaction.visual_bell);
        assert!(!saved.interaction.copy_on_select);
        assert!(saved.interaction.send_ctrl_v_to_terminal);
        assert_eq!(saved.extra["other_setting"], 42);
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw["interaction"]["future"], 42);
        assert_eq!(raw["interaction"]["tabWidth"], "wide");
        assert_eq!(raw["interaction"]["tabNumbers"], "always");
        assert_eq!(raw["interaction"]["restoreWindowOnTabSwitch"], true);
        assert_eq!(raw["interaction"]["focusFollowsMouse"], true);
        assert_eq!(raw["interaction"]["multiLinePasteWarning"], false);
    }

    #[test]
    fn stale_windows_preserve_width_and_other_preferences_in_either_save_order() {
        let directory = tempfile::tempdir().unwrap();
        for width_first in [false, true] {
            let path = directory
                .path()
                .join(format!("settings-{width_first}.json"));
            std::fs::write(&path, r#"{"ssh_health_width":340,"future":{"version":1}}"#).unwrap();
            let health_window = Appearance::load(&path).unwrap();
            let settings_window = Appearance::load(&path).unwrap();
            let mut width = health_window.clone();
            width.ssh_health_width = Some(528);
            let mut settings = settings_window.clone();
            settings.font_family = "Fira Code".into();
            settings.interaction.visual_bell = true;
            settings
                .shortcuts
                .set(Action::MoveTabLeft, Some("F7".parse().unwrap()))
                .unwrap();

            std::fs::write(&path, r#"{"ssh_health_width":340,"future":{"version":2}}"#).unwrap();
            let save_width = || health_window.save_changes(&path, &width).unwrap();
            let save_settings = || settings_window.save_changes(&path, &settings).unwrap();
            if width_first {
                save_width();
                save_settings();
            } else {
                save_settings();
                save_width();
            }
            let actual: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(actual["ssh_health_width"], 528);
            assert_eq!(actual["font_family"], "Fira Code");
            assert_eq!(actual["interaction"]["visualBell"], true);
            assert_eq!(actual["shortcuts"]["move_tab_left"], "F7");
            assert_eq!(actual["future"]["version"], 2);

            let mut reset = width.clone();
            reset.ssh_health_width = None;
            width.save_changes(&path, &reset).unwrap();
            let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert!(raw.get("ssh_health_width").is_none());
            assert_eq!(raw["font_family"], "Fira Code");
        }
    }

    #[test]
    fn stale_nested_edits_preserve_other_shortcuts_and_interaction_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(
            &path,
            r#"{
                "interaction":{"copyOnSelect":true,"future":"kept"},
                "shortcuts":{"move_tab_left":"F7","new_tab":"control+alt+F18","future_action":"F20"}
            }"#,
        )
        .unwrap();
        let before = Appearance::load(&path).unwrap();
        let mut first = before.clone();
        let mut second = before.clone();
        first.interaction.copy_on_select = false;
        first.shortcuts.restore(Action::MoveTabLeft).unwrap();
        second.interaction.word_delimiters = " ._/".into();
        second
            .shortcuts
            .set(Action::MoveTabRight, Some("F8".parse().unwrap()))
            .unwrap();
        before.save_changes(&path, &first).unwrap();
        before.save_changes(&path, &second).unwrap();

        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            raw,
            json!({
                "interaction":{
                    "copyOnSelect": false, "wordDelimiters": " ._/", "future": "kept"
                },
                "shortcuts":{
                    "move_tab_right":"F8", "new_tab":"control+alt+F18", "future_action":"F20"
                }
            })
        );
    }

    #[test]
    fn saving_width_preserves_invalid_settings_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let before = Appearance::default();
        let mut width = before.clone();
        width.ssh_health_width = Some(420);
        for invalid in [
            r#"{"font_family":"Consolas""#,
            r#"{"interaction":null}"#,
            r#"{"font_family":"Consolas","font_family":"Fira Code"}"#,
            r#"{"shortcuts":{"move_tab_left":"F7","move_tab_right":"F7"}}"#,
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert!(Appearance::load(&path).is_err(), "{invalid}");
            assert!(before.save_changes(&path, &width).is_err(), "{invalid}");
            assert_eq!(std::fs::read(&path).unwrap(), invalid.as_bytes());
        }
    }

    #[test]
    fn reset_restores_swapped_cleared_and_new_keys_without_rewriting_other_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut document = json!({
            "shortcuts": {
                "focus_left": "Ctrl+Alt+Right",
                "focus_right": "Ctrl+Alt+Left",
                "focus_up": null,
                "paste_one_line": "F7",
                "future_action": "control+alt+F16"
            },
            "future": { "color": "violet" }
        });
        std::fs::write(&path, document.to_string()).unwrap();
        let reviewed = Appearance::load(&path).unwrap().shortcuts;
        document["interaction"] = json!({"copyOnSelect": false, "futureSetting": true});
        document["shortcuts"]["future_action"] = json!("control+alt+F22");
        std::fs::write(&path, document.to_string()).unwrap();
        let restored = Appearance::reset_shortcuts(&path, &reviewed).unwrap();
        for binding in crate::shortcuts::BINDINGS {
            assert_eq!(restored.get(binding), binding.default_chord());
        }
        document["shortcuts"] = json!({"future_action": "control+alt+F22"});
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn reviewed_import_preserves_other_edits_but_refuses_stale_keys() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let before = Appearance::default().shortcuts;
        let proposed = serde_json::from_value(json!({"focus_left": "F8"})).unwrap();
        let mut document =
            json!({"future": true, "shortcuts": {"future_action": "control+alt+F20"}});
        std::fs::write(&path, document.to_string()).unwrap();
        Appearance::apply_shortcuts(&path, &before, &proposed).unwrap();
        document["shortcuts"]["focus_left"] = json!("F8");
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
            document
        );
        assert!(Appearance::apply_shortcuts(&path, &before, &before).is_err());
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap(),
            document
        );
    }

    #[test]
    fn reset_refuses_to_erase_shortcuts_changed_since_the_preview() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = r#"{"shortcuts":{"focus_left":"F7"}}"#;
        std::fs::write(&path, original).unwrap();
        let reviewed = Appearance::load(&path).unwrap().shortcuts;
        for updated in [
            r#"{"shortcuts":{"focus_left":"F8"}}"#,
            r#"{"shortcuts":{"focus_left":"F7","focus_right":"F9"}}"#,
            r#"{}"#,
            r#"{"broken""#,
        ] {
            std::fs::write(&path, updated).unwrap();
            assert!(Appearance::reset_shortcuts(&path, &reviewed).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), updated);
        }
        std::fs::remove_file(&path).unwrap();
        assert!(Appearance::reset_shortcuts(&path, &reviewed).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn concurrent_shortcut_assignments_cannot_persist_a_conflicting_keymap() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let before = Appearance::load(&path).unwrap();
        let mut first = before.clone();
        let mut second = before.clone();
        let chord = Some("F17".parse().unwrap());
        first.shortcuts.set(Action::MoveTabLeft, chord).unwrap();
        second.shortcuts.set(Action::MoveTabRight, chord).unwrap();
        before.save_changes(&path, &first).unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert!(before.save_changes(&path, &second).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
    }

    #[test]
    fn settings_use_a_bounded_per_path_lock_and_keep_missing_defaults_implicit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let other = directory.path().join("other-settings.json");
        let before = Appearance::load(&path).unwrap();
        let mut width = before.clone();
        width.ssh_health_width = Some(420);
        let lock = lock_settings(&path, |_| panic!("settings are unlocked")).unwrap();
        let mut delays = Vec::new();
        assert!(lock_settings(&path, |delay| delays.push(delay)).is_err());
        assert_eq!(delays, [10, 25, 50].map(Duration::from_millis));
        before.save_changes(&other, &width).unwrap();
        assert!(before.save_changes(&path, &width).is_err());
        assert!(!path.exists());
        drop(lock);

        before.save_changes(&path, &before).unwrap();
        assert!(!path.exists());
        before.save_changes(&path, &width).unwrap();
        let raw: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw, json!({"ssh_health_width":420}));
    }

    #[test]
    fn saving_preferences_retries_replace_only_if_the_original_settings_still_match() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = br#"{"interaction":{"copyOnSelect":true}}"#;
        let updated = br#"{"interaction":{"copyOnSelect":false}}"#;
        let external_edit = br#"{"interaction":"unfinished""#;
        for changed_while_waiting in [false, true] {
            std::fs::write(&path, original).unwrap();
            let mut reader = Some(
                OpenOptions::new()
                    .read(true)
                    .share_mode(FILE_SHARE_READ.0)
                    .open(&path)
                    .unwrap(),
            );
            let mut replacement = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
            replacement.write_all(updated).unwrap();
            replacement.as_file().sync_all().unwrap();

            let result = persist_settings(replacement, &path, Some(original), |_| {
                assert!(Appearance::load(&path).unwrap().interaction.copy_on_select);
                drop(reader.take().expect("first retry closes the reader"));
                if changed_while_waiting {
                    std::fs::write(&path, external_edit).unwrap();
                }
            });
            assert!(reader.is_none(), "an open reader must exercise the retry");
            let expected: &[u8] = if changed_while_waiting {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("changed while saving"), "{error}");
                external_edit
            } else {
                result.unwrap();
                updated
            };
            assert_eq!(std::fs::read(&path).unwrap(), expected);
        }
    }
}
