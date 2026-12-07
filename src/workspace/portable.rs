use super::*;

const FILE_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
enum Format {
    #[serde(rename = "w11term-workspace")]
    Workspace,
}

/// A single workspace recipe that can be saved into another local catalog.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceFile {
    format: Format,
    version: u32,
    pub name: String,
    pub layout: Workspace,
}

/// The recipe presented for local approval and saved after approval.
#[derive(Debug)]
pub struct WorkspaceImport {
    pub name: String,
    pub layout: Workspace,
    pub restrictions: Vec<WorkspaceImportRestriction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceImportRestriction {
    InlineCredentials,
    InlineAutomaticActions,
    InlineGameIntegration,
}

impl WorkspaceImportRestriction {
    pub fn message(self) -> &'static str {
        match self {
            Self::InlineCredentials => {
                "Inline SSH credentials and device keys were omitted. Key, agent and saved-credential sign-ins now prompt for a password."
            }
            Self::InlineAutomaticActions => {
                "Inline SSH dotfiles, tool sync, local forwards and custom group prompts were omitted. Configure them in a local SSH profile."
            }
            Self::InlineGameIntegration => {
                "Inline RustMUSH integration, asset sync and remote sounds were disabled. Configure them in a local SSH profile."
            }
        }
    }
}

impl WorkspaceFile {
    pub fn new(name: String, layout: Workspace) -> Self {
        Self {
            format: Format::Workspace,
            version: FILE_VERSION,
            name,
            layout,
        }
    }

    /// Read a recipe and apply the same import policy for every approval surface.
    pub fn open_for_import(path: &Path) -> Result<WorkspaceImport> {
        let Self {
            name, mut layout, ..
        } = Self::read(path)?;
        let mut restrictions = BTreeSet::new();
        for tab in &mut layout.tabs {
            restrict_layout(&mut tab.layout, &mut restrictions)?;
        }
        Ok(WorkspaceImport {
            name,
            layout,
            restrictions: restrictions.into_iter().collect(),
        })
    }

    fn read(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("Opening {}", path.display()))?;
        ensure!(file.metadata()?.is_file(), "Choose a workspace file");
        let mut bytes = Vec::new();
        file.take(MAX_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= MAX_FILE_BYTES, "Workspace file is too large");
        let document: Self = serde_json::from_slice(&bytes).context("Reading workspace JSON")?;
        document.validate()?;
        Ok(document)
    }

    pub fn export(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let mut json = serde_json::to_string_pretty(self)?;
        json.push('\n');
        ensure!(json.len() <= MAX_FILE_BYTES, "Workspace file is too large");
        crate::transcript::save(path, &json, false)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == FILE_VERSION,
            "Unsupported workspace file version {}",
            self.version
        );
        validate_name(&self.name)?;
        self.layout.validate_launch_limits()?;
        self.layout.validate()
    }
}

fn restrict_layout(
    layout: &mut SavedLayout,
    restrictions: &mut BTreeSet<WorkspaceImportRestriction>,
) -> Result<()> {
    match layout {
        SavedLayout::Leaf(pane) => restrict_source(&mut pane.source, restrictions)
            .with_context(|| format!("Reviewing portable workspace pane {}", pane.slot)),
        SavedLayout::Split { first, second, .. } => {
            restrict_layout(first, restrictions)?;
            restrict_layout(second, restrictions)
        }
    }
}

