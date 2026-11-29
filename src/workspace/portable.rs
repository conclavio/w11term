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

impl WorkspaceFile {
    pub fn new(name: String, layout: Workspace) -> Self {
        Self {
            format: Format::Workspace,
            version: FILE_VERSION,
            name,
            layout,
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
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
        self.layout.validate()
    }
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
        let imported = WorkspaceFile::open(&path).unwrap();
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
            let error = WorkspaceFile::open(&path).unwrap_err();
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
            WorkspaceFile::open(&path)
                .unwrap_err()
                .to_string()
                .contains("too large")
        );
    }
}
