use super::deployment_evidence::BatchOptions;
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::Write,
    num::NonZeroU64,
    path::{self, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, Request, SftpFolderReference, SftpFolderSelection, SftpRosterSelection},
    sftp::{
        DEFAULT_TIMEOUT, DeploymentCheckInputs, DeploymentCheckSettings, DeploymentInput,
        TransferCancel,
        deployment_evidence::EarlierEvidence,
        deployment_settings_bundle::{self, Prepared},
    },
};

pub(super) const VERB: &str = "compare-sftp-folders";
pub(super) const SAVE_VERB: &str = "save-sftp-folder-reference";
pub(super) const CHECK_VERB: &str = "check-sftp-deployment";
pub(super) const BATCH_VERB: &str = "check-sftp-deployments";
pub(super) const SAVE_SETTINGS_VERB: &str = "save-sftp-deployment-settings";
pub(super) const SAVE_SETTINGS_HELP: &str = concat!(
    "w11term-cli save-sftp-deployment-settings --reference-file PATH --policy PATH ",
    "--current-root REMOTE [--timeout SECONDS] [--compare-with EARLIER_ZIP] --output-file PATH"
);
pub(super) const VERIFY_SETTINGS_VERB: &str = "verify-sftp-deployment-settings";
pub(super) const VERIFY_SETTINGS_HELP: &str =
    "w11term-cli verify-sftp-deployment-settings SETTINGS_JSON";
pub(super) const BUNDLE_SETTINGS_VERB: &str = "bundle-sftp-deployment-settings";
pub(super) const BUNDLE_SETTINGS_HELP: &str =
    "w11term-cli bundle-sftp-deployment-settings SETTINGS_JSON --output-file BUNDLE";
pub(super) const UNPACK_SETTINGS_VERB: &str = "unpack-sftp-deployment-settings";
pub(super) const UNPACK_SETTINGS_HELP: &str =
    "w11term-cli unpack-sftp-deployment-settings BUNDLE --output-directory DIRECTORY";
pub(super) const INSPECT_SETTINGS_BUNDLE_VERB: &str = "inspect-sftp-deployment-settings-package";
pub(super) const INSPECT_SETTINGS_BUNDLE_HELP: &str =
    "w11term-cli inspect-sftp-deployment-settings-package BUNDLE";
pub(super) const COMPARE_SETTINGS_BUNDLES_VERB: &str = "compare-sftp-deployment-settings-packages";
pub(super) const COMPARE_SETTINGS_BUNDLES_HELP: &str = concat!(
    "w11term-cli compare-sftp-deployment-settings-packages BEFORE AFTER ",
    "[--require-preserved-policy] [--format json | --format markdown [--output-file PATH]]"
);
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] save-sftp-folder-reference --pane ID --root REMOTE --output-file PATH ",
    "[--connection-generation N] [--verify-sha256 RELATIVE]... [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] compare-sftp-folders ",
    "(--reference-pane ID --reference-root REMOTE [--reference-connection-generation N] | --reference-file PATH) ",
    "--current-pane ID --current-root REMOTE --output-file PATH ",
    "[--current-connection-generation N] ",
    "[--verify-sha256 RELATIVE]... [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] check-sftp-deployment ",
    "(--settings PATH | --settings-package BUNDLE | --reference-file PATH --policy PATH --current-root REMOTE [--timeout SECONDS]) ",
    "--current-pane ID [--current-connection-generation N] [--report-file PATH]\n",
    "w11term-cli [--pid PID] check-sftp-deployments ",
    "(--settings PATH | --settings-package BUNDLE | --reference-file PATH --policy PATH --current-root REMOTE [--timeout SECONDS]) ",
    "(--current-pane ID[:GENERATION]... | --window ID --tab ID) ",
    "[--report-directory PATH | --evidence-bundle ZIP] ",
    "[--compare-with EARLIER_ZIP] [--require-no-regressions]"
);

#[derive(Default)]
struct Arguments {
    options: BTreeMap<String, String>,
    sha256_paths: Vec<String>,
    batch_panes: Vec<(NonZeroU64, Option<NonZeroU64>)>,
    require_no_regressions: bool,
}

