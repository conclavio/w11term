use super::{diagnostics::read_capture_flags, offline};
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Write},
    path::{self, Path, PathBuf},
};
use w11term::{
    control::{Reply, WorkspaceProfileReplacement, workspace_profile_replacements},
    options::{SshOptions, default_profiles_path},
    profiles::ProfileStore,
    workspace::{
        Workspace, WorkspaceFile, WorkspaceImport, WorkspaceImportRestriction, WorkspacePreview,
        WorkspaceStore, validate_name,
    },
};

pub(super) const EXPORT_VERB: &str = "export-workspace";
pub(super) const EXPORT_HELP: &str = "w11term-cli export-workspace --name NAME --output-file PATH";
pub(super) const INSPECT_VERB: &str = "inspect-workspace-file";
pub(super) const INSPECT_HELP: &str =
    "w11term-cli inspect-workspace-file PATH [--profiles PATH] [--replace OLD NEW ...]";
pub(super) const IMPORT_VERB: &str = "import-workspace";
pub(super) const IMPORT_HELP: &str = concat!(
    "w11term-cli import-workspace PATH [--name NAME] [--profiles PATH] [--replace OLD NEW ...] ",
    "[--review TOKEN]\nReview the launch recipe first. Repeat with the review token to save it."
);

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
    reply(output, receipt(name, &path, &document.layout))
}

pub(super) fn inspect(args: &[String], output: &mut dyn Write) -> Result<()> {
    let (path, rest) = input_path(args)?;
    let options = FileOptions::parse(INSPECT_VERB, rest)?;
    let prepared = Prepared::open(&path, options, Purpose::Inspect)?;
    reply(
        output,
        Inspection {
            file_path: &path,
            preview: WorkspacePreview::new(&prepared.document.name, &prepared.document.layout),
            recipe: &prepared.document.layout,
            restrictions: &prepared.document.restrictions,
            resolved_ssh_profiles: prepared
                .profile_check
                .is_some()
                .then(|| prepared.resolved_ssh_profiles()),
            profile_check: prepared.profile_check.as_ref(),
            profile_remap: prepared.profile_remap.as_ref(),
        },
    )
}

pub(super) fn import(args: &[String], output: &mut dyn Write) -> Result<()> {
    let (path, rest) = input_path(args)?;
    let options = FileOptions::parse(IMPORT_VERB, rest)?;
    let name = options.name;
    let requested_review = options.review;
    let explicit_profile_check = options.profiles.is_some() || options.replacements.is_some();
    let prepared = Prepared::open(&path, options, Purpose::Import)?;
    let name = name.unwrap_or(&prepared.document.name);
    validate_name(name)?;
    let store = WorkspaceStore::open()?;
    let workspace_catalog_path = path::absolute(store.path())?;
    let token = prepared.review_token(name, &path, &workspace_catalog_path)?;
    let applied = if let Some(requested) = requested_review {
        ensure!(
            requested == token,
            "Workspace import review is stale or does not match. Run import-workspace without --review to review again."
        );
        store.save_checked(name, &prepared.document.layout, None, |_| Ok(()))?;
        true
    } else {
        false
    };
    reply(
        output,
        ImportReceipt {
            workspace: receipt(name, &path, &prepared.document.layout),
            workspace_catalog_path: &workspace_catalog_path,
            applied,
            review: (!applied).then_some(token.as_str()),
            recipe: (!applied).then_some(&prepared.document.layout),
            restrictions: &prepared.document.restrictions,
            resolved_ssh_profiles: (!applied).then(|| prepared.resolved_ssh_profiles()),
            profile_check: if !applied || explicit_profile_check {
                prepared.profile_check.as_ref()
            } else {
                None
            },
            profile_remap: prepared.profile_remap.as_ref(),
        },
    )
}

#[derive(Default)]
struct FileOptions<'a> {
    name: Option<&'a str>,
    profiles: Option<&'a str>,
    replacements: Option<BTreeMap<String, String>>,
    review: Option<&'a str>,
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
                "--review" if verb == IMPORT_VERB => &mut options.review,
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

enum Purpose {
    Inspect,
    Import,
}

struct Prepared {
    document: WorkspaceImport,
    profile_check: Option<ProfileCheck>,
    profile_remap: Option<ProfileRemap>,
    referenced_profiles: BTreeMap<String, SshOptions>,
}

