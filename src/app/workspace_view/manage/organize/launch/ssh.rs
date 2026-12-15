use super::*;

pub(super) struct SshDraft {
    pub(super) directory: String,
    pub(super) command: String,
    original: SavedSource,
    reviewed: Result<Box<SshOptions>, String>,
}

impl SshDraft {
    pub(super) fn can_edit(&self) -> bool {
        self.reviewed.is_ok()
    }

    pub(super) fn fields(&self) -> StartupFields {
        StartupFields {
            directory: self.directory.clone(),
            command: self.command.clone(),
        }
    }

    pub(super) fn load(source: &SavedSource, profiles: &Path) -> anyhow::Result<Self> {
        let (connection, launch) = parts(source);
        anyhow::ensure!(
            matches!(
                connection,
                SavedSource::SavedProfile(_) | SavedSource::Ssh(_)
            ),
            "Startup settings require an ordinary SSH shell"
        );

        // Resolve the entire source, including any saved startup destination.
        // A stale command can be removed, never rebound to a different account.
        let reviewed = match resolve(source, profiles) {
            Ok(ssh) => Ok(Box::new(ssh)),
            Err(error) if launch.is_some() => Err(format!(
                "{error} Clear both fields to remove the saved startup settings."
            )),
            Err(error) => return Err(error),
        };
        Ok(Self {
            directory: launch.map(|s| s.directory.clone()).unwrap_or_default(),
            command: launch.map(|s| s.command.clone()).unwrap_or_default(),
            original: source.clone(),
            reviewed,
        })
    }

    pub(super) fn destination(&self) -> String {
        match &self.reviewed {
            Ok(ssh) => review::visible_text(&review::address(ssh)),
            Err(error) => error.clone(),
        }
    }

    pub(super) fn changed(&self) -> bool {
        match parts(&self.original).1 {
            Some(launch) => self.directory != launch.directory || self.command != launch.command,
            None => !self.empty(),
        }
    }

    fn empty(&self) -> bool {
        self.directory.is_empty() && self.command.is_empty()
    }

    pub(super) fn error(&self) -> Option<String> {
        self.startup().err().map(|error| error.to_string())
    }

    fn startup(&self) -> anyhow::Result<Option<SshStartup>> {
        if self.empty() {
            return Ok(None);
        }
        let ssh = self
            .reviewed
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        SshStartup::new(ssh, self.directory.clone(), self.command.clone()).map(Some)
    }

    pub(super) fn apply(&self, profiles: &Path) -> anyhow::Result<SavedSource> {
        let connection = parts(&self.original).0;
        let Some(launch) = self.startup()? else {
            return Ok(connection.clone());
        };
        if let SavedSource::SavedProfile(name) = connection {
            let latest = ProfileStore::new(profiles.to_owned())?.load()?;
            anyhow::ensure!(
                latest.get(name) == self.reviewed.as_deref().ok(),
                "The SSH profile changed. Reopen startup settings and review it again."
            );
        }
        Ok(SavedSource::Startup {
            connection: Box::new(connection.clone()),
            launch,
        })
    }
}

fn parts(source: &SavedSource) -> (&SavedSource, Option<&SshStartup>) {
    match source {
        SavedSource::Startup { connection, launch } => (connection, Some(launch)),
        _ => (source, None),
    }
}

fn resolve(source: &SavedSource, profiles: &Path) -> anyhow::Result<SshOptions> {
    let catalog = if matches!(parts(source).0, SavedSource::SavedProfile(_)) {
        ProfileStore::new(profiles.to_owned())?
            .load()
            .context("Could not read the SSH profiles.")?
    } else {
        BTreeMap::new()
    };
    let Source::Ssh(ssh) = source.resolve(&catalog)? else {
        anyhow::bail!("Startup settings require SSH")
    };
    anyhow::ensure!(
        !ssh.durable && !ssh.player.rustmush,
        "Startup settings require an ordinary SSH shell."
    );
    Ok(ssh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ssh() -> SshOptions {
        serde_json::from_value(json!({
            "host": "ops.test", "user": "alice", "auth": "none"
        }))
        .unwrap()
    }

    fn write_profile(path: &Path, options: &SshOptions) {
        let document = json!({"profiles": {"Ops": options}});
        std::fs::write(path, document.to_string()).unwrap();
    }

    #[test]
    fn named_startup_keeps_the_reference_and_rechecks_the_whole_profile() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let mut options = ssh();
        write_profile(&path, &options);
        let source = SavedSource::SavedProfile("Ops".into());
        let mut draft = SshDraft::load(&source, &path).unwrap();
        assert!(!draft.changed());
        draft.directory = "/srv/project".into();
        draft.command = "pwd".into();
        assert!(draft.changed());
        let updated = draft.apply(&path).unwrap();
        let (connection, launch) = parts(&updated);
        assert_eq!(connection, &source);
        assert_eq!(launch.unwrap().command, "pwd");
        let mut reopened = SshDraft::load(&updated, &path).unwrap();
        assert!(!reopened.changed());
        assert_eq!(reopened.directory, "/srv/project");
        reopened.command = "ls".into();

        // Same account, changed options. Even this requires a fresh review.
        options.remote_starting_directory = "/other".into();
        write_profile(&path, &options);
        assert!(reopened.apply(&path).is_err());
        assert!(draft.apply(&path).is_err());
    }

    #[test]
    fn missing_or_retargeted_profiles_only_allow_removing_old_startup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let mut options = ssh();
        let connection = SavedSource::SavedProfile("Ops".into());
        let source = SavedSource::Startup {
            connection: Box::new(connection.clone()),
            launch: SshStartup::new(&options, "/work".into(), "pwd".into()).unwrap(),
        };
        assert!(SshDraft::load(&connection, &path).is_err());
        for retargeted in [false, true] {
            if retargeted {
                options.host_key_alias = Some("other.test".into());
                write_profile(&path, &options);
            }
            let mut draft = SshDraft::load(&source, &path).unwrap();
            assert!(draft.error().is_some());
            assert!(draft.apply(&path).is_err());
            draft.command.clear();
            assert!(draft.apply(&path).is_err());
            draft.directory.clear();
            assert!(draft.changed());
            assert_eq!(draft.error(), None);
            assert_eq!(draft.apply(dir.path()).unwrap(), connection);
        }
    }

    #[test]
    fn inline_settings_mask_the_account_and_validate_without_a_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let mut options = ssh();
        options.user = "alice:private".into();
        let source = SavedSource::Ssh(Box::new(options));
        let mut draft = SshDraft::load(&source, dir.path()).unwrap();
        assert!(!draft.destination().contains("private"));
        assert!(draft.destination().contains("ops.test"));
        draft.directory = "relative".into();
        assert!(draft.error().is_some());
        assert!(draft.apply(dir.path()).is_err());
        draft.directory = "/work".into();
        draft.command = "  ".into();
        let saved = draft.apply(dir.path()).unwrap();
        let (connection, launch) = parts(&saved);
        assert_eq!(connection, &source);
        assert_eq!(launch.unwrap().command, "  ");
    }

    #[test]
    fn only_ordinary_shells_can_add_startup_settings() {
        let mut durable = ssh();
        durable.durable = true;
        let mut game = ssh();
        game.player.rustmush = true;
        for source in [
            SavedSource::Demo,
            SavedSource::Discovery("Ops".into()),
            SavedSource::Ssh(Box::new(durable)),
            SavedSource::Ssh(Box::new(game)),
        ] {
            assert!(SshDraft::load(&source, Path::new(".")).is_err());
        }
    }
}
