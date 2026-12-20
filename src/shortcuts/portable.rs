//! The portable file contains effective local bindings, independent of settings.json.
use super::*;
use anyhow::Context;
use std::path::Path;

const FORMAT: &str = "w11term-keyboard-shortcuts";
const VERSION: u8 = 1;
const MAX_BYTES: usize = 128 * 1024;

#[derive(Serialize)]
struct Document {
    format: String,
    schema_version: u8,
    bindings: BTreeMap<String, Option<Chord>>,
}

impl Shortcuts {
    /// Back up all recognized actions, including unassigned and displaced defaults.
    pub fn export_file(&self, path: &Path) -> Result<()> {
        self.keymap()?;
        let document = Document {
            format: FORMAT.into(),
            schema_version: VERSION,
            bindings: BINDINGS
                .iter()
                .map(|binding| (binding.id.to_owned(), self.get(binding)))
                .collect(),
        };
        let mut text = serde_json::to_string_pretty(&document)?;
        text.push('\n');
        ensure!(
            text.len() <= MAX_BYTES,
            "Keyboard shortcut backup exceeds 128 KiB."
        );
        crate::transcript::save(path, &text, false).context(
            "Could not export keyboard shortcuts. Choose a new filename in a writable folder.",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_contains_the_complete_effective_layout_and_no_other_settings() {
        let keys: Shortcuts =
            serde_json::from_str(r#"{"focus_right":"Ctrl+Shift+P","future_action":"F7"}"#).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.json");
        keys.export_file(&path).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 3);
        assert_eq!(json["format"], FORMAT);
        assert_eq!(json["schema_version"], VERSION);
        let bindings = json["bindings"].as_object().unwrap();
        assert_eq!(bindings.len(), BINDINGS.len());
        assert_eq!(bindings["focus_right"], "Ctrl+Shift+P");
        assert_eq!(bindings["focus_left"], "Ctrl+Alt+Left");
        assert!(bindings["pane_picker"].is_null());
        assert!(bindings["copy_selection_one_line"].is_null());
        assert!(!bindings.contains_key("future_action"));
        assert!(!bindings.contains_key("summon_window"));
    }

    #[test]
    fn export_rejects_conflicts_and_never_replaces_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.json");
        let invalid: Shortcuts =
            serde_json::from_str(r#"{"focus_right":"F8","focus_left":"F8"}"#).unwrap();
        assert!(invalid.export_file(&path).is_err());
        assert!(!path.exists());
        std::fs::write(&path, "keep me").unwrap();
        assert!(Shortcuts::default().export_file(&path).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "keep me");
    }
}