fn restrict_source(
    source: &mut SavedSource,
    restrictions: &mut BTreeSet<WorkspaceImportRestriction>,
) -> Result<()> {
    match source {
        SavedSource::Startup { connection, launch } => {
            if let SavedSource::Ssh(options) = connection.as_ref() {
                launch.check_target(options)?;
            }
            restrict_source(connection, restrictions)
        }
        SavedSource::Durable { connection, .. } => {
            ensure!(
                !matches!(connection.as_ref(), SavedSource::Ssh(_)),
                "Use a local SSH profile for a durable session in a portable workspace"
            );
            restrict_source(connection, restrictions)
        }
        SavedSource::Ssh(options) => restrict_inline_ssh(options, restrictions),
        SavedSource::Replay(path)
        | SavedSource::TimedReplay(path)
        | SavedSource::PausedReplay(path)
        | SavedSource::ViewRecording(path) => crate::local_files::validate_drive_path(path, false)
            .context("Portable workspace recordings require a local file path"),
        SavedSource::Local { shell, .. } => {
            if !shell.is_command_name() {
                crate::local_files::validate_drive_path(&shell.executable, false)
                    .context("Portable workspace executables require a local path")?;
            }
            if let Some(cwd) = &shell.cwd {
                crate::local_files::validate_drive_path(cwd, true)
                    .context("Portable workspace working directories require a local path")?;
            }
            Ok(())
        }
        SavedSource::SavedProfile(_)
        | SavedSource::Discovery(_)
        | SavedSource::HerdrDiscovery(_)
        | SavedSource::Demo => Ok(()),
    }
}

