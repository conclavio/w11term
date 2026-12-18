//! Explicit remote locations only. The pane's history and the file bytes stay out of the catalog.
use super::{BookmarkPeer, CatalogEdit, ProfileStore, bookmark_directory};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroUsize,
};

pub(super) const FIELD: &str = "sftp_file_pins";
pub(super) const LOG_FIELD: &str = "sftp_log_pins";
const LIMIT: usize = 64;
type Pins = BTreeMap<String, SftpFilePin>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SftpPinList {
    Files,
    Logs,
}

impl SftpPinList {
    fn field(self) -> &'static str {
        match self {
            Self::Files => FIELD,
            Self::Logs => LOG_FIELD,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "snake_case", deny_unknown_fields)]
pub enum SftpFilePin {
    Text {
        #[serde(skip_serializing_if = "Option::is_none")]
        line: Option<NonZeroUsize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        column: Option<NonZeroUsize>,
    },
    // Unit variants silently discard extra fields on internally tagged enums.
    Image {},
    Log {},
}

impl SftpFilePin {
    fn validate(self) -> Result<()> {
        ensure!(
            !matches!(
                self,
                Self::Text {
                    line: None,
                    column: Some(_)
                }
            ),
            "A pinned SFTP column requires a line number"
        );
        Ok(())
    }