impl Prepared {
    fn open(path: &Path, options: FileOptions<'_>, purpose: Purpose) -> Result<Self> {
        let mut document = WorkspaceFile::open_for_import(path)?;
        if matches!(purpose, Purpose::Inspect)
            && options.profiles.is_none()
            && options.replacements.is_none()
        {
            return Ok(Self {
                document,
                profile_check: None,
                profile_remap: None,
                referenced_profiles: BTreeMap::new(),
            });
        }
        let store = match (purpose, options.profiles) {
            (Purpose::Import, None) => default_import_profile_store()?,
            _ => offline::profile_store(options.profiles)?,
        };
        let profiles = store.load()?;
        let profile_remap = if let Some(replacements) = options.replacements {
            let (layout, updated_panes) = document
                .layout
                .remap_ssh_profiles(&replacements, &profiles)?;
            layout.validate()?;
            document.layout = layout;
            Some(ProfileRemap {
                replacements,
                updated_panes,
            })
        } else {
            None
        };
        let referenced_names: BTreeSet<_> = document.layout.referenced_ssh_profiles().collect();
        let profile_check = ProfileCheck {
            profiles_path: store.path().to_owned(),
            missing_ssh_profiles: referenced_names
                .iter()
                .copied()
                .filter(|name| !profiles.contains_key(*name))
                .map(str::to_owned)
                .collect(),
        };
        let referenced_profiles = profiles
            .into_iter()
            .filter(|(name, _)| referenced_names.contains(name.as_str()))
            .collect();
        Ok(Self {
            document,
            profile_check: Some(profile_check),
            profile_remap,
            referenced_profiles,
        })
    }

    fn review_token(&self, name: &str, source: &Path, workspace_catalog: &Path) -> Result<String> {
        // Bind the complete options of the referenced profiles while reporting only their routes.
        let mut digest = Sha256::new_with_prefix(b"w11term-workspace-import-v2\0");
        digest.update(serde_json::to_vec(&(
            name,
            source,
            workspace_catalog,
            &self.document.layout,
            &self.document.restrictions,
            &self.profile_check,
            &self.profile_remap,
            &self.referenced_profiles,
        ))?);
        Ok(digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }

    fn resolved_ssh_profiles(&self) -> BTreeMap<&str, ResolvedProfile<'_>> {
        self.referenced_profiles
            .iter()
            .map(|(name, profile)| (name.as_str(), ResolvedProfile::from(profile)))
            .collect()
    }
}

fn default_import_profile_store() -> Result<ProfileStore> {
    let catalog = path::absolute(default_profiles_path()?)?;
    match catalog.metadata() {
        Ok(metadata) => ensure!(
            metadata.is_file(),
            "The profile catalog must be a regular file"
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Opening profile catalog {}", catalog.display()));
        }
    }
    ProfileStore::new(catalog)
}

#[derive(Serialize)]
struct Inspection<'a> {
    file_path: &'a Path,
    #[serde(flatten)]
    preview: WorkspacePreview<'a>,
    recipe: &'a Workspace,
    #[serde(skip_serializing_if = "<[WorkspaceImportRestriction]>::is_empty")]
    restrictions: &'a [WorkspaceImportRestriction],
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_ssh_profiles: Option<BTreeMap<&'a str, ResolvedProfile<'a>>>,
    profile_check: Option<&'a ProfileCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_remap: Option<&'a ProfileRemap>,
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
struct ResolvedEndpoint<'a> {
    host: &'a str,
    user: &'a str,
    port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_key_alias: Option<&'a str>,
}

#[derive(Serialize)]
struct ResolvedProfile<'a> {
    #[serde(flatten)]
    target: ResolvedEndpoint<'a>,
    proxy_jump: Vec<ResolvedEndpoint<'a>>,
}

impl<'a> From<&'a SshOptions> for ResolvedProfile<'a> {
    fn from(profile: &'a SshOptions) -> Self {
        Self {
            target: ResolvedEndpoint {
                host: &profile.host,
                user: &profile.user,
                port: profile.port,
                host_key: profile.host_key.as_deref(),
                host_key_alias: profile.host_key_alias.as_deref(),
            },
            proxy_jump: profile
                .proxy_jump
                .iter()
                .map(|hop| ResolvedEndpoint {
                    host: &hop.host,
                    user: &hop.user,
                    port: hop.port,
                    host_key: hop.host_key.as_deref(),
                    host_key_alias: hop.host_key_alias.as_deref(),
                })
                .collect(),
        }
    }
}

#[derive(Serialize)]
struct ImportReceipt<'a> {
    #[serde(flatten)]
    workspace: Receipt<'a>,
    workspace_catalog_path: &'a Path,
    applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    recipe: Option<&'a Workspace>,
    #[serde(skip_serializing_if = "<[WorkspaceImportRestriction]>::is_empty")]
    restrictions: &'a [WorkspaceImportRestriction],
    #[serde(skip_serializing_if = "Option::is_none")]
    resolved_ssh_profiles: Option<BTreeMap<&'a str, ResolvedProfile<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_check: Option<&'a ProfileCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_remap: Option<&'a ProfileRemap>,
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

fn receipt<'a>(name: &'a str, path: &'a Path, layout: &Workspace) -> Receipt<'a> {
    Receipt {
        name,
        file_path: path,
        tab_count: layout.tabs.len(),
        pane_count: layout.pane_count(),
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