fn read_arguments(verb: &str, args: impl Iterator<Item = String>) -> Result<Arguments> {
    let mut args = args.peekable();
    let mut parsed = Arguments::default();
    while let Some(flag) = args.next() {
        if flag == "--require-no-regressions" {
            ensure!(verb == BATCH_VERB, "Unknown option {flag} for {verb}");
            ensure!(!parsed.require_no_regressions, "Specify {flag} only once");
            parsed.require_no_regressions = true;
            continue;
        }
        let value = args
            .next_if(|value| !value.is_empty())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--verify-sha256" => parsed.sha256_paths.push(value),
            "--current-pane" if verb == BATCH_VERB => parsed.batch_panes.push(batch_pane(&value)?),
            "--pane"
            | "--root"
            | "--connection-generation"
            | "--reference-pane"
            | "--reference-root"
            | "--reference-file"
            | "--reference-connection-generation"
            | "--current-pane"
            | "--current-root"
            | "--current-connection-generation"
            | "--timeout"
            | "--policy"
            | "--report-file"
            | "--report-directory"
            | "--evidence-bundle"
            | "--compare-with"
            | "--settings"
            | "--settings-package"
            | "--window"
            | "--tab"
            | "--output-file" => {
                ensure!(
                    parsed.options.insert(flag.clone(), value).is_none(),
                    "Specify {flag} only once"
                );
            }
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    Ok(parsed)
}

#[derive(Debug)]
pub(super) struct Parsed {
    pub request: Request,
    pub evidence: BatchOptions,
    pub prepared: Option<Prepared>,
}

pub(super) fn parse(verb: &str, args: impl Iterator<Item = String>) -> Result<Parsed> {
    let Arguments {
        mut options,
        sha256_paths,
        batch_panes,
        require_no_regressions,
    } = read_arguments(verb, args)?;
    let timeout = timeout(&mut options)?;
    let timeout_seconds = timeout.unwrap_or(DEFAULT_TIMEOUT);
    let mut evidence = BatchOptions::default();
    let mut prepared = None;
    let request = match verb {
        SAVE_VERB => Request::SaveSftpFolderReference {
            source: source(&mut options, "")?,
            output_file: required_path(&mut options, "--output-file")?,
            sha256_paths,
            timeout_seconds,
        },
        VERB => {
            let reference = match options.remove("--reference-file") {
                Some(file) => SftpFolderReference::Saved {
                    file: path::absolute(file)?,
                },
                None => SftpFolderReference::Live(source(&mut options, "reference-")?),
            };
            Request::CompareSftpFolders {
                reference,
                current: source(&mut options, "current-")?,
                output_file: required_path(&mut options, "--output-file")?,
                sha256_paths,
                timeout_seconds,
            }
        }
        CHECK_VERB => {
            ensure!(
                sha256_paths.is_empty(),
                "The policy selects files to verify for {CHECK_VERB}"
            );
            let (settings, mut staged) = check_settings(&mut options, timeout)?;
            ensure!(
                settings.earlier_evidence.is_none(),
                "Use check-sftp-deployments with settings that include earlier evidence"
            );
            let (reference_file, policy_file) = request_input_paths(&settings, &mut staged)?;
            prepared = staged;
            Request::CheckSftpDeployment {
                reference_file,
                policy_file,
                current: source_at(&mut options, "current-", settings.current_root)?,
                report_file: options
                    .remove("--report-file")
                    .map(path::absolute)
                    .transpose()?,
                timeout_seconds: settings.timeout_seconds,
            }
        }
        BATCH_VERB => {
            ensure!(
                sha256_paths.is_empty(),
                "The policy selects files to verify for {BATCH_VERB}"
            );
            let (settings, mut staged) = check_settings(&mut options, timeout)?;
            let report_directory = options
                .remove("--report-directory")
                .map(path::absolute)
                .transpose()?;
            evidence.bundle = options
                .remove("--evidence-bundle")
                .map(path::absolute)
                .transpose()?;
            ensure!(
                report_directory.is_none() || evidence.bundle.is_none(),
                "Choose --report-directory or --evidence-bundle"
            );
            evidence.compare_with = take_earlier_evidence(&mut options)?
                .map(DeploymentInput::Selected)
                .or_else(|| settings.earlier_evidence.clone());
            ensure!(
                !require_no_regressions || evidence.compare_with.is_some(),
                "--require-no-regressions needs earlier evidence from --compare-with, --settings, or --settings-package"
            );
            evidence.require_no_regressions = require_no_regressions;
            let (reference_file, policy_file) = request_input_paths(&settings, &mut staged)?;
            prepared = staged;
            let DeploymentCheckInputs {
                current_root: root,
                timeout_seconds,
                ..
            } = settings;
            match (options.remove("--window"), options.remove("--tab")) {
                (Some(window), Some(tab)) => {
                    ensure!(
                        batch_panes.is_empty(),
                        "Use --current-pane or a checked roster, not both"
                    );
                    let roster = SftpRosterSelection {
                        window_id: window
                            .parse()
                            .context("--window needs a positive window ID")?,
                        tab_id: tab.parse().context("--tab needs a positive group tab ID")?,
                        path: root,
                    };
                    Request::CheckSshGroupDeployments {
                        reference_file,
                        policy_file,
                        roster,
                        report_directory,
                        timeout_seconds,
                    }
                }
                (None, None) => {
                    ensure!(
                        !batch_panes.is_empty(),
                        "Provide --current-pane or both --window and --tab"
                    );
                    let targets = batch_panes
                        .into_iter()
                        .map(|(pane, connection_generation)| SftpFolderSelection {
                            pane,
                            path: root.clone(),
                            connection_generation,
                        })
                        .collect();
                    Request::CheckSftpDeployments {
                        reference_file,
                        policy_file,
                        targets,
                        report_directory,
                        timeout_seconds,
                    }
                }
                _ => bail!("Provide both --window and --tab to check a roster"),
            }
        }
        _ => bail!("Unknown SFTP folder command {verb}"),
    };
    require_no_options(&options, verb)?;
    Ok(Parsed {
        request,
        evidence,
        prepared,
    })
}

pub(super) fn restore_reply_metadata(prepared: &Prepared, reply: &mut Reply) -> Result<()> {
    if let Some(error) = &mut reply.error {
        *error = prepared.redact_staging_path(error);
    }
    if let Some(result) = &mut reply.result {
        if let Some(original) = prepared.original_reference()
            && let Some(file) = result.pointer_mut("/reference/file")
            && file.as_str().is_some_and(|file| {
                path::Path::new(file) == prepared.options().reference_file.as_path()
            })
        {
            *file = serde_json::to_value(original)?;
        }
        if let Some(targets) = result
            .get_mut("targets")
            .and_then(serde_json::Value::as_array_mut)
        {
            for target in targets {
                if let Some(error) = target.get_mut("error")
                    && let Some(message) = error.as_str()
                {
                    *error = prepared.redact_staging_path(message).into();
                }
            }
        }
    }
    Ok(())
}

pub(super) fn save_settings(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let Arguments {
        mut options,
        sha256_paths,
        ..
    } = read_arguments(SAVE_SETTINGS_VERB, args.iter().cloned())?;
    ensure!(
        sha256_paths.is_empty(),
        "The saved policy selects files to verify"
    );
    let output = required_path(&mut options, "--output-file")?;
    let timeout_seconds = timeout(&mut options)?.unwrap_or(DEFAULT_TIMEOUT);
    let mut settings = manual_settings(&mut options, timeout_seconds)?;
    settings.earlier_evidence = take_earlier_evidence(&mut options)?;
    require_no_options(&options, SAVE_SETTINGS_VERB)?;
    let _ = settings.save(&output)?;
    serde_json::to_writer_pretty(&mut *stdout, &serde_json::json!({ "file": output }))?;
    writeln!(stdout)?;
    Ok(())
}

pub(super) fn verify_settings(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [settings_path] = args else {
        bail!("{VERIFY_SETTINGS_HELP}");
    };
    let file = path::absolute(settings_path)?;
    let settings = DeploymentCheckSettings::load(&file)?;
    let verification = settings
        .clone()
        .into_inputs(true)
        .verify(&TransferCancel::default())?;
    let exit = if verification.ready {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    };
    super::offline::write_reply(
        stdout,
        serde_json::json!({ "file": file, "options": settings, "check": verification }),
    )?;
    Ok(exit)
}

pub(super) fn bundle_settings(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [settings, flag, destination] = args else {
        bail!("{BUNDLE_SETTINGS_HELP}");
    };
    ensure!(flag == "--output-file", "{BUNDLE_SETTINGS_HELP}");
    let bundle = path::absolute(destination)?;
    let settings = DeploymentCheckSettings::load(&path::absolute(settings)?)?.into_inputs(true);
    let check =
        deployment_settings_bundle::pack_inputs(&settings, &bundle, &TransferCancel::default())?;
    super::offline::write_reply(
        stdout,
        serde_json::json!({ "bundle": bundle, "check": check }),
    )
}

pub(super) fn unpack_settings(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [bundle, flag, destination] = args else {
        bail!("{UNPACK_SETTINGS_HELP}");
    };
    ensure!(flag == "--output-directory", "{UNPACK_SETTINGS_HELP}");
    let restored = deployment_settings_bundle::unpack(
        &path::absolute(bundle)?,
        &path::absolute(destination)?,
        &TransferCancel::default(),
    )?;
    super::offline::write_reply(stdout, restored)
}

pub(super) fn inspect_settings_bundle(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [bundle] = args else {
        bail!("{INSPECT_SETTINGS_BUNDLE_HELP}");
    };
    let inspection =
        deployment_settings_bundle::inspect(&path::absolute(bundle)?, &TransferCancel::default())?;
    let exit = if inspection.check.ready {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    };
    super::offline::write_reply(stdout, inspection)?;
    Ok(exit)
}

pub(super) fn compare_settings_bundles(
    args: &[String],
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    let [before, after, options @ ..] = args else {
        bail!("{COMPARE_SETTINGS_BUNDLES_HELP}");
    };
    let mut format = None;
    let mut output = None;
    let mut require_preserved_policy = false;
    let mut options = options.iter().peekable();
    while let Some(flag) = options.next() {
        let target = match flag.as_str() {
            "--format" => &mut format,
            "--output-file" => &mut output,
            "--require-preserved-policy" => {
                ensure!(!require_preserved_policy, "Specify {flag} once");
                require_preserved_policy = true;
                continue;
            }
            _ => bail!("{COMPARE_SETTINGS_BUNDLES_HELP}"),
        };
        ensure!(target.is_none(), "Specify {flag} once");
        *target = Some(
            options
                .next_if(|arg| !arg.is_empty() && !arg.starts_with("--"))
                .with_context(|| format!("{flag} requires a value"))?
                .as_str(),
        );
    }
    let markdown = match format {
        None | Some("json") => false,
        Some("markdown") => true,
        Some(_) => bail!("--format requires json or markdown"),
    };
    ensure!(
        markdown || output.is_none(),
        "--output-file requires Markdown output"
    );
    let before = path::absolute(before)?;
    let after = path::absolute(after)?;
    let cancel = TransferCancel::default();
    let comparison = deployment_settings_bundle::compare(&before, &after, &cancel)?;
    let accepted = if require_preserved_policy {
        comparison.policy_assessment.preserves_checks()
    } else {
        comparison.identical
    };
    let exit = if accepted {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    };
    if markdown {
        super::offline::write_report(stdout, output, |file| {
            comparison.write_markdown(file, [&before, &after], &cancel)
        })?;
    } else {
        super::offline::write_reply(stdout, comparison)?;
    }
    Ok(exit)
}

fn check_settings(
    options: &mut BTreeMap<String, String>,
    timeout: Option<u64>,
) -> Result<(DeploymentCheckInputs, Option<Prepared>)> {
    let settings = options.remove("--settings");
    let package = options.remove("--settings-package");
    ensure!(
        settings.is_none() || package.is_none(),
        "Choose --settings or --settings-package"
    );
    if settings.is_some() || package.is_some() {
        ensure!(
            timeout.is_none()
                && !["--reference-file", "--policy", "--current-root"]
                    .iter()
                    .any(|flag| options.contains_key(*flag)),
            "Use --settings, --settings-package, or specify the baseline, policy, root, and optional timeout"
        );
    }
    if let Some(package) = package {
        let path = path::absolute(package)?;
        let package = deployment_settings_bundle::prepare(&path, &TransferCancel::default())
            .with_context(|| format!("Preparing deployment settings package {}", path.display()))?;
        Ok((package.options().clone().into_inputs(false), Some(package)))
    } else if let Some(file) = settings {
        let settings = DeploymentCheckSettings::load(&path::absolute(file)?)?.into_inputs(true);
        Ok((settings, None))
    } else {
        Ok((
            manual_settings(options, timeout.unwrap_or(DEFAULT_TIMEOUT))?.into_inputs(false),
            None,
        ))
    }
}

fn request_input_paths(
    settings: &DeploymentCheckInputs,
    prepared: &mut Option<Prepared>,
) -> Result<(PathBuf, PathBuf)> {
    if settings.reference_file.is_referenced() || settings.policy_file.is_referenced() {
        *prepared = Some(deployment_settings_bundle::prepare_inputs(
            settings,
            &TransferCancel::default(),
        )?);
    }
    Ok(if let Some(prepared) = prepared {
        let staged = prepared.options();
        (staged.reference_file.clone(), staged.policy_file.clone())
    } else {
        (
            settings.reference_file.value().clone(),
            settings.policy_file.value().clone(),
        )
    })
}

fn manual_settings(
    options: &mut BTreeMap<String, String>,
    timeout_seconds: u64,
) -> Result<DeploymentCheckSettings> {
    Ok(DeploymentCheckSettings {
        reference_file: required_path(options, "--reference-file")?,
        policy_file: required_path(options, "--policy")?,
        current_root: options
            .remove("--current-root")
            .context("Provide --current-root")?,
        earlier_evidence: None,
        timeout_seconds,
    })
}

fn take_earlier_evidence(
    options: &mut BTreeMap<String, String>,
) -> Result<Option<EarlierEvidence>> {
    options
        .remove("--compare-with")
        .map(|path| path::absolute(path).map(EarlierEvidence::Unpinned))
        .transpose()
        .context("Resolving the earlier deployment evidence path")
}

fn timeout(options: &mut BTreeMap<String, String>) -> Result<Option<u64>> {
    options
        .remove("--timeout")
        .map(|value| value.parse().context("Invalid --timeout in seconds"))
        .transpose()
}

fn require_no_options(options: &BTreeMap<String, String>, verb: &str) -> Result<()> {
    if let Some((flag, _)) = options.first_key_value() {
        bail!("{flag} does not apply to this {verb} invocation");
    }
    Ok(())
}

fn batch_pane(value: &str) -> Result<(NonZeroU64, Option<NonZeroU64>)> {
    let (pane, generation) = value
        .split_once(':')
        .map_or((value, None), |(pane, generation)| (pane, Some(generation)));
    let pane = pane
        .parse()
        .context("--current-pane needs a positive pane ID")?;
    let generation = generation
        .map(|value| {
            value
                .parse()
                .context("--current-pane needs a positive connection generation")
        })
        .transpose()?;
    Ok((pane, generation))
}

fn required_path(options: &mut BTreeMap<String, String>, flag: &str) -> Result<PathBuf> {
    let value = options
        .remove(flag)
        .with_context(|| format!("Provide {flag}"))?;
    Ok(path::absolute(value)?)
}

fn source(options: &mut BTreeMap<String, String>, prefix: &str) -> Result<SftpFolderSelection> {
    let root_flag = format!("--{prefix}root");
    let path = options
        .remove(&root_flag)
        .with_context(|| format!("Provide {root_flag}"))?;
    source_at(options, prefix, path)
}

fn source_at(
    options: &mut BTreeMap<String, String>,
    prefix: &str,
    path: String,
) -> Result<SftpFolderSelection> {
    let pane_flag = format!("--{prefix}pane");
    let pane = options
        .remove(&pane_flag)
        .with_context(|| format!("Provide {pane_flag}"))?
        .parse()
        .with_context(|| format!("{pane_flag} requires a positive pane ID"))?;
    let generation_flag = format!("--{prefix}connection-generation");
    let connection_generation = options
        .remove(&generation_flag)
        .map(|generation| {
            generation
                .parse()
                .with_context(|| format!("{generation_flag} requires a positive generation"))
        })
        .transpose()?;
    Ok(SftpFolderSelection {
        pane,
        path,
        connection_generation,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, fs::File};
    use w11term::sftp::{
        FolderInventory, FolderOrigin,
        folder_check::{Criteria, write_policy},
        write_folder_reference,
    };

    #[test]
    fn imported_deployment_inputs_are_staged_and_report_the_original_reference() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original_reference = dir.path().join("known good.w11folder");
        let original_policy = dir.path().join("rollout policy.json");
        let settings = dir.path().join("settings.json");
        let earlier = dir.path().join("earlier.zip");
        let selected = dir.path().join("selected.zip");
        write_folder_reference(
            File::create(&original_reference)?,
            &FolderInventory {
                root: "/baseline".into(),
                origin: FolderOrigin::Remote,
                entries: BTreeMap::new(),
                saved_source: None,
                sha256: BTreeMap::new(),
                inventory_scope: None,
            },
            Some("test@reference.example:22".into()),
        )?;
        write_policy(Criteria::default(), &mut File::create(&original_policy)?)?;
        fs::write(
            &settings,
            serde_json::to_vec(&serde_json::json!({
                "format": "w11term-sftp-deployment-settings",
                "schema_version": 2,
                "options": {
                    "reference_file": original_reference,
                    "policy_file": original_policy,
                    "current_root": "/deployment",
                    "earlier_evidence": earlier,
                }
            }))?,
        )?;
        let request = |extra: Option<&path::Path>| {
            let mut arguments = vec![
                "--settings".into(),
                settings.to_string_lossy().into_owned(),
                "--current-pane".into(),
                "4".into(),
            ];
            if let Some(path) = extra {
                arguments.extend(["--compare-with".into(), path.to_string_lossy().into_owned()]);
            }
            parse(BATCH_VERB, arguments.into_iter())
        };

        let imported = request(None)?;
        assert!(matches!(
            imported.evidence.compare_with,
            Some(DeploymentInput::Referenced(EarlierEvidence::Unpinned(path))) if path == earlier
        ));
        let Request::CheckSftpDeployments {
            reference_file,
            policy_file,
            ..
        } = imported.request
        else {
            bail!("Expected deployment batch request");
        };
        let prepared = imported
            .prepared
            .context("Missing staged deployment inputs")?;
        assert_ne!(reference_file, original_reference);
        assert_ne!(policy_file, original_policy);
        assert_eq!(fs::read(&reference_file)?, fs::read(&original_reference)?);
        assert_eq!(fs::read(&policy_file)?, fs::read(&original_policy)?);
        assert_eq!(policy_file.file_name(), original_policy.file_name());

        let error = format!("Opening {}", reference_file.display());
        let mut reply = Reply::from_result(Ok(serde_json::json!({
            "reference": { "file": reference_file },
            "targets": [{ "error": error }],
        })));
        restore_reply_metadata(&prepared, &mut reply)?;
        let result = reply.result.context("Missing deployment reply")?;
        assert_eq!(
            result["reference"]["file"],
            serde_json::json!(original_reference)
        );
        let error = result["targets"][0]["error"]
            .as_str()
            .context("Missing target error")?;
        assert!(!error.contains(reference_file.to_string_lossy().as_ref()));
        drop(prepared);
        assert!(!reference_file.exists());
        assert!(!policy_file.exists());

        let overridden = request(Some(&selected))?;
        assert!(matches!(
            overridden.evidence.compare_with,
            Some(DeploymentInput::Selected(EarlierEvidence::Unpinned(path))) if path == selected
        ));
        Ok(())
    }

    #[test]
    fn deployment_settings_reject_conflicting_inputs_before_opening_the_file() {
        for source in ["--settings", "--settings-package"] {
            for (flag, value) in [
                ("--reference-file", "ref.w11folder"),
                ("--policy", "policy.json"),
                ("--current-root", "/deployment"),
                ("--timeout", "15"),
            ] {
                let error = parse(
                    BATCH_VERB,
                    ["--current-pane", "1", source, "absent", flag, value]
                        .into_iter()
                        .map(str::to_owned),
                )
                .unwrap_err();
                assert!(
                    error.to_string().contains("Use --settings"),
                    "{source} {flag}"
                );
            }
        }
        let conflict = parse(
            CHECK_VERB,
            [
                "--current-pane",
                "1",
                "--settings",
                "absent.json",
                "--settings-package",
                "absent.w11rollout",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap_err();
        assert_eq!(
            conflict.to_string(),
            "Choose --settings or --settings-package"
        );
    }
}