    pub fn list(self) -> SftpPinList {
        match self {
            Self::Image {} | Self::Text { .. } => SftpPinList::Files,
            Self::Log {} => SftpPinList::Logs,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    peer: BookmarkPeer,
    files: Pins,
}

fn check_path(path: &str) -> Result<()> {
    ensure!(
        path.len() <= 4096
            && !path.contains(['\\', '\u{2028}', '\u{2029}'])
            && bookmark_directory(path) == Some(path)
            && path
                .rsplit('/')
                .next()
                .is_some_and(|name| !name.trim().is_empty()),
        "Choose an absolute SFTP file path without control characters, backslashes or dot components"
    );
    Ok(())
}

fn read(entry: &Value, list: SftpPinList) -> Result<Vec<Group>> {
    let Some(value) = entry.get(list.field()) else {
        return Ok(Vec::new());
    };
    let groups = Vec::<Group>::deserialize(value).context("Reading pinned SFTP files")?;
    let mut peers = BTreeSet::new();
    for group in &groups {
        ensure!(
            peers.insert(&group.peer),
            "Duplicate endpoint in pinned SFTP files"
        );
        ensure!(group.files.len() <= LIMIT, "Too many pinned SFTP files");
        for (path, pin) in &group.files {
            pin.validate()?;
            ensure!(
                pin.list() == list,
                "Incorrect viewer in the saved SFTP pins"
            );
            check_path(path)?;
        }
    }
    Ok(groups)
}

impl ProfileStore {
    pub fn sftp_pins(&self, profile: &str, peer: &BookmarkPeer, list: SftpPinList) -> Result<Pins> {
        let (_, snapshot) = self.inspect(profile)?;
        peer.check_profile(&snapshot.options)?;
        Ok(read(&snapshot.raw, list)?
            .into_iter()
            .find(|g| &g.peer == peer)
            .map(|g| g.files)
            .unwrap_or_default())
    }

    pub fn set_sftp_file_pin(
        &self,
        profile: &str,
        peer: &BookmarkPeer,
        path: &str,
        pin: SftpFilePin,
        pinned: bool,
    ) -> Result<()> {
        self.edit_sftp_file_pin(
            profile,
            peer,
            path,
            (!pinned).then_some(pin),
            pinned.then_some(pin),
        )
    }

    /// Replace only the location the user reviewed, under one catalog lock.
    pub fn edit_sftp_file_pin(
        &self,
        profile: &str,
        peer: &BookmarkPeer,
        path: &str,
        expected: Option<SftpFilePin>,
        replacement: Option<SftpFilePin>,
    ) -> Result<()> {
        check_path(path)?;
        let list = replacement.or(expected).context("Missing pin")?.list();
        for pin in expected.into_iter().chain(replacement) {
            pin.validate()?;
            ensure!(pin.list() == list, "File and log pins use different lists");
        }
        self.modify(|profiles, catalog| {
            let options = catalog
                .profiles
                .get(profile)
                .context("The SSH profile is no longer available")?;
            peer.check_profile(options)?;
            let entry = profiles.get_mut(profile).context("Missing SSH profile")?;
            let mut groups = read(entry, list)?;
            let index = groups
                .iter()
                .position(|g| &g.peer == peer)
                .unwrap_or_else(|| {
                    groups.push(Group {
                        peer: peer.clone(),
                        files: Pins::new(),
                    });
                    groups.len() - 1
                });
            let files = &mut groups[index].files;
            ensure!(
                files.get(path).copied() == expected,
                "The pinned location changed. Reopen the file picker."
            );
            if let Some(pin) = replacement {
                ensure!(
                    expected.is_some() || files.len() < LIMIT,
                    "Unpin a file first. This SSH destination has {LIMIT} pins."
                );
                files.insert(path.to_owned(), pin);
            } else {
                files.remove(path);
                if files.is_empty() {
                    groups.remove(index);
                }
            }
            let fields = entry
                .as_object_mut()
                .context("The SSH profile must be an object")?;
            if groups.is_empty() {
                fields.remove(list.field());
            } else {
                fields.insert(list.field().into(), serde_json::to_value(groups)?);
            }
            Ok(CatalogEdit::default())
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn peer(fingerprint: &str) -> BookmarkPeer {
        serde_json::from_value(json!({
            "host": "test.example", "user": "pilot", "port": 22, "fingerprint": fingerprint
        }))
        .unwrap()
    }

    #[test]
    fn file_pins_survive_restart_and_rename_but_never_follow_a_copy_or_changed_host_key()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.json");
        let profile = json!({"host":"Test.example","user":"pilot","auth":"none","extra":9});
        std::fs::write(
            &path,
            json!({"profiles":{"work": profile,"other":profile}}).to_string(),
        )?;
        let store = ProfileStore::new(path.clone())?;
        let key = peer("SHA256:original");
        let other = peer("SHA256:changed");
        let file = "/srv/夜 shift/demo:4.txt";
        let pin = SftpFilePin::Text {
            line: NonZeroUsize::new(7),
            column: NonZeroUsize::new(23),
        };
        store.set_sftp_file_pin("work", &key, file, pin, true)?;
        store.set_sftp_file_pin("work", &key, file, SftpFilePin::Log {}, true)?;
        let store = ProfileStore::new(path.clone())?;
        assert_eq!(
            store.sftp_pins("work", &key, SftpPinList::Files)?[file],
            pin
        );
        assert_eq!(
            store.sftp_pins("work", &key, SftpPinList::Logs)?[file],
            SftpFilePin::Log {}
        );
        for list in [SftpPinList::Files, SftpPinList::Logs] {
            assert!(store.sftp_pins("work", &other, list)?.is_empty());
            assert!(store.sftp_pins("other", &key, list)?.is_empty());
        }
        let (_, before) = store.inspect("work")?;
        store.edit("work", "renamed", &before.options, &before.options)?;
        let (_, renamed) = store.inspect("renamed")?;
        store.duplicate(&renamed, "copy", &renamed.options)?;
        assert!(
            store
                .sftp_pins("copy", &key, SftpPinList::Files)?
                .is_empty()
        );
        assert!(store.sftp_pins("copy", &key, SftpPinList::Logs)?.is_empty());
        assert!(
            store
                .set_sftp_file_pin("renamed", &key, file, pin, true)
                .is_err()
        );
        assert!(
            store
                .set_sftp_file_pin("renamed", &key, file, SftpFilePin::Image {}, false)
                .is_err()
        );
        assert_eq!(
            store.sftp_pins("renamed", &key, SftpPinList::Files)?[file],
            pin
        );
        store.set_sftp_file_pin("renamed", &key, file, pin, false)?;
        assert_eq!(
            store.sftp_pins("renamed", &key, SftpPinList::Logs)?[file],
            SftpFilePin::Log {}
        );
        store.set_sftp_file_pin("renamed", &key, file, SftpFilePin::Log {}, false)?;
        let doc: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        assert!(doc["profiles"]["renamed"].get(FIELD).is_none());
        assert!(doc["profiles"]["renamed"].get(LOG_FIELD).is_none());
        assert_eq!(doc["profiles"]["renamed"]["extra"], 9);
        Ok(())
    }

    #[test]
    fn moving_a_full_catalog_pin_checks_the_exact_previous_column_and_list() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profiles.json");
        let key = peer("SHA256:original");
        let at = |column| SftpFilePin::Text {
            line: NonZeroUsize::new(8),
            column: NonZeroUsize::new(column),
        };
        let files: Pins = (0..LIMIT).map(|n| (format!("/app/{n}"), at(2))).collect();
        std::fs::write(
            &path,
            json!({"profiles":{"work":{
                "host":"Test.example","user":"pilot","auth":"none",
                "sftp_file_pins":[{"peer":key,"files":files}]
            }}})
            .to_string(),
        )?;
        let store = ProfileStore::new(path.clone())?;
        let update = |file, old, new| store.edit_sftp_file_pin("work", &key, file, old, Some(new));
        update("/app/0", Some(at(2)), at(4))?;
        let saved = std::fs::read(&path)?;
        assert!(update("/app/0", Some(at(2)), at(5)).is_err());
        assert!(update("/app/0", Some(at(4)), SftpFilePin::Log {}).is_err());
        assert!(update("/app/new", None, at(5)).is_err());
        assert_eq!(std::fs::read(&path)?, saved);
        let pins = store.sftp_pins("work", &key, SftpPinList::Files)?;
        assert_eq!(pins.len(), LIMIT);
        assert_eq!(pins["/app/0"], at(4));
        Ok(())
    }

    #[test]
    fn line_only_pins_are_unchanged_and_a_column_requires_a_line() {
        for legacy in [
            json!({"view":"text"}),
            json!({"view":"text","line":7}),
            json!({"view":"image"}),
            json!({"view":"log"}),
        ] {
            let pin: SftpFilePin = serde_json::from_value(legacy.clone()).unwrap();
            assert_eq!(serde_json::to_value(pin).unwrap(), legacy);
        }
        assert!(serde_json::from_value::<SftpFilePin>(json!({"view":"log","column":1})).is_err());
        for invalid in [
            json!({"view":"text","line":7,"column":0}),
            json!({"view":"text","column":1}),
            json!({"view":"image","column":1}),
        ] {
            let value = json!({"sftp_file_pins":[{"peer":peer("SHA256:one"),"files":{"/app/src":invalid}}]});
            assert!(read(&value, SftpPinList::Files).is_err(), "{invalid}");
        }
    }

    #[test]
    fn log_pins_cannot_change_viewer_or_shadow_a_file_pin() {
        let value = json!({"sftp_log_pins":[{"peer":peer("SHA256:one"), "files":{
            "/app/log":{"view":"text","line":3}
        }}]});
        assert!(read(&value, SftpPinList::Logs).is_err());
        assert!(read(&value, SftpPinList::Files).unwrap().is_empty());
    }

    #[test]
    fn pins_accept_only_unambiguous_files_and_valid_source_lines() {
        for invalid in [
            "/",
            "src/main.rs",
            "/srv/",
            "/a/../b",
            "/a/./b",
            "/a//b",
            "/a\\b",
            "/a\nb",
            "/   ",
            "/a\u{2028}b",
        ] {
            assert!(check_path(invalid).is_err(), "{invalid:?}");
        }
        assert!(check_path(&format!("/{}", "a".repeat(4096))).is_err());
        assert!(serde_json::from_value::<SftpFilePin>(json!({"view":"text","line":0})).is_err());
        assert_eq!(
            serde_json::from_value::<SftpFilePin>(json!({"view":"text"})).unwrap(),
            SftpFilePin::Text {
                line: None,
                column: None
            }
        );
    }
}
