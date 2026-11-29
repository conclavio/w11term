use super::{diagnostics::read_capture_flags, offline};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::Write,
    path::{self, Path, PathBuf},
};
use w11term::{
    control::Reply,
    workspace::{WorkspaceFile, WorkspacePreview, WorkspaceStore},
};

pub(super) const EXPORT_VERB: &str = "export-workspace";
pub(super) const EXPORT_HELP: &str = "w11term-cli export-workspace --name NAME --output-file PATH";
pub(super) const INSPECT_VERB: &str = "inspect-workspace-file";
pub(super) const INSPECT_HELP: &str = "w11term-cli inspect-workspace-file PATH [--profiles PATH]";
pub(super) const IMPORT_VERB: &str = "import-workspace";
pub(super) const IMPORT_HELP: &str = "w11term-cli import-workspace PATH [--name NAME]";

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
    let flags = read_capture_flags(INSPECT_VERB, rest.iter().cloned(), |flag| {
        flag == "--profiles"
    })?
    .flags;
    let document = WorkspaceFile::open(&path)?;
    let preview = WorkspacePreview::new(&document.name, &document.layout);
    let profile_check = if let Some(catalog) = flags.get("--profiles") {
        let store = offline::profile_store(Some(catalog))?;
        let profiles = store.load()?;
        Some(ProfileCheck {
            profiles_path: store.path().to_owned(),
            missing_ssh_profiles: preview
                .required_ssh_profiles()
                .filter(|name| !profiles.contains_key(*name))
                .collect(),
        })
    } else {
        None
    };
    let inspection = Inspection {
        file_path: &path,
        preview,
        profile_check,
    };
    reply(output, serde_json::to_value(inspection)?)
}

pub(super) fn import(args: &[String], output: &mut dyn Write) -> Result<()> {
    let (path, rest) = input_path(args)?;
    let flags =
        read_capture_flags(IMPORT_VERB, rest.iter().cloned(), |flag| flag == "--name")?.flags;
    let document = WorkspaceFile::open(&path)?;
    let name = flags.get("--name").unwrap_or(&document.name);
    WorkspaceStore::open()?.save_checked(name, &document.layout, None, |_| Ok(()))?;
    reply(output, receipt(name, &path, &document))
}

#[derive(Serialize)]
struct Inspection<'a> {
    file_path: &'a Path,
    #[serde(flatten)]
    preview: WorkspacePreview<'a>,
    profile_check: Option<ProfileCheck<'a>>,
}

#[derive(Serialize)]
struct ProfileCheck<'a> {
    profiles_path: PathBuf,
    missing_ssh_profiles: Vec<&'a str>,
}

fn input_path(args: &[String]) -> Result<(PathBuf, &[String])> {
    let (file, rest) = args
        .split_first()
        .context("Provide a workspace file path")?;
    ensure!(!file.starts_with("--"), "Provide a workspace file path");
    Ok((path::absolute(file)?, rest))
}

fn receipt(name: &str, path: &Path, document: &WorkspaceFile) -> Value {
    json!({
        "name": name,
        "file_path": path,
        "tab_count": document.layout.tabs.len(),
        "pane_count": document.layout.pane_count(),
    })
}

fn reply(output: &mut dyn Write, value: Value) -> Result<()> {
    serde_json::to_writer(&mut *output, &Reply::from_result(Ok(value)))?;
    writeln!(output)?;
    Ok(())
}