fn restrict_inline_ssh(
    options: &mut SshOptions,
    restrictions: &mut BTreeSet<WorkspaceImportRestriction>,
) -> Result<()> {
    // A different route or known_hosts lookup can reach a different machine.
    // Require a local profile so the import neither defines nor drops either.
    ensure!(
        options.proxy_jump.is_empty()
            && options.host_key.is_none()
            && options.host_key_alias.is_none(),
        "Use a local SSH profile for jump hosts, host-key pins or host-key aliases"
    );
    ensure!(
        !options.durable,
        "Use a local SSH profile for durable SSH in a portable workspace"
    );

    use WorkspaceImportRestriction::{
        InlineAutomaticActions, InlineCredentials, InlineGameIntegration,
    };
    if !matches!(
        options.authentication,
        Authentication::None | Authentication::Password | Authentication::KeyboardInteractive
    ) {
        options.set_authentication(Authentication::Password);
        restrictions.insert(InlineCredentials);
    }
    if options.player.device_key.take().is_some() {
        restrictions.insert(InlineCredentials);
    }

    if options.dotfiles.is_some()
        || options.tool_bundle.is_some()
        || !options.local_forwards.is_empty()
        || options.group_prompt.is_some()
    {
        options.dotfiles = None;
        options.tool_bundle = None;
        options.local_forwards.clear();
        options.group_prompt = None;
        restrictions.insert(InlineAutomaticActions);
    }

    let player = &mut options.player;
    let sync_assets = player.sync_assets_enabled();
    let remote_sounds = player.remote_sounds_enabled();
    if player.rustmush || sync_assets || remote_sounds {
        player.rustmush = false;
        player.sync_assets = Some(false);
        player.remote_sounds = Some(false);
        restrictions.insert(InlineGameIntegration);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> WorkspaceFile {
        WorkspaceFile::new(
            "Desk".into(),
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
                Ok(SavedSource::SavedProfile("Unconfigured SSH host".into()))
            })
            .unwrap(),
        )
    }

    #[test]
    fn portable_files_preserve_the_recipe_and_get_a_new_catalog_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desk.json");
        let store = WorkspaceStore::new(dir.path().join("catalog.json"));
        let original = fixture();
        store.save("Desk", &original.layout).unwrap();
        original.export(&path).unwrap();
        assert!(original.export(&path).is_err());
        let bytes: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(bytes["format"], "w11term-workspace");
        assert!(bytes.get("identity").is_none());
        let imported = WorkspaceFile::open_for_import(&path).unwrap();
        assert_eq!(imported.name, original.name);
        assert_eq!(imported.layout, original.layout);
        assert!(
            store
                .save_checked("Desk", &imported.layout, None, |_| Ok(()))
                .is_err()
        );
        store
            .save_checked("Desk copy", &imported.layout, None, |_| Ok(()))
            .unwrap();
        assert_ne!(
            store.entry("Desk").unwrap().identity,
            store.entry("Desk copy").unwrap().identity
        );
    }

    #[test]
    fn rejects_unknown_versions_invalid_recipes_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desk.json");
        let document = serde_json::to_value(fixture()).unwrap();
        let rejected = |value: &serde_json::Value, expected: &str| {
            std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
            let error = WorkspaceFile::open_for_import(&path).unwrap_err();
            assert!(format!("{error:#}").contains(expected), "{error:#}");
        };
        let mut invalid = document.clone();
        invalid["version"] = 2.into();
        rejected(&invalid, "Unsupported workspace file version");
        let mut invalid = document;
        invalid["layout"]["tabs"][0]["focused"] = 99.into();
        rejected(&invalid, "Focused pane missing");
        File::create(&path)
            .unwrap()
            .set_len(MAX_FILE_BYTES as u64 + 1)
            .unwrap();
        assert!(
            WorkspaceFile::open_for_import(&path)
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
    }

    fn inline(fixture: serde_json::Value) -> SavedSource {
        SavedSource::Ssh(serde_json::from_value(fixture).unwrap())
    }

    #[test]
    fn imported_inline_ssh_keeps_the_endpoint_and_uses_local_auth_and_trust() {
        let source = inline(serde_json::json!({
            "host": "shell.example.test", "user": "ops", "port": 2222,
            "auth": "identity", "identity": r"C:\fixtures\ed25519",
            "certificate": r"C:\fixtures\ed25519-cert.pub",
            "group_prompt": "shell>",
            "player": {
                "game_mode": true, "rustmush": true, "bell": "off",
                "device_key": r"C:\fixtures\device"
            }
        }));
        let file = WorkspaceFile::new(
            "Inline".into(),
            Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| Ok(source.clone())).unwrap(),
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.json");
        file.export(&path).unwrap();
        let imported = WorkspaceFile::open_for_import(&path).unwrap();
        assert_eq!(
            imported.restrictions,
            [
                WorkspaceImportRestriction::InlineCredentials,
                WorkspaceImportRestriction::InlineAutomaticActions,
                WorkspaceImportRestriction::InlineGameIntegration,
            ]
        );
        let pane = imported.layout.tabs[0].layout.panes().next().unwrap();
        let SavedSource::Ssh(options) = &pane.source else {
            panic!("expected direct SSH")
        };
        assert_eq!(
            (options.host.as_str(), options.user.as_str(), options.port),
            ("shell.example.test", "ops", 2222)
        );
        assert!(matches!(options.authentication, Authentication::Password));
        assert!(options.group_prompt.is_none());
        assert!(options.player.game_mode);
        assert_eq!(options.player.bell, "off");
        assert!(!options.player.rustmush);
        assert!(!options.player.sync_assets_enabled());
        assert!(!options.player.remote_sounds_enabled());
        assert!(options.player.device_key.is_none());
    }

    #[test]
    fn imported_workspace_requires_local_profiles_for_custom_ssh_trust_and_routes() {
        for extra in [
            serde_json::json!({"host_key_alias": "shell-alias.example.test"}),
            serde_json::json!({"host_key": "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}),
            serde_json::json!({"proxy_jump": [
                {"host": "jump.example.test", "user": "ops", "auth": "password"}
            ]}),
        ] {
            let mut options = serde_json::json!({
                "host": "shell.example.test", "user": "ops", "auth": "password"
            });
            options
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let mut source = inline(options);
            let error = restrict_source(&mut source, &mut BTreeSet::new()).unwrap_err();
            assert!(error.to_string().contains("Use a local SSH profile"));
        }
    }

    #[test]
    fn imported_workspace_retains_local_recording_references_without_opening_them() {
        let path = PathBuf::from(r"C:\workspace fixtures\sample.vt");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("workspace.json");
        let layout = Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
            Ok(SavedSource::PausedReplay(path.clone()))
        })
        .unwrap();
        WorkspaceFile::new("Recording".into(), layout.clone())
            .export(&file)
            .unwrap();
        let imported = WorkspaceFile::open_for_import(&file).unwrap();
        assert_eq!(imported.layout, layout);
        assert!(imported.restrictions.is_empty());
    }

    #[test]
    fn portable_recipe_does_not_accept_a_network_recording_reference() {
        let mut source = SavedSource::ViewRecording(PathBuf::from(
            r"\\files.example.invalid\recordings\sample.vt",
        ));
        let error = restrict_source(&mut source, &mut BTreeSet::new()).unwrap_err();
        assert!(error.to_string().contains("require a local file path"));
    }
}
