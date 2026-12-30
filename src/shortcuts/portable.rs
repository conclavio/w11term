//! The portable file contains effective local bindings, independent of settings.json.
use super::*;
use anyhow::Context;
use std::{fs::File, io::Read, path::Path};

const FORMAT: &str = "w11term-keyboard-shortcuts";
const VERSION: u8 = 1;
const MAX_BYTES: usize = 128 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: String,
    schema_version: u8,
    #[serde(deserialize_with = "unique_bindings")]
    bindings: BTreeMap<String, Option<Chord>>,
}

fn unique_bindings<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Option<Chord>>, D::Error> {
    use serde::de::{Error, MapAccess, Visitor};
    struct Bindings;

    impl<'de> Visitor<'de> for Bindings {
        type Value = BTreeMap<String, Option<Chord>>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an object with one entry per shortcut action")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut bindings = BTreeMap::new();
            while let Some(id) = map.next_key::<String>()? {
                let Some(binding) = BINDINGS.iter().find(|binding| binding.id == id) else {
                    return Err(M::Error::custom(format!(
                        "Unknown keyboard action {:?}.",
                        id.chars().take(80).collect::<String>()
                    )));
                };
                let key = map
                    .next_value::<Option<Chord>>()
                    .map_err(|error| M::Error::custom(format!("{} — {error}", binding.label)))?;
                if bindings.insert(id, key).is_some() {
                    return Err(M::Error::custom(format!(
                        "{} appears more than once.",
                        binding.label
                    )));
                }
            }
            Ok(bindings)
        }
    }

    deserializer.deserialize_map(Bindings)
}

impl Shortcuts {
    /// Read once for review. Missing actions retain the current effective chord
    /// even if the import moves the override that was hiding their default.
    pub fn preview_import(&self, path: &Path) -> Result<Self> {
        let file = File::open(path).context("Could not open the keyboard shortcuts file.")?;
        ensure!(
            file.metadata()?.is_file(),
            "Choose a keyboard shortcuts JSON file."
        );
        let mut bytes = Vec::new();
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= MAX_BYTES,
            "Keyboard shortcuts file exceeds 128 KiB."
        );
        let mut document: Document =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
                .context("Could not read keyboard shortcuts.")?;
        ensure!(
            document.format == FORMAT && document.schema_version == VERSION,
            "Choose a w11term keyboard shortcuts file (version 1)."
        );
        ensure!(
            !document.bindings.is_empty(),
            "The file contains no keyboard shortcuts."
        );
        // Make every key explicit before checking conflicts. Otherwise a partial
        // file could silently displace the default of an action it omits.
        for binding in BINDINGS {
            document
                .bindings
                .entry(binding.id.to_owned())
                .or_insert_with(|| self.get(binding));
        }
        self.with_layout(&Self(document.bindings))
    }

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

    fn backup(contents: &str) -> tempfile::NamedTempFile {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            format!(r#"{{"format":"{FORMAT}","schema_version":1,"bindings":{{{contents}}}}}"#),
        )
        .unwrap();
        file
    }

    #[test]
    fn backup_round_trip_restores_the_layout_but_keeps_local_unknown_entries() {
        let exported: Shortcuts = serde_json::from_str(
            r#"{"focus_right":"Ctrl+Shift+P","focus_up":null,"future_action":"F8"}"#,
        )
        .unwrap();
        let current: Shortcuts =
            serde_json::from_str(r#"{"focus_left":"F6","future_action":"F9"}"#).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("backup.json");
        exported.export_file(&path).unwrap();
        let proposed = current.preview_import(&path).unwrap();
        assert!(BINDINGS.iter().all(|b| proposed.get(b) == exported.get(b)));
        assert_eq!(proposed.0["future_action"], current.0["future_action"]);
        assert_eq!(current.get(FocusLeft.binding()).unwrap().to_string(), "F6");
    }

    #[test]
    fn partial_layout_can_swap_keys_or_clear_an_action_and_keeps_omitted_actions() {
        let current: Shortcuts =
            serde_json::from_str(r#"{"focus_up":"Ctrl+Shift+P","focus_down":"F7"}"#).unwrap();
        let file = backup(
            r#""focus_left":"Ctrl+Alt+Right","focus_right":"Ctrl+Alt+Left","focus_up":null"#,
        );
        let proposed = current.preview_import(file.path()).unwrap();
        assert_eq!(
            proposed.get(FocusLeft.binding()),
            FocusRight.binding().default
        );
        assert_eq!(
            proposed.get(FocusRight.binding()),
            FocusLeft.binding().default
        );
        assert_eq!(proposed.get(FocusUp.binding()), None);
        assert_eq!(proposed.get(PanePicker.binding()), None);
        assert_eq!(
            proposed.get(FocusDown.binding()),
            current.get(FocusDown.binding())
        );
    }

    #[test]
    fn import_rejects_ambiguous_or_unsupported_bindings_and_reserved_keys() {
        let keys = Shortcuts::default();
        for entry in [
            "",
            r#""focus_right":"Ctrl+Alt+Left""#,
            r#""focus_right":"F7","focus_left":"f7""#,
            r#""focus_left":null,"focus_left":"F7""#,
            r#""summon_window":"Ctrl+Alt+F7""#,
            r#""future_action":null"#,
            r#""focus_right":"Alt+F4""#,
            r#""focus_up":"X""#,
        ] {
            assert!(
                keys.preview_import(backup(entry).path()).is_err(),
                "{entry}"
            );
        }
    }

    #[test]
    fn only_known_bounded_documents_are_read() {
        let file = backup(r#""focus_right":null"#);
        let path = file.path();
        let json = std::fs::read_to_string(path).unwrap();
        let keys = Shortcuts::default();
        for invalid in [
            json.replace(FORMAT, "settings"),
            json.replace(":1,", ":2,"),
            json.replace("\"bindings\"", "\"other\":[],\"bindings\""),
            "not JSON".to_owned(),
            format!("{json}{}", " ".repeat(MAX_BYTES)),
        ] {
            std::fs::write(path, invalid).unwrap();
            assert!(keys.preview_import(path).is_err());
        }
        std::fs::write(path, format!("\u{feff}{json}")).unwrap();
        assert!(keys.preview_import(path).is_ok());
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
