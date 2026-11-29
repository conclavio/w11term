use super::{diagnostics::read_capture_flags, offline};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{self, Path, PathBuf},
};
use w11term::{
    control::{Reply, WorkspaceProfileReplacement, workspace_profile_replacements},
    workspace::{WorkspaceFile, WorkspacePreview, WorkspaceStore},
};

pub(super) const EXPORT_VERB: &str = "export-workspace";
pub(super) const EXPORT_HELP: &str = "w11term-cli export-workspace --name NAME --output-file PATH";
pub(super) const INSPECT_VERB: &str = "inspect-workspace-file";
pub(super) const INSPECT_HELP: &str =
    "w11term-cli inspect-workspace-file PATH [--profiles PATH] [--replace OLD NEW ...]";
pub(super) const IMPORT_VERB: &str = "import-workspace";
pub(super) const IMPORT_HELP: &str =
    "w11term-cli import-workspace PATH [--name NAME] [--profiles PATH] [--replace OLD NEW ...]";

pub(super) fn export(args: &[String], output: &mut dyn Write) -> Result<()> {
    let flags = read_capture_flags(EXPORT_VERB, args.iter().cloned(), |flag| {
        matches!(flag, "--name" | "--output-file")
    })?
    .flags;
    let name = flags.get("--name").context("Provide --name NAME")?;
    let path = path::absolute(
        flags
            .get("--output-file")
            .context("Provide --output-file PATH")?,
    )?;
    let layout = WorkspaceStore::open()?.entry(name)?.layout;
    let document = WorkspaceFile::new(name.clone(), layout);
    document.export(&path)?;
    reply(output, receipt(name, &path, &document))
}

pub(super) fn inspect(args: &[String], output: &mut dyn Write) -> Result<()> {
    let (path, rest) = input_path(args)?;
    let options = FileOptions::parse(INSPECT_VERB, rest)?;
    let prepared = Prepared::open(&path, options)?;
    reply(
        output,
        Inspection {
            file_path: &path,
            preview: WorkspacePreview::new(&prepared.document.name, &prepared.document.layout),
            profile_check: prepared.profile_check,
            profile_remap: prepared.profile_remap,
        },
    )
}

pub(super) fn import(args: &[String], output: &mut dyn Write) -> Result<()> {
    let (path, rest) = input_path(args)?;
    let options = FileOptions::parse(IMPORT_VERB, rest)?;
    let name = options.name;
    let prepared = Prepared::open(&path, options)?;
    let name = name.unwrap_or(&prepared.document.name);
    WorkspaceStore::open()?.save_checked(name, &prepared.document.layout, None, |_| Ok(()))?;
    reply(
        output,
        ImportReceipt {
            workspace: receipt(name, &path, &prepared.document),
            profile_check: prepared.profile_check,
            profile_remap: prepared.profile_remap,
        },
    )
}

#[derive(Default)]
struct FileOptions<'a> {
    name: Option<&'a str>,
    profiles: Option<&'a str>,
    replacements: Option<BTreeMap<String, String>>,
}

impl<'a> FileOptions<'a> {
    fn parse(verb: &str, args: &'a [String]) -> Result<Self> {
        let mut options = Self::default();
        let mut pairs = Vec::new();
        let mut args = args.iter().map(String::as_str);
        while let Some(flag) = args.next() {
            let mut value = || {
                args.next()
                    .with_context(|| format!("{flag} requires a value"))
            };
            let target = match flag {
                "--name" if verb == IMPORT_VERB => &mut options.name,
                "--profiles" => &mut options.profiles,
                "--replace" => {
                    let missing = value()?.to_owned();
                    let replacement = args
                        .next()
                        .context("--replace requires a replacement profile name")?
                        .to_owned();
                    pairs.push(WorkspaceProfileReplacement {
                        missing,
                        replacement,
                    });
                    continue;
                }
                _ => bail!("Unsupported option {flag} for {verb}"),
            };
            ensure!(target.is_none(), "Specify {flag} only once");
            *target = Some(value()?);
        }
        if !pairs.is_empty() {
            options.replacements = Some(workspace_profile_replacements(&pairs)?);
        }
        Ok(options)
    }
}

struct Prepared {
    document: WorkspaceFile,
    profile_check: Option<ProfileCheck>,
    profile_remap: Option<ProfileRemap>,
}

impl Prepared {
    fn open(path: &Path, options: FileOptions<'_>) -> Result<Self> {
        let mut document = WorkspaceFile::open(path)?;
        if options.profiles.is_none() && options.replacements.is_none() {
            return Ok(Self {
                document,
                profile_check: None,
                profile_remap: None,
            });
        }
        let store = offline::profile_store(options.profiles)?;
        let profiles = store.load()?;
        let profile_remap = if let Some(replacements) = options.replacements {
            let (layout, updated_panes) = document
                .layout
                .remap_ssh_profiles(&replacements, &profiles)?;
            document.layout = layout;
            Some(ProfileRemap {
                replacements,
                updated_panes,
            })
        } else {
            None
        };
        let profile_check = ProfileCheck {
            profiles_path: store.path().to_owned(),
            missing_ssh_profiles: document
                .layout
                .referenced_ssh_profiles()
                .filter(|name| !profiles.contains_key(*name))
                .map(str::to_owned)
                .collect(),
        };
        Ok(Self {
            document,
            profile_check: Some(profile_check),
            profile_remap,
        })
    }
}

#[derive(Serialize)]
struct Inspection<'a> {
    file_path: &'a Path,
    #[serde(flatten)]
    preview: WorkspacePreview<'a>,
    profile_check: Option<ProfileCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_remap: Option<ProfileRemap>,
}

#[derive(Serialize)]
struct ProfileCheck {
    profiles_path: PathBuf,
    missing_ssh_profiles: BTreeSet<String>,
}

#[derive(Serialize)]
struct ProfileRemap {
    replacements: BTreeMap<String, String>,
    updated_panes: usize,
}

#[derive(Serialize)]
struct ImportReceipt<'a> {
    #[serde(flatten)]
    workspace: Receipt<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_check: Option<ProfileCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_remap: Option<ProfileRemap>,
}

#[derive(Serialize)]
struct Receipt<'a> {
    name: &'a str,
    file_path: &'a Path,
    tab_count: usize,
    pane_count: usize,
}

fn input_path(args: &[String]) -> Result<(PathBuf, &[String])> {
    let (file, rest) = args
        .split_first()
        .context("Provide a workspace file path")?;
    ensure!(!file.starts_with("--"), "Provide a workspace file path");
    Ok((path::absolute(file)?, rest))
}

fn receipt<'a>(name: &'a str, path: &'a Path, document: &WorkspaceFile) -> Receipt<'a> {
    Receipt {
        name,
        file_path: path,
        tab_count: document.layout.tabs.len(),
        pane_count: document.layout.pane_count(),
    }
}

fn reply(output: &mut dyn Write, value: impl Serialize) -> Result<()> {
    serde_json::to_writer(
        &mut *output,
        &Reply::from_result(Ok(serde_json::to_value(value)?)),
    )?;
    writeln!(output)?;
    Ok(())
}
