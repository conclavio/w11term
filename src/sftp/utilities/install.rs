use super::*;
use futures_util::{StreamExt, stream::FuturesUnordered};
use russh::ChannelMsg;
use std::collections::BTreeMap;

mod prune;
mod remote_digest;
mod repair;

use repair::RepairTool;

const MANIFEST: &str = ".w11term-manifest.json";
const MANIFEST_LIMIT: text_preview::PreviewLimit = text_preview::PreviewLimit {
    bytes: MAX_MANIFEST,
    name: "Retained tool manifest",
    limit: "the 32 KiB tool manifest limit",
};
const LOCK_READY: &[u8] = b"w11term-tools-locked-v1\n";
const MAX_INSPECTED_BUNDLES: usize = 32;
const MAX_LISTED_VERSIONS: usize = 32;
const MUTATING: &str =
    "Tool bundle activation did not finish. Preview again to check the active version.";

fn valid_tool_permissions(attrs: &FileAttributes) -> bool {
    attrs.permissions.is_some_and(valid_tool_mode)
}

fn valid_tool_mode(mode: u32) -> bool {
    mode & 0o170000 == 0o100000 && mode & 0o100 != 0 && mode & 0o7022 == 0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StoredTool {
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Release {
    pub name: String,
    pub bin_directory: String,
    pub architecture: UtilityArchitecture,
    pub tools: Vec<StoredTool>,
}

fn rollback_tool_changes(active: &[StoredTool], retained: &[StoredTool]) -> Vec<Value> {
    let mut by_name = BTreeMap::new();
    for tool in active {
        by_name.entry(tool.name.as_str()).or_insert((None, None)).0 = Some(tool);
    }
    for tool in retained {
        by_name.entry(tool.name.as_str()).or_insert((None, None)).1 = Some(tool);
    }
    let pin = |tool: &StoredTool| json!({ "sha256": tool.sha256, "bytes": tool.bytes });
    by_name
        .into_iter()
        .map(|(name, (before, after))| {
            let action = match (before, after) {
                (Some(before), Some(after)) if before == after => "keep",
                (Some(_), Some(_)) => "change",
                (None, Some(_)) => "add",
                (Some(_), None) => "remove",
                (None, None) => unreachable!("each command came from at least one release"),
            };
            json!({ "name": name, "action": action, "before": before.map(pin), "after": after.map(pin) })
        })
        .collect()
}

impl Release {
    pub(super) fn id(&self) -> Result<String> {
        let mut digest = Sha256::new_with_prefix(b"w11term-tools-release-v1\0");
        digest.update(serde_json::to_vec(self)?);
        Ok(digest_hex(digest))
    }

    fn validate(
        &self,
        name: &str,
        architecture: Option<UtilityArchitecture>,
        id: &str,
    ) -> Result<()> {
        let valid_tools = self.tools.len() <= 16
            && self
                .tools
                .windows(2)
                .all(|pair| pair[0].name < pair[1].name)
            && self.tools.iter().all(|tool| {
                safe_component(&tool.name)
                    && !tool.name.starts_with(['.', '-'])
                    && (1..=build::MAX_BINARY).contains(&tool.bytes)
                    && normalize_sha256(&tool.sha256).is_ok_and(|hash| tool.sha256 == hash)
            });
        ensure!(
            valid_tools
                && self.tools.iter().map(|tool| tool.bytes).sum::<u64>() <= MAX_LOCAL_BUILD_BYTES
                && self.name == name
                && architecture.is_none_or(|expected| self.architecture == expected)
                && valid_bin_directory(&self.bin_directory)
                && self.id()? == id,
            "Retained tool manifest does not match the reviewed version {id}"
        );
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct InstalledTool {
    pub name: String,
    pub bundle: String,
    pub path: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct InstalledTools {
    pub tools: Vec<InstalledTool>,
    pub skipped_bundles: usize,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct ToolBundleVersions {
    pub versions: Vec<RetainedToolVersion>,
    pub skipped_bundles: usize,
    pub omitted_versions: usize,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct RetainedToolVersion {
    pub bundle: String,
    pub bundle_sha256: String,
    pub active: bool,
    pub held: bool,
    pub modified: Option<u32>,
}

#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub(super) struct Selector {
    pub conflict: bool,
    pub version: Option<String>,
    pub manual: bool,
}

pub(super) struct InstallPlan {
    pub report: Value,
    pub release: Release,
    // A retained executable has no Windows fallback and must be copied from the active release.
    pub selected: Vec<(StoredTool, Option<PathBuf>)>,
    pub selector: Selector,
    pub bin: DirectoryPlan,
    pub managed: DirectoryPlan,
    pub home: String,
    pub store: String,
    pub id: Option<String>,
    pub manual: bool,
    pub configure_launchers: bool,
    pub(super) repairs: Vec<RepairTool>,
}

impl Engine {
    pub(in crate::sftp) async fn installed_tools(
        &self,
        cancel: Option<&TransferCancel>,
    ) -> Result<InstalledTools> {
        let home = self.dotfile_home().await?;
        let names = self.tool_bundle_names(&home, cancel).await?;
        let mut installed = InstalledTools {
            skipped_bundles: names.len().saturating_sub(MAX_INSPECTED_BUNDLES),
            ..Default::default()
        };
        for name in names.into_iter().take(MAX_INSPECTED_BUNDLES) {
            ensure!(
                !cancel.is_some_and(TransferCancel::is_cancelled),
                "Installed tools lookup cancelled"
            );
            match self.installed_bundle_tools(&home, &name).await {
                Ok(tools) => installed.tools.extend(tools),
                Err(error) if error.downcast_ref::<Error>().is_some_and(transport_error) => {
                    return Err(error);
                }
                Err(_) => installed.skipped_bundles += 1,
            }
        }
        installed
            .tools
            .sort_unstable_by(|a, b| (&a.name, &a.bundle).cmp(&(&b.name, &b.bundle)));
        Ok(installed)
    }

    async fn tool_bundle_names(
        &self,
        home: &str,
        cancel: Option<&TransferCancel>,
    ) -> Result<BTreeSet<String>> {
        let directory = self.utility_directories(home, STORE).await?;
        ensure!(
            directory.blocked_at.is_none(),
            "Managed tool directory is blocked"
        );
        if !directory.create.is_empty() {
            return Ok(BTreeSet::new());
        }
        let root = under_home(home, STORE);
        Ok(self
            .read_directory(&root, cancel, true)
            .await?
            .into_iter()
            .filter_map(|entry| {
                let name = entry.filename;
                (safe_component(&name)
                    && !name.starts_with('.')
                    && EntryKind::from_permissions(entry.attrs.permissions)
                        == Some(EntryKind::Directory))
                .then_some(name)
            })
            .collect())
    }

    pub(in crate::sftp) async fn tool_bundle_versions(
        &self,
        cancel: Option<&TransferCancel>,
    ) -> Result<ToolBundleVersions> {
        let home = self.dotfile_home().await?;
        let names = self.tool_bundle_names(&home, cancel).await?;
        let mut result = ToolBundleVersions {
            skipped_bundles: names.len().saturating_sub(MAX_INSPECTED_BUNDLES),
            ..Default::default()
        };
        for name in names.into_iter().take(MAX_INSPECTED_BUNDLES) {
            ensure!(
                !cancel.is_some_and(TransferCancel::is_cancelled),
                "Tool history lookup cancelled"
            );
            match self.retained_versions(&home, &name, cancel).await {
                Ok(versions) => {
                    result.omitted_versions += versions.len().saturating_sub(MAX_LISTED_VERSIONS);
                    result
                        .versions
                        .extend(versions.into_iter().take(MAX_LISTED_VERSIONS));
                }
                Err(error) if error.downcast_ref::<Error>().is_some_and(transport_error) => {
                    return Err(error);
                }
                Err(_) => result.skipped_bundles += 1,
            }
        }
        Ok(result)
    }

    async fn retained_versions(
        &self,
        home: &str,
        name: &str,
        cancel: Option<&TransferCancel>,
    ) -> Result<Vec<RetainedToolVersion>> {
        let relative = format!("{STORE}/{name}");
        let store = under_home(home, &relative);
        let directory = self
            .utility_directories(home, &format!("{relative}/versions"))
            .await?;
        ensure!(
            directory.blocked_at.is_none(),
            "The retained tool directory is blocked"
        );
        if !directory.create.is_empty() {
            return Ok(Vec::new());
        }
        let selector = self.utility_selector_state(&store, &directory).await?;
        let mut seen = BTreeSet::new();
        let mut versions = Vec::new();
        for entry in self
            .read_directory(&format!("{store}/versions"), cancel, true)
            .await?
        {
            let id = entry.filename;
            if EntryKind::from_permissions(entry.attrs.permissions) == Some(EntryKind::Directory)
                && normalize_sha256(&id).is_ok_and(|normalized| normalized == id)
                && seen.insert(id.clone())
            {
                let active = selector.version.as_deref() == Some(id.as_str());
                versions.push(RetainedToolVersion {
                    bundle: name.to_owned(),
                    bundle_sha256: id,
                    active,
                    held: active && selector.manual,
                    modified: entry.attrs.mtime,
                });
            }
        }
        versions.sort_unstable_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then_with(|| b.modified.cmp(&a.modified))
                .then_with(|| a.bundle_sha256.cmp(&b.bundle_sha256))
        });
        Ok(versions)
    }

    async fn installed_bundle_tools(&self, home: &str, name: &str) -> Result<Vec<InstalledTool>> {
        let relative = format!("{STORE}/{name}");
        let store = under_home(home, &relative);
        let managed = self
            .utility_directories(home, &format!("{relative}/versions"))
            .await?;
        let selector = self.utility_selector_state(&store, &managed).await?;
        ensure!(!selector.conflict, "Invalid active tool bundle selector");
        let Some(id) = &selector.version else {
            return Ok(Vec::new());
        };
        let release = self
            .utility_release_manifest(&store, name, None, id)
            .await?;
        let bin = self
            .utility_directories(home, &release.bin_directory)
            .await?;
        let launchers = self.launcher_actions(home, &store, &release, &bin).await?;
        let mut tools = Vec::new();
        for (tool, (path, action)) in release.tools.into_iter().zip(launchers) {
            if action != "managed" {
                continue;
            }
            let executable = format!("{store}/versions/{id}/{}", tool.name);
            if self.utility_lstat(&executable).await?.is_some_and(|attrs| {
                valid_tool_permissions(&attrs) && attrs.size == Some(tool.bytes)
            }) {
                tools.push(InstalledTool {
                    name: tool.name,
                    bundle: name.to_owned(),
                    path,
                });
            }
        }
        self.check_selector(&store, &selector).await?;
        Ok(tools)
    }

    pub(in crate::sftp) async fn installed_tool_bin_directory(
        &self,
        home: &str,
        name: &str,
        id: &str,
        require_launchers: bool,
    ) -> Result<String> {
        let store = managed_tool_store(home, name)?;
        let managed = self
            .utility_directories(home, &format!("{STORE}/{name}/versions"))
            .await?;
        let selector = self.utility_selector_state(&store, &managed).await?;
        ensure!(
            !selector.conflict && selector.version.as_deref() == Some(id),
            "The installed tool bundle changed. Review the installation again."
        );
        let release = self
            .utility_release_manifest(&store, name, None, id)
            .await?;
        if !require_launchers {
            self.check_selector(&store, &selector).await?;
            return Ok(release.bin_directory);
        }
        let bin = self
            .utility_directories(home, &release.bin_directory)
            .await?;
        let launchers = self.launcher_actions(home, &store, &release, &bin).await?;
        for (tool, (launcher, action)) in release.tools.iter().zip(launchers) {
            ensure!(
                action == "managed",
                "The managed launcher changed at {launcher}"
            );
            let executable = format!("{store}/versions/{id}/{}", tool.name);
            ensure!(
                self.tool_file_attrs(&executable).await?.size == Some(tool.bytes),
                "The installed executable changed at {executable}"
            );
        }
        self.check_selector(&store, &selector).await?;
        Ok(release.bin_directory)
    }

    pub(in crate::sftp) async fn save_installed_tool_bundle(
        &self,
        name: &str,
        id: &str,
        directory: &Path,
        cancel: Option<&TransferCancel>,
    ) -> Result<(PathBuf, String)> {
        let id = normalize_sha256(id)?;
        let home = self.dotfile_home().await?;
        let store = managed_tool_store(&home, name)?;
        let managed = self
            .utility_directories(&home, &format!("{STORE}/{name}/versions"))
            .await?;
        let selector = self.utility_selector_state(&store, &managed).await?;
        ensure!(
            !selector.conflict && selector.version.as_deref() == Some(id.as_str()),
            "The active tool bundle changed. Refresh bundle versions."
        );
        let release = self
            .utility_release_manifest(&store, name, None, &id)
            .await?;
        ensure!(
            !release.tools.is_empty(),
            "This active release contains no SSH tools to save"
        );
        let directory = std::path::absolute(directory)?;
        let staging = tokio::task::spawn_blocking(move || -> Result<_> {
            std::fs::create_dir_all(&directory)?;
            Ok(tempfile::Builder::new()
                .prefix("installed-")
                .tempdir_in(&directory)?)
        })
        .await??;
        let mut bundle = LocalUtilityBundle::default();
        for (index, tool) in release.tools.iter().enumerate() {
            let remote = format!("{store}/versions/{id}/{}", tool.name);
            ensure!(
                self.tool_file_attrs(&remote).await?.size == Some(tool.bytes),
                "The installed executable changed at {remote}"
            );
            // Numbered filenames also work for Linux command names Windows reserves.
            let local = staging.path().join(format!("tool-{}.elf", index + 1));
            let copied = self
                .get(
                    remote,
                    local.clone(),
                    false,
                    DownloadChecks {
                        max_bytes: Some(tool.bytes),
                        sha256: Some(tool.sha256.clone()),
                        resume: false,
                        preserve_mtime: false,
                    },
                    None,
                    cancel,
                )
                .await?;
            ensure!(
                copied["sha256"] == tool.sha256 && copied["bytes_transferred"] == tool.bytes,
                "The pinned download for {} did not finish",
                tool.name
            );
            let executable =
                tokio::task::spawn_blocking(move || LocalUtilityExecutable::inspect(&local))
                    .await??;
            ensure!(
                executable.architecture == release.architecture && executable.sha256 == tool.sha256,
                "The saved executable did not match the active build for {}",
                tool.name
            );
            bundle.add(&tool.name, executable)?;
        }
        self.check_selector(&store, &selector).await?;
        let manifest = staging.path().join("bundle.json");
        let (staging, manifest) = tokio::task::spawn_blocking(move || -> Result<_> {
            bundle.save(&manifest, &release.name, &release.bin_directory)?;
            Ok((staging, manifest))
        })
        .await??;
        ensure!(
            !cancel.is_some_and(TransferCancel::is_cancelled),
            "Saving the tool bundle was cancelled"
        );
        let _ = staging.keep();
        Ok((manifest, home))
    }

    pub(super) fn utility_review(&self, report: &Value) -> Result<String> {
        let mut digest = Sha256::new_with_prefix(self.dotfiles_review_scope.to_le_bytes());
        digest.update(b"w11term-tools-review-v1\0");
        digest.update(serde_json::to_vec(report)?);
        Ok(digest_hex(digest))
    }

    fn check_utility_review(&self, report: &Value, review: &str) -> Result<()> {
        ensure!(
            self.utility_review(report)? == normalize_sha256(review)?,
            "The tool bundle review is stale or belongs to another SFTP connection. Preview again."
        );
        Ok(())
    }

    pub(super) async fn utility_selector_state(
        &self,
        store: &str,
        managed: &DirectoryPlan,
    ) -> Result<Selector> {
        if managed.blocked_at.is_some() {
            return Ok(Selector {
                conflict: true,
                ..Default::default()
            });
        }
        let versions = format!("{store}/versions");
        if managed.create.iter().any(|p| p != &versions) {
            return Ok(Selector::default());
        }
        let path = format!("{store}/current");
        let Some(attrs) = self.utility_lstat(&path).await? else {
            return Ok(Selector::default());
        };
        if EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::Symlink) {
            let target = self.read_link_target(&path).await?;
            let (target, manual) = target
                .strip_prefix("./")
                .map_or((target.as_str(), false), |path| (path, true));
            if let Some(id) = target.strip_prefix("versions/")
                && normalize_sha256(id).is_ok_and(|hash| hash == id)
            {
                return Ok(Selector {
                    conflict: false,
                    version: Some(id.to_owned()),
                    manual,
                });
            }
        }
        Ok(Selector {
            conflict: true,
            ..Default::default()
        })
    }

    pub(in crate::sftp) async fn apply_utility_bundle(
        &self,
        opener: &SessionOpener,
        bundle: UtilityBundle,
        review: &str,
        stage: &mut JobStage,
    ) -> Result<Value> {
        let plan = self
            .utility_plan(opener, bundle, InstallMode::Replace)
            .await?;
        self.check_utility_review(&plan.report, review)?;
        self.activate_utility_plan(opener, &plan, stage).await
    }

    pub(in crate::sftp) async fn add_to_utility_bundle(
        &self,
        opener: &SessionOpener,
        bundle: UtilityBundle,
        review: Option<&str>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        let plan = self.utility_plan(opener, bundle, InstallMode::Add).await?;
        let Some(review) = review else {
            return self.review_utility_plan(plan);
        };
        self.check_utility_review(&plan.report, review)?;
        let mut result = self.activate_utility_plan(opener, &plan, stage).await?;
        result["automatic_sync_paused"] = json!(plan.manual);
        Ok(result)
    }

    pub(in crate::sftp) async fn remove_from_utility_bundle(
        &self,
        opener: &SessionOpener,
        name: &str,
        tool: &str,
        review: Option<&str>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(valid_command_name(tool), "Invalid tool command name");
        let (host, home) = tokio::try_join!(probe(opener), self.dotfile_home())?;
        ensure!(
            home == host.home,
            "SSH probe and SFTP disagree on the account's home"
        );
        let store = managed_tool_store(&home, name)?;
        let managed = self
            .utility_directories(&home, &format!("{STORE}/{name}/versions"))
            .await?;
        ensure!(
            managed.create.is_empty() && managed.blocked_at.is_none(),
            "Managed tool bundle directory was not found"
        );
        let selector = self.utility_selector_state(&store, &managed).await?;
        ensure!(!selector.conflict, "Invalid active tool bundle selector");
        let active = selector
            .version
            .as_deref()
            .context("No active tool bundle")?;
        let mut release = self
            .utility_release_manifest(&store, name, Some(host.architecture), active)
            .await?;
        let index = release
            .tools
            .iter()
            .position(|entry| entry.name == tool)
            .with_context(|| {
                format!("{tool} is absent from the active bundle. Refresh installed tools.")
            })?;
        let removed = release.tools.remove(index);
        for kept in &release.tools {
            self.verify_tool_file(&format!("{store}/versions/{active}/{}", kept.name), kept)
                .await
                .with_context(|| format!("Verifying retained tool {}", kept.name))?;
        }
        let bin = self
            .utility_directories(&home, &release.bin_directory)
            .await?;
        let launcher = under_home(&home, &format!("{}/{tool}", release.bin_directory));
        let launcher_status = self
            .utility_launcher(&launcher, &format!("{store}/current/{tool}"), &bin)
            .await?;
        let id = release.id()?;
        let atomic = self.extension(editor::POSIX_RENAME, "1").is_ok();
        let report = json!({
            "operation": "remove-from-tool-bundle",
            "bundle": name, "bundle_sha256": id, "home": home,
            "removed": removed, "kept": release.tools,
            "launcher": launcher, "launcher_status": launcher_status, "current": selector,
            "ready": atomic, "supports_atomic_replace": atomic,
            "automatic_sync_paused": true,
        });
        let plan = InstallPlan {
            report,
            selected: release
                .tools
                .iter()
                .cloned()
                .map(|tool| (tool, None))
                .collect(),
            release,
            selector,
            bin,
            managed,
            home,
            store,
            id: Some(id),
            manual: true,
            configure_launchers: false,
            repairs: Vec::new(),
        };
        let Some(review) = review else {
            return self.review_utility_plan(plan);
        };
        self.check_utility_review(&plan.report, review)?;
        let mut result = self.activate_utility_plan(opener, &plan, stage).await?;
        result["removed"] = plan.report["removed"].clone();
        result["automatic_sync_paused"] = json!(true);
        Ok(result)
    }

    pub(super) async fn activate_utility_plan(
        &self,
        opener: &SessionOpener,
        plan: &InstallPlan,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(
            plan.report["ready"] == true,
            "Resolve the tool bundle conflicts before installing"
        );
        let id = plan
            .id
            .as_deref()
            .context("Select compatible builds before installing")?;
        *stage = JobStage::Checking(MUTATING);
        self.create_utility_directories(&plan.managed).await?;
        let store = &plan.store;
        self.check_entry_parent(store).await?;
        with_lock(opener, store, async {
            self.check_selector(store, &plan.selector).await?;
            if plan.configure_launchers {
                self.check_launchers(&plan.home, store, &plan.release).await?;
            }
            let version_path = format!("{store}/versions/{id}");
            let (uploaded, copied_tools, repaired_tools) = if self.utility_lstat(&version_path).await?.is_some() {
                let repaired = if plan.repairs.is_empty() {
                    Vec::new()
                } else {
                    self.repair_utility_release(plan, id).await?
                };
                self.verify_utility_release(opener, store, &plan.release.name, plan.release.architecture, id).await?;
                (!repaired.is_empty(), Vec::new(), repaired)
            } else {
                ensure!(plan.repairs.is_empty(), "The release to repair disappeared. Review the bundle again.");
                let copied = self.stage_utility_release(opener, plan, id).await?;
                (copied.len() < plan.selected.len(), copied, Vec::new())
            };
            let launchers = if plan.configure_launchers {
                self.create_launchers(&plan.home, store, &plan.release, &plan.bin).await?
            } else {
                0
            };
            let changed = self.switch_utility_selector(store, id, plan.manual, &plan.selector).await?;
            Ok(json!({
                "bundle": plan.release.name, "bundle_sha256": id, "previous_bundle_sha256": plan.selector.version,
                "changed": changed, "uploaded": uploaded, "copied_tools": copied_tools,
                "repaired_tools": repaired_tools, "automatic_sync_paused": plan.manual,
                "launchers_created": launchers, "version_directory": version_path,
                "path_status": plan.report["path_status"],
            }))
        }).await
    }

    pub(in crate::sftp) async fn rollback_utility_bundle(
        &self,
        opener: &SessionOpener,
        name: String,
        id: String,
        review: Option<&str>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(
            safe_component(&name) && !name.starts_with('.'),
            "Invalid tool bundle name"
        );
        let id = normalize_sha256(&id)?;
        let (host, home) = tokio::try_join!(probe(opener), self.dotfile_home())?;
        ensure!(
            home == host.home,
            "SSH probe and SFTP disagree on the account's home"
        );
        let relative = format!("{STORE}/{name}");
        let store = under_home(&home, &relative);
        let plan = self
            .utility_directories(&home, &format!("{relative}/versions"))
            .await?;
        ensure!(
            plan.create.is_empty() && plan.blocked_at.is_none(),
            "Managed tool bundle directory was not found"
        );
        let selector = self.utility_selector_state(&store, &plan).await?;
        let release = self
            .verify_utility_release(opener, &store, &name, host.architecture, &id)
            .await?;
        let previous;
        let active = match selector.version.as_deref() {
            Some(active) if active == id => Some(&release),
            Some(active) => {
                // Use the recorded pins so rollback can recover from damaged active executables.
                previous = self
                    .utility_release_manifest(&store, &name, Some(host.architecture), active)
                    .await?;
                Some(&previous)
            }
            None => None,
        };
        let bin_matches_active =
            active.is_none_or(|current| current.bin_directory == release.bin_directory);
        let changes = (!selector.conflict).then(|| {
            rollback_tool_changes(
                active.map_or(&[], |current| current.tools.as_slice()),
                &release.tools,
            )
        });
        let bin = self
            .utility_directories(&home, &release.bin_directory)
            .await?;
        let launchers = self.launcher_actions(&home, &store, &release, &bin).await?;
        let atomic = self.extension(editor::POSIX_RENAME, "1").is_ok();
        let ready = !selector.conflict
            && bin_matches_active
            && bin.blocked_at.is_none()
            && launchers.iter().all(|(_, action)| *action != "conflict")
            && (atomic
                || (selector.manual && selector.version.as_ref() == Some(&id))
                || selector.version.is_none());
        let mut report = json!({
            "operation": "rollback-tool-bundle", "home": home, "bundle": name, "bundle_sha256": id,
            "current": selector, "retained": release, "bin_directory_plan": bin, "launchers": launchers,
            "changes": changes, "bin_matches_active": bin_matches_active,
            "ready": ready, "supports_atomic_replace": atomic,
        });
        let Some(review) = review else {
            if ready {
                report["review"] = json!(self.utility_review(&report)?);
            }
            return Ok(report);
        };
        self.check_utility_review(&report, review)?;
        ensure!(ready, "Resolve the tool bundle conflicts before rollback");
        *stage = JobStage::Checking(MUTATING);
        self.check_entry_parent(&store).await?;
        with_lock(opener, &store, async {
            self.check_selector(&store, &selector).await?;
            self.verify_utility_release(opener, &store, &name, host.architecture, &id)
                .await?;
            self.create_launchers(&home, &store, &release, &bin).await?;
            let changed = self
                .switch_utility_selector(&store, &id, true, &selector)
                .await?;
            Ok(json!({
                "bundle": name, "bundle_sha256": id, "previous_bundle_sha256": selector.version,
                "changed": changed, "uploaded": false,
            }))
        })
        .await
    }

    pub(in crate::sftp) async fn set_utility_updates_paused(
        &self,
        opener: &SessionOpener,
        name: &str,
        id: &str,
        paused: bool,
        review: Option<&str>,
        stage: &mut JobStage,
    ) -> Result<Value> {
        ensure!(
            safe_component(name) && !name.starts_with('.'),
            "Invalid tool bundle name"
        );
        let id = normalize_sha256(id)?;
        let home = self.dotfile_home().await?;
        let relative = format!("{STORE}/{name}");
        let store = under_home(&home, &relative);
        let managed = self
            .utility_directories(&home, &format!("{relative}/versions"))
            .await?;
        ensure!(
            managed.create.is_empty() && managed.blocked_at.is_none(),
            "Managed tool bundle directory was not found"
        );
        let selector = self.utility_selector_state(&store, &managed).await?;
        ensure!(
            !selector.conflict
                && selector.manual != paused
                && selector.version.as_deref() == Some(&id),
            "{}",
            if paused {
                "The chosen version is no longer the active release with automatic updates enabled. Refresh versions."
            } else {
                "The chosen version is no longer the active paused release. Refresh versions."
            }
        );
        self.utility_release_manifest(&store, name, None, &id)
            .await?;
        let atomic = self.extension(editor::POSIX_RENAME, "1").is_ok();
        let mut report = json!({
            "operation": if paused { "pause-tool-bundle-updates" } else { "resume-tool-bundle-updates" },
            "home": home,
            "bundle": name,
            "bundle_sha256": id,
            "current": selector,
            "ready": atomic,
            "supports_atomic_replace": atomic,
            "automatic_sync_paused": paused,
        });
        let Some(review) = review else {
            if atomic {
                report["review"] = json!(self.utility_review(&report)?);
            }
            return Ok(report);
        };
        self.check_utility_review(&report, review)?;
        ensure!(
            atomic,
            "Changing automatic updates requires the server's atomic rename extension"
        );
        *stage = JobStage::Checking(
            "The update policy change did not finish. Refresh versions to check the active release.",
        );
        with_lock(opener, &store, async {
            let changed = self
                .switch_utility_selector(&store, &id, paused, &selector)
                .await?;
            Ok(json!({
                "bundle": name, "bundle_sha256": id, "changed": changed, "automatic_sync_paused": paused,
            }))
        })
        .await
    }

    async fn stage_utility_release(
        &self,
        opener: &SessionOpener,
        plan: &InstallPlan,
        id: &str,
    ) -> Result<Vec<String>> {
        let versions = format!("{}/versions", plan.store);
        let staging = format!("{versions}/.w11term-stage-{:032x}", rand::random::<u128>());
        let destination = format!("{versions}/{id}");
        let prior = if let Some(active) = &plan.selector.version {
            let release = self
                .utility_release_manifest(
                    &plan.store,
                    &plan.release.name,
                    Some(plan.release.architecture),
                    active,
                )
                .await?;
            Some((format!("{versions}/{active}"), release.tools))
        } else {
            None
        };
        self.check_entry_parent(&versions).await?;
        self.raw.mkdir(&staging, private_mode(0o700)).await?;
        let mut staged = Vec::new();
        let result: Result<Vec<String>> = async {
            let mut copied = Vec::new();
            for (tool, path) in &plan.selected {
                let staged_path = format!("{staging}/{}", tool.name);
                if let Some((directory, prior)) = &prior
                    && prior.iter().any(|before| {
                        before.name == tool.name
                            && before.sha256 == tool.sha256
                            && before.bytes == tool.bytes
                    })
                    && self
                        .copy_unchanged_tool(directory, &staging, &staged_path, tool, &mut staged)
                        .await?
                {
                    copied.push(tool.name.clone());
                    continue;
                }
                let source = path.clone().with_context(|| {
                    format!(
                        "The existing executable {} changed. Review the tool bundle again.",
                        tool.name
                    )
                })?;
                let pin = tool.sha256.clone();
                let mut remaining = tool.bytes;
                let contents = tokio::task::spawn_blocking(move || {
                    build::read_pinned(&source, &pin, &mut remaining)
                })
                .await??;
                self.write_new_tool_file(&staged_path, &contents, 0o700, &mut staged)
                    .await?;
            }
            let manifest = serde_json::to_vec(&plan.release)?;
            let manifest_path = format!("{staging}/{MANIFEST}");
            self.write_new_tool_file(&manifest_path, &manifest, 0o600, &mut staged)
                .await?;
            ensure!(
                self.read_preview_bytes(&manifest_path, None, &MANIFEST_LIMIT)
                    .await?
                    == manifest,
                "The staged tool manifest did not match the reviewed release"
            );
            self.verify_release_files(opener, &staging, &plan.release)
                .await?;
            self.check_entry_parent(&staging).await?;
            self.raw.rename(&staging, &destination).await?;
            Ok(copied)
        }
        .await;
        if let Err(error) = &result
            && !error.downcast_ref::<Error>().is_some_and(transport_error)
        {
            // Remove only entries created by this operation, under its random staging directory.
            if self.check_entry_parent(&staging).await.is_ok() {
                for path in staged.iter().rev() {
                    let _ = self.raw.remove(path).await;
                }
                let _ = self.raw.rmdir(&staging).await;
            }
        }
        result
    }

    async fn copy_unchanged_tool(
        &self,
        prior: &str,
        staging: &str,
        destination: &str,
        tool: &StoredTool,
        staged: &mut Vec<String>,
    ) -> Result<bool> {
        let source = format!("{prior}/{}", tool.name);
        match self.verify_tool_file(&source, tool).await {
            Ok(()) => (),
            Err(err) if err.downcast_ref::<Error>().is_some_and(transport_error) => {
                return Err(err);
            }
            // A damaged old version must not prevent staging from the pinned Windows file.
            Err(_) => return Ok(false),
        }
        self.copy_entry(
            &source,
            CopyDestination::Folder {
                directory: staging.to_owned(),
                is_canonical: true,
            },
            &mut JobStage::Checking(MUTATING),
        )
        .await?;
        staged.push(destination.to_owned());
        self.raw.setstat(destination, private_mode(0o700)).await?;
        Ok(true)
    }

    async fn write_new_tool_file(
        &self,
        path: &str,
        contents: &[u8],
        mode: u32,
        staged: &mut Vec<String>,
    ) -> Result<()> {
        let (parent, _) = path
            .rsplit_once('/')
            .context("Expected an absolute tool path")?;
        self.check_entry_parent(parent).await?;
        let handle = self
            .raw
            .open(
                path,
                OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
                private_mode(0o600),
            )
            .await?
            .handle;
        staged.push(path.to_owned());
        let prepared = async {
            // At most 1 MiB of explicitly offset writes. Stop submitting on
            // error and collect every pending reply before closing the handle.
            const WINDOW: usize = 32;
            let mut pending = FuturesUnordered::new();
            let mut chunks = contents.chunks(self.write_size).enumerate();
            let mut failure = None;
            loop {
                while failure.is_none() && pending.len() < WINDOW {
                    let Some((index, bytes)) = chunks.next() else {
                        break;
                    };
                    let offset = (index * self.write_size) as u64;
                    pending.push(self.raw.write(&handle, offset, bytes.to_vec()));
                }
                let Some(result) = pending.next().await else {
                    break;
                };
                if let Err(error) = result {
                    failure.get_or_insert(error);
                }
            }
            if let Some(error) = failure {
                return Err(error.into());
            }
            self.raw.fsetstat(&handle, private_mode(mode)).await?;
            if self.extension(extensions::FSYNC, "1").is_ok() {
                self.raw.fsync(&handle).await?;
            }
            Ok::<_, anyhow::Error>(())
        }
        .await;
        let closed = self.raw.close(handle).await;
        prepared?;
        closed?;
        Ok(())
    }

    pub(super) async fn verify_utility_release(
        &self,
        opener: &SessionOpener,
        store: &str,
        name: &str,
        architecture: UtilityArchitecture,
        id: &str,
    ) -> Result<Release> {
        let release = self
            .utility_release_manifest(store, name, Some(architecture), id)
            .await?;
        let directory = format!("{store}/versions/{id}");
        self.verify_release_files(opener, &directory, &release)
            .await?;
        Ok(release)
    }

    async fn verify_release_files(
        &self,
        opener: &SessionOpener,
        directory: &str,
        release: &Release,
    ) -> Result<()> {
        if !self
            .verify_release_over_ssh(opener, directory, release)
            .await?
        {
            for tool in &release.tools {
                self.verify_tool_file(&format!("{directory}/{}", tool.name), tool)
                    .await?;
            }
        }
        Ok(())
    }

    async fn utility_release_manifest(
        &self,
        store: &str,
        name: &str,
        architecture: Option<UtilityArchitecture>,
        id: &str,
    ) -> Result<Release> {
        let directory = format!("{store}/versions/{id}");
        self.check_entry_parent(&directory)
            .await
            .context("Retained tool bundle is missing or moved")?;
        let path = format!("{directory}/{MANIFEST}");
        let manifest = self
            .read_preview_bytes(&path, None, &MANIFEST_LIMIT)
            .await
            .context("Reading the retained tool manifest")?;
        let release = serde_json::from_slice::<Release>(&manifest)?;
        release.validate(name, architecture, id)?;
        Ok(release)
    }

    pub(super) async fn utility_bin_matches_active(
        &self,
        store: &str,
        selector: &Selector,
        release: &Release,
    ) -> Result<bool> {
        let Some(active) = &selector.version else {
            return Ok(true);
        };
        let manifest = self
            .utility_release_manifest(store, &release.name, Some(release.architecture), active)
            .await?;
        Ok(manifest.bin_directory == release.bin_directory)
    }

    async fn verify_tool_file(&self, path: &str, tool: &StoredTool) -> Result<()> {
        self.tool_file_attrs(path).await?;
        let actual = self
            .remote_sha256(path, Some(tool.bytes), None, true)
            .await?;
        ensure!(
            actual["sha256"] == tool.sha256 && actual["bytes"] == tool.bytes,
            "Managed executable contents changed at {path}"
        );
        Ok(())
    }

    async fn tool_file_attrs(&self, path: &str) -> Result<FileAttributes> {
        let attrs = self.raw.lstat(path).await?.attrs;
        ensure!(
            valid_tool_permissions(&attrs),
            "Managed executable permissions changed at {path}"
        );
        Ok(attrs)
    }

    async fn create_utility_directories(&self, plan: &DirectoryPlan) -> Result<()> {
        ensure!(plan.blocked_at.is_none(), "Managed directory is blocked");
        for path in &plan.create {
            let (parent, _) = path
                .rsplit_once('/')
                .context("Expected an absolute directory")?;
            self.check_entry_parent(parent).await?;
            if let Err(error) = self.raw.mkdir(path, private_mode(0o700)).await {
                let attrs = self.utility_lstat(path).await?;
                if !attrs.is_some_and(|attrs| {
                    EntryKind::from_permissions(attrs.permissions) == Some(EntryKind::Directory)
                }) {
                    return Err(error)
                        .with_context(|| format!("Creating managed directory {path}"));
                }
            }
        }
        Ok(())
    }

    async fn launcher_actions(
        &self,
        home: &str,
        store: &str,
        release: &Release,
        plan: &DirectoryPlan,
    ) -> Result<Vec<(String, &'static str)>> {
        let bin = under_home(home, &release.bin_directory);
        let mut actions = Vec::new();
        for tool in &release.tools {
            let path = format!("{bin}/{}", tool.name);
            let target = format!("{store}/current/{}", tool.name);
            let status = self.utility_launcher(&path, &target, plan).await?;
            actions.push((path, status));
        }
        Ok(actions)
    }

    async fn check_launchers(&self, home: &str, store: &str, release: &Release) -> Result<()> {
        let plan = self
            .utility_directories(home, &release.bin_directory)
            .await?;
        for (path, action) in self.launcher_actions(home, store, release, &plan).await? {
            ensure!(
                action != "conflict",
                "Existing command at {path} was preserved"
            );
        }
        Ok(())
    }

    async fn create_launchers(
        &self,
        home: &str,
        store: &str,
        release: &Release,
        plan: &DirectoryPlan,
    ) -> Result<usize> {
        self.create_utility_directories(plan).await?;
        let bin = under_home(home, &release.bin_directory);
        let now = self
            .utility_directories(home, &release.bin_directory)
            .await?;
        ensure!(
            now.create.is_empty() && now.blocked_at.is_none(),
            "The tool bin directory changed"
        );
        self.check_entry_parent(&bin).await?;
        let mut created = 0;
        for tool in &release.tools {
            let path = format!("{bin}/{}", tool.name);
            let target = format!("{store}/current/{}", tool.name);
            match self.utility_launcher(&path, &target, &now).await? {
                "managed" => (),
                "create" => {
                    // OpenSSH v3 SYMLINK creates a new entry and fails if the name already exists.
                    self.raw
                        .symlink(&target, &path)
                        .await
                        .with_context(|| format!("Creating launcher {path}"))?;
                    created += 1;
                }
                _ => bail!("Existing command at {path} was preserved"),
            }
        }
        Ok(created)
    }

    async fn check_selector(&self, store: &str, expected: &Selector) -> Result<()> {
        self.check_entry_parent(store).await?;
        let current = self
            .utility_selector_state(store, &DirectoryPlan::default())
            .await?;
        ensure!(
            &current == expected && !current.conflict,
            "The active tool bundle changed. Preview again."
        );
        Ok(())
    }

    async fn switch_utility_selector(
        &self,
        store: &str,
        id: &str,
        manual: bool,
        before: &Selector,
    ) -> Result<bool> {
        self.check_selector(store, before).await?;
        if before.version.as_deref() == Some(id) && before.manual == manual {
            return Ok(false);
        }
        let prefix = if manual { "./" } else { "" };
        let target = format!("{prefix}versions/{id}");
        let path = format!("{store}/current");
        if before.version.is_none() {
            self.raw.symlink(&target, &path).await?;
        } else {
            self.extension(editor::POSIX_RENAME, "1")?;
            let temporary = format!("{store}/.w11term-current-{:032x}", rand::random::<u128>());
            self.raw.symlink(&target, &temporary).await?;
            let result = async {
                self.check_selector(store, before).await?;
                self.replace_staged_file(&temporary, &path).await
            }
            .await;
            if let Err(error) = &result
                && !error.downcast_ref::<Error>().is_some_and(transport_error)
            {
                let _ = self.raw.remove(&temporary).await;
            }
            result?;
        }
        Ok(true)
    }
}

fn private_mode(mode: u32) -> FileAttributes {
    FileAttributes {
        permissions: Some(mode),
        ..FileAttributes::empty()
    }
}

fn quote_sh(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[derive(Default)]
struct LockHandshake {
    output: Vec<u8>,
    stderr_bytes: usize,
}

impl LockHandshake {
    fn ready(&mut self, message: Option<ChannelMsg>) -> Result<bool> {
        const FAILED: &str = "Could not lock the managed tool directory.";
        match message {
            // OpenSSH can adjust the channel window before acknowledging exec.
            // Only the remote process's marker confirms it holds the lock.
            Some(ChannelMsg::Success | ChannelMsg::WindowAdjusted { .. }) => Ok(false),
            Some(ChannelMsg::Data { data }) => {
                ensure!(
                    self.output.len() + data.len() <= MAX_PROBE,
                    "Too much output from the tool bundle lock"
                );
                self.output.extend_from_slice(&data);
                Ok(self.output.ends_with(LOCK_READY))
            }
            Some(ChannelMsg::ExtendedData { data, .. }) => {
                self.stderr_bytes += data.len();
                ensure!(
                    self.stderr_bytes <= MAX_PROBE,
                    "Too much output from the tool bundle lock"
                );
                Ok(false)
            }
            Some(ChannelMsg::Failure) => bail!("{FAILED} The SSH server refused the lock command."),
            Some(ChannelMsg::ExitStatus { exit_status: 2 }) => {
                bail!("{FAILED} Check that the directory exists and is readable.")
            }
            Some(ChannelMsg::ExitStatus { exit_status: 3 }) => {
                bail!("{FAILED} Check that flock is available or retry after the other operation.")
            }
            Some(ChannelMsg::ExitStatus { exit_status }) => {
                bail!(
                    "{FAILED} The lock command exited with status {exit_status} before confirming the lock."
                )
            }
            Some(ChannelMsg::ExitSignal { .. }) => {
                bail!("{FAILED} A signal interrupted the lock command.")
            }
            Some(ChannelMsg::Eof | ChannelMsg::Close) | None => {
                bail!("{FAILED} The SSH channel ended before the lock was confirmed.")
            }
            _ => bail!("{FAILED} Unexpected SSH reply while waiting for the lock."),
        }
    }
}

pub(in crate::sftp) async fn with_lock<T>(
    opener: &SessionOpener,
    directory: &str,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    // Lock a directory descriptor to avoid stale lock files. The remote process
    // holds it until SSH closes stdin, including when the owning channel dies.
    let command = format!(
        r#"/bin/sh -c 'exec 9<"$1" || exit 2; command -p flock -w 3 9 || exit 3; printf "%s\n" w11term-tools-locked-v1; command -p cat >/dev/null' w11term {}"#,
        quote_sh(directory)
    );
    let mut lock = opener.open().await?;
    let channel = lock.channel();
    channel.exec(true, command).await?;
    tokio::time::timeout(Duration::from_secs(8), async {
        let mut handshake = LockHandshake::default();
        while !handshake.ready(channel.wait().await)? {}
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("Timed out acquiring the managed tool bundle lock")??;
    let lost = async {
        while matches!(
            channel.wait().await,
            Some(ChannelMsg::Success | ChannelMsg::WindowAdjusted { .. })
        ) {}
    };
    let result = tokio::select! {
        biased;
        _ = lost => Err(anyhow::anyhow!("Lost the managed tool bundle lock. Preview again.")),
        result = work => result,
    };
    let _ = channel.eof().await;
    let _ = channel.close().await;
    result
}

#[cfg(test)]
mod lock_tests {
    use super::*;

    #[test]
    fn window_adjustments_do_not_reject_or_grant_the_lock() {
        for split in 1..LOCK_READY.len() {
            let mut handshake = LockHandshake::default();
            for message in [
                ChannelMsg::WindowAdjusted {
                    new_size: 2_097_152,
                },
                ChannelMsg::Success,
                ChannelMsg::Data {
                    data: (&LOCK_READY[..split]).into(),
                },
                ChannelMsg::WindowAdjusted {
                    new_size: 4_194_304,
                },
                ChannelMsg::ExtendedData {
                    ext: 1,
                    data: LOCK_READY.into(),
                },
            ] {
                assert!(!handshake.ready(Some(message)).unwrap());
            }
            assert!(
                handshake
                    .ready(Some(ChannelMsg::Data {
                        data: (&LOCK_READY[split..]).into(),
                    }))
                    .unwrap()
            );
        }
    }

    #[test]
    fn failed_or_closed_channels_cannot_confirm_a_partial_marker() {
        for (message, reason) in [
            (Some(ChannelMsg::Failure), "refused"),
            (Some(ChannelMsg::ExitStatus { exit_status: 2 }), "readable"),
            (Some(ChannelMsg::ExitStatus { exit_status: 3 }), "flock"),
            (Some(ChannelMsg::ExitStatus { exit_status: 0 }), "status 0"),
            (Some(ChannelMsg::Eof), "channel ended"),
            (Some(ChannelMsg::Close), "channel ended"),
            (None, "channel ended"),
        ] {
            let mut handshake = LockHandshake::default();
            assert!(
                !handshake
                    .ready(Some(ChannelMsg::Data {
                        data: "w11term-tools-locked-v1".into(),
                    }))
                    .unwrap()
            );
            let error = handshake.ready(message).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn lock_output_limits_apply_across_packets_on_each_stream() {
        for stderr in [false, true] {
            let message = |length| {
                let data = vec![b'x'; length].into();
                Some(if stderr {
                    ChannelMsg::ExtendedData { data, ext: 1 }
                } else {
                    ChannelMsg::Data { data }
                })
            };
            let mut handshake = LockHandshake::default();
            assert!(!handshake.ready(message(MAX_PROBE)).unwrap());
            assert!(handshake.ready(message(1)).is_err());
        }
    }
}
