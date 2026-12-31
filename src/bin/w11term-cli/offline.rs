use super::{
    analysis_usage, command_reference, cpu_profile, deployment_evidence, diagnostics,
    dotfile_profiles, dotfiles, group_files, health, logs, packet_capture, sftp_folder_capture,
    sftp_folder_check, syscall_capture, text_files, tool_bundles, triage, workspace_file,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    io::{self, Write},
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::Reply, diagnostic_text::parse_unsigned_hundredths, options::default_profiles_path,
    profiles::ProfileStore, transcript,
};

type OfflineCommand = fn(&[String], &mut dyn Write) -> Result<()>;

pub(super) fn run(args: &[String]) -> Option<ExitCode> {
    let (verb, args) = args.split_first()?;
    if verb == "explorer-menu" {
        return Some(run_command(
            args,
            super::explorer_menu::HELP,
            super::explorer_menu::run,
        ));
    }
    if verb == text_files::COMPARE_VERB {
        return Some(run_command(
            args,
            text_files::COMPARE_HELP,
            text_files::compare,
        ));
    }
    if verb == text_files::CHECK_VERB {
        return Some(run_command(args, text_files::CHECK_HELP, text_files::check));
    }
    if verb == tool_bundles::PREPARE_VERB {
        return Some(run_command(
            args,
            tool_bundles::PREPARE_HELP,
            tool_bundles::prepare,
        ));
    }
    if verb == cpu_profile::COMPARE_VERB {
        return Some(run_command(
            args,
            cpu_profile::COMPARE_HELP,
            cpu_profile::compare_files,
        ));
    }
    if verb == deployment_evidence::COMPARE_VERB {
        return Some(run_command(
            args,
            deployment_evidence::COMPARE_HELP,
            deployment_evidence::compare,
        ));
    }
    if verb == cpu_profile::COMPARE_SYMBOLS_VERB {
        return Some(run_command(
            args,
            cpu_profile::COMPARE_SYMBOLS_HELP,
            cpu_profile::compare_symbols,
        ));
    }
    if verb == syscall_capture::COMPARE_VERB {
        return Some(run_command(
            args,
            syscall_capture::COMPARE_HELP,
            syscall_capture::compare_files,
        ));
    }
    if verb == syscall_capture::COMPARE_SUMMARIES_VERB {
        return Some(run_command(
            args,
            syscall_capture::COMPARE_SUMMARIES_HELP,
            syscall_capture::compare_summaries,
        ));
    }
    if verb == health::CHECK_VERB {
        return Some(run_command(args, health::CHECK_HELP, health::check_files));
    }
    if verb == health::docker_usage::CHECK_VERB {
        return Some(run_command(
            args,
            health::docker_usage::CHECK_HELP,
            health::docker_usage::check,
        ));
    }
    if verb == health::docker_usage::CHECK_RECORDING_VERB {
        return Some(run_command(
            args,
            health::docker_usage::CHECK_RECORDING_HELP,
            health::docker_usage::check_recording,
        ));
    }
    if verb == health::docker_usage::CHECK_RECORDINGS_VERB {
        return Some(run_command(
            args,
            health::docker_usage::CHECK_RECORDINGS_HELP,
            health::docker_usage::check_recordings,
        ));
    }
    if verb == health::CHECK_GROUP_VERB {
        return Some(run_command(
            args,
            health::CHECK_GROUP_HELP,
            health::check_group_files,
        ));
    }
    if verb == health::COMPARE_GROUP_WATCHES_VERB {
        return Some(run_command(
            args,
            health::COMPARE_GROUP_WATCHES_HELP,
            health::compare_group_watches,
        ));
    }
    if verb == health::watch_evidence::CHECK_VERB {
        return Some(run_command(
            args,
            health::watch_evidence::CHECK_HELP,
            health::watch_evidence::check,
        ));
    }
    if verb == group_files::VERB {
        return Some(run_command(args, group_files::HELP, group_files::check));
    }
    if verb == sftp_folder_check::VERB {
        return Some(run_command(
            args,
            sftp_folder_check::HELP,
            sftp_folder_check::check,
        ));
    }
    if verb == sftp_folder_capture::VERIFY_SETTINGS_VERB {
        return Some(run_command(
            args,
            sftp_folder_capture::VERIFY_SETTINGS_HELP,
            sftp_folder_capture::verify_settings,
        ));
    }
    if verb == sftp_folder_capture::INSPECT_SETTINGS_BUNDLE_VERB {
        return Some(run_command(
            args,
            sftp_folder_capture::INSPECT_SETTINGS_BUNDLE_HELP,
            sftp_folder_capture::inspect_settings_bundle,
        ));
    }
    if verb == sftp_folder_capture::COMPARE_SETTINGS_BUNDLES_VERB {
        return Some(run_command(
            args,
            sftp_folder_capture::COMPARE_SETTINGS_BUNDLES_HELP,
            sftp_folder_capture::compare_settings_bundles,
        ));
    }
    if verb == triage::CHECK_VERB {
        return Some(run_command(args, triage::CHECK_HELP, triage::check_files));
    }
    if verb == triage::CHECK_BATCHES_VERB {
        return Some(run_command(
            args,
            triage::CHECK_BATCHES_HELP,
            triage::check_batches,
        ));
    }
    if verb == logs::CHECK_VERB {
        return Some(run_command(args, logs::CHECK_HELP, logs::check_files));
    }
    if verb == logs::watch_verification::VERB {
        return Some(run_command(
            args,
            logs::watch_verification::HELP,
            logs::watch_verification::verify,
        ));
    }
    if verb == logs::search::RESUME_VERB {
        return Some(run_command(
            args,
            logs::search::RESUME_HELP,
            logs::search::resume,
        ));
    }
    if verb == logs::search::CORRELATE_VERB {
        return Some(run_command(
            args,
            logs::search::CORRELATE_HELP,
            logs::search::correlate,
        ));
    }
    if verb == logs::search::BATCH_VERB {
        return Some(run_command(
            args,
            logs::search::BATCH_HELP,
            logs::search::run_batch,
        ));
    }
    if verb == packet_capture::CHECK_VERB {
        return Some(run_command(
            args,
            packet_capture::CHECK_HELP,
            packet_capture::check_files,
        ));
    }
    if verb == packet_capture::CHECK_EXCERPTS_VERB {
        return Some(run_command(
            args,
            packet_capture::CHECK_EXCERPTS_HELP,
            packet_capture::check_excerpts,
        ));
    }
    if verb == health::CHECK_HISTORY_VERB {
        return Some(run_command(
            args,
            health::CHECK_HISTORY_HELP,
            health::check_histories,
        ));
    }
    if verb == health::oom::VERB {
        return Some(run_command(
            args,
            health::oom::HELP,
            health::oom::check_file,
        ));
    }
    if verb == health::descriptor::VERB {
        return Some(run_command(
            args,
            health::descriptor::HELP,
            health::descriptor::check_files,
        ));
    }
    if verb == health::process_storage_history::VERB {
        return Some(run_command(
            args,
            health::process_storage_history::HELP,
            health::process_storage_history::check_files,
        ));
    }
    if verb == health::process_memory::CHECK_VERB {
        return Some(run_command(
            args,
            health::process_memory::CHECK_HELP,
            health::process_memory::check_files,
        ));
    }
    if verb == health::process_memory::HISTORY_CHECK_VERB {
        return Some(run_command(
            args,
            health::process_memory::HISTORY_CHECK_HELP,
            health::process_memory::check_histories,
        ));
    }
    let (help, command): (&str, OfflineCommand) = match verb.as_str() {
        analysis_usage::VERB => (analysis_usage::HELP, analysis_usage::run),
        command_reference::VERB => (command_reference::HELP, command_reference::lookup),
        diagnostics::LIST_VERB => (diagnostics::LIST_HELP, diagnostics::list_saved),
        sftp_folder_check::SAVE_POLICY_VERB => (
            sftp_folder_check::SAVE_POLICY_HELP,
            sftp_folder_check::save_policy,
        ),
        health::SAVE_GROUP_POLICY_VERB => {
            (health::SAVE_GROUP_POLICY_HELP, health::save_group_policy)
        }
        health::rollout::SAVE_VERB => (health::rollout::SAVE_HELP, health::rollout::save),
        health::rollout::INSPECT_VERB => (health::rollout::INSPECT_HELP, health::rollout::inspect),
        sftp_folder_capture::SAVE_SETTINGS_VERB => (
            sftp_folder_capture::SAVE_SETTINGS_HELP,
            sftp_folder_capture::save_settings,
        ),
        sftp_folder_capture::BUNDLE_SETTINGS_VERB => (
            sftp_folder_capture::BUNDLE_SETTINGS_HELP,
            sftp_folder_capture::bundle_settings,
        ),
        sftp_folder_capture::UNPACK_SETTINGS_VERB => (
            sftp_folder_capture::UNPACK_SETTINGS_HELP,
            sftp_folder_capture::unpack_settings,
        ),
        deployment_evidence::SUMMARY_VERB => (
            deployment_evidence::SUMMARY_HELP,
            deployment_evidence::summarize,
        ),
        deployment_evidence::EXTRACT_VERB => (
            deployment_evidence::EXTRACT_HELP,
            deployment_evidence::extract,
        ),
        deployment_evidence::EXTRACT_RUN_VERB => (
            deployment_evidence::EXTRACT_RUN_HELP,
            deployment_evidence::extract_run,
        ),
        dotfiles::VERB => (dotfiles::HELP, dotfiles::save),
        dotfiles::INSPECT_VERB => (dotfiles::INSPECT_HELP, dotfiles::inspect),
        dotfiles::COMPARE_VERB => (dotfiles::COMPARE_HELP, dotfiles::compare),
        dotfile_profiles::VERB => (dotfile_profiles::HELP, dotfile_profiles::audit),
        dotfile_profiles::ROLLOUT_VERB => {
            (dotfile_profiles::ROLLOUT_HELP, dotfile_profiles::rollout)
        }
        dotfile_profiles::ROLLBACK_VERB => {
            (dotfile_profiles::ROLLBACK_HELP, dotfile_profiles::rollback)
        }
        tool_bundles::AUDIT_VERB => (tool_bundles::AUDIT_HELP, tool_bundles::audit),
        tool_bundles::ROLLOUT_VERB => (tool_bundles::ROLLOUT_HELP, tool_bundles::rollout),
        tool_bundles::ROLLBACK_VERB => (tool_bundles::ROLLBACK_HELP, tool_bundles::rollback),
        cpu_profile::INSPECT_VERB => (cpu_profile::INSPECT_HELP, cpu_profile::inspect_file),
        cpu_profile::EXPORT_VERB => (cpu_profile::EXPORT_HELP, cpu_profile::export_flame_graph),
        cpu_profile::VERIFY_REPORT_VERB => {
            (cpu_profile::VERIFY_REPORT_HELP, cpu_profile::verify_report)
        }
        cpu_profile::SAVE_SETTINGS_VERB => {
            (cpu_profile::SAVE_SETTINGS_HELP, cpu_profile::save_settings)
        }
        syscall_capture::INSPECT_VERB => (
            syscall_capture::INSPECT_HELP,
            syscall_capture::inspect_files,
        ),
        syscall_capture::SAVE_SETTINGS_VERB => (
            syscall_capture::SAVE_SETTINGS_HELP,
            syscall_capture::save_settings,
        ),
        syscall_capture::VERIFY_REPORT_VERB => (
            syscall_capture::VERIFY_REPORT_HELP,
            syscall_capture::verify_report,
        ),
        triage::SEARCH_VERB => (triage::SEARCH_HELP, triage::search_file),
        triage::SUMMARY_VERB => (triage::SUMMARY_HELP, triage::summarize_batch),
        triage::COMPARE_VERB => (triage::COMPARE_HELP, triage::compare_files),
        triage::COMPARE_BATCHES_VERB => (triage::COMPARE_BATCHES_HELP, triage::compare_batches),
        triage::SAVE_SETTINGS_VERB => (triage::SAVE_SETTINGS_HELP, triage::save_settings),
        health::COMPARE_VERB => (health::COMPARE_HELP, health::compare_files),
        health::docker_usage::VERB => (health::docker_usage::HELP, health::docker_usage::compare),
        health::docker_usage::COMPARE_RECORDINGS_VERB => (
            health::docker_usage::COMPARE_RECORDINGS_HELP,
            health::docker_usage::compare_recordings,
        ),
        health::docker_usage::SUMMARY_VERB => (
            health::docker_usage::SUMMARY_HELP,
            health::docker_usage::summarize,
        ),
        health::docker_usage::EXTRACT_VERB => (
            health::docker_usage::EXTRACT_HELP,
            health::docker_usage::extract,
        ),
        health::docker_usage::EXTRACT_ARCHIVE_VERB => (
            health::docker_usage::EXTRACT_ARCHIVE_HELP,
            health::docker_usage::extract_archive,
        ),
        health::COMPARE_GROUP_VERB => (health::COMPARE_GROUP_HELP, health::compare_group_files),
        health::COMPARE_GROUP_CHECKS_VERB => (
            health::COMPARE_GROUP_CHECKS_HELP,
            health::compare_group_checks,
        ),
        health::watch_evidence::SUMMARY_VERB => (
            health::watch_evidence::SUMMARY_HELP,
            health::watch_evidence::summarize,
        ),
        health::watch_evidence::HISTORY_VERB => (
            health::watch_evidence::HISTORY_HELP,
            health::watch_evidence::history,
        ),
        health::watch_evidence::EXTRACT_VERB => (
            health::watch_evidence::EXTRACT_HELP,
            health::watch_evidence::extract,
        ),
        health::watch_evidence::EXTRACT_SETUP_VERB => (
            health::watch_evidence::EXTRACT_SETUP_HELP,
            health::watch_evidence::extract_setup,
        ),
        health::watch_evidence::EXTRACT_ARCHIVE_VERB => (
            health::watch_evidence::EXTRACT_ARCHIVE_HELP,
            health::watch_evidence::extract_archive,
        ),
        health::COMPARE_HISTORY_VERB => (health::COMPARE_HISTORY_HELP, health::compare_histories),
        health::process_memory::VERB => (
            health::process_memory::HELP,
            health::process_memory::compare_files,
        ),
        health::process_memory::SUMMARY_VERB => (
            health::process_memory::SUMMARY_HELP,
            health::process_memory::summarize_history,
        ),
        health::process_memory::HISTORY_COMPARE_VERB => (
            health::process_memory::HISTORY_COMPARE_HELP,
            health::process_memory::compare_histories,
        ),
        health::oom_bundle::PACK_VERB => (health::oom_bundle::PACK_HELP, health::oom_bundle::pack),
        health::oom_bundle::UNPACK_VERB => {
            (health::oom_bundle::UNPACK_HELP, health::oom_bundle::unpack)
        }
        health::oom_bundle::SUMMARY_VERB => (
            health::oom_bundle::SUMMARY_HELP,
            health::oom_bundle::summarize,
        ),
        health::oom_bundle::COMPARE_VERB => (
            health::oom_bundle::COMPARE_HELP,
            health::oom_bundle::compare,
        ),
        logs::VERB => (logs::HELP, logs::compare_files),
        logs::UNPACK_VERB => (logs::UNPACK_HELP, logs::unpack),
        logs::watch_verification::PACK_VERB => (
            logs::watch_verification::PACK_HELP,
            logs::watch_verification::pack,
        ),
        logs::bookmarks::LIST_VERB => (logs::bookmarks::LIST_HELP, logs::bookmarks::list),
        logs::bookmarks::EXPORT_VERB => (logs::bookmarks::EXPORT_HELP, logs::bookmarks::export),
        logs::bookmarks::IMPORT_VERB => (logs::bookmarks::IMPORT_HELP, logs::bookmarks::import),
        logs::bookmarks::TIMELINE_VERB => (
            logs::bookmarks::TIMELINE_HELP,
            logs::bookmarks::build_timeline,
        ),
        logs::search::VERB => (logs::search::HELP, logs::search::run),
        logs::search::RELINK_VERB => (logs::search::RELINK_HELP, logs::search::relink),
        logs::search::MARKDOWN_VERB => (logs::search::MARKDOWN_HELP, logs::search::export_markdown),
        logs::timeline_bundle::PACK_VERB => (
            logs::timeline_bundle::PACK_HELP,
            logs::timeline_bundle::pack,
        ),
        logs::timeline_bundle::UNPACK_VERB => (
            logs::timeline_bundle::UNPACK_HELP,
            logs::timeline_bundle::unpack,
        ),
        packet_capture::INSPECT_VERB => {
            (packet_capture::INSPECT_HELP, packet_capture::inspect_file)
        }
        packet_capture::COMPARE_VERB => {
            (packet_capture::COMPARE_HELP, packet_capture::compare_files)
        }
        packet_capture::COMPARE_EXCERPTS_VERB => (
            packet_capture::COMPARE_EXCERPTS_HELP,
            packet_capture::compare_excerpts,
        ),
        packet_capture::CLIP_VERB => (packet_capture::CLIP_HELP, packet_capture::clip_file),
        packet_capture::CLIP_CAPTURES_VERB => (
            packet_capture::CLIP_CAPTURES_HELP,
            packet_capture::clip_captures,
        ),
        packet_capture::CLIP_EXCERPTS_VERB => (
            packet_capture::CLIP_EXCERPTS_HELP,
            packet_capture::clip_excerpts,
        ),
        packet_capture::PACK_EXCERPTS_VERB => (
            packet_capture::PACK_EXCERPTS_HELP,
            packet_capture::pack_excerpts,
        ),
        packet_capture::UNPACK_EXCERPTS_VERB => (
            packet_capture::UNPACK_EXCERPTS_HELP,
            packet_capture::unpack_excerpts,
        ),
        packet_capture::VERIFY_REPORT_VERB => (
            packet_capture::VERIFY_REPORT_HELP,
            packet_capture::verify_report,
        ),
        packet_capture::SAVE_SETTINGS_VERB => (
            packet_capture::SAVE_SETTINGS_HELP,
            packet_capture::save_settings,
        ),
        workspace_file::EXPORT_VERB => (workspace_file::EXPORT_HELP, workspace_file::export),
        workspace_file::INSPECT_VERB => (workspace_file::INSPECT_HELP, workspace_file::inspect),
        workspace_file::IMPORT_VERB => (workspace_file::IMPORT_HELP, workspace_file::import),
        _ => return None,
    };
    Some(run_command(args, help, |args, output| {
        command(args, output).map(|()| ExitCode::SUCCESS)
    }))
}

fn run_command(
    args: &[String],
    help: &str,
    command: impl FnOnce(&[String], &mut dyn Write) -> Result<ExitCode>,
) -> ExitCode {
    if args == ["--help"] || args == ["-h"] {
        println!("{help}");
        return ExitCode::SUCCESS;
    }
    match command(args, &mut io::stdout().lock()) {
        Ok(exit) => exit,
        Err(error) => {
            let reply = Reply::from_result(Err(error));
            eprintln!("{}", serde_json::to_string(&reply).unwrap());
            ExitCode::FAILURE
        }
    }
}

pub(super) fn profile_store(catalog: Option<&str>) -> Result<ProfileStore> {
    let catalog = match catalog {
        Some(path) => path::absolute(path)?,
        None => default_profiles_path()?,
    };
    ensure!(
        catalog
            .metadata()
            .with_context(|| format!("Opening profile catalog {}", catalog.display()))?
            .is_file(),
        "The profile catalog must be a regular file"
    );
    ProfileStore::new(catalog)
}

pub(super) struct ProfileRollout<'a> {
    pub store: ProfileStore,
    pub profiles: Vec<String>,
    pub candidate: PathBuf,
    pub review: Option<&'a str>,
}

pub(super) fn profile_rollout<'a>(
    args: &'a [String],
    missing_candidate: &'static str,
) -> Result<ProfileRollout<'a>> {
    profile_rollout_with(args, missing_candidate, |_, _| Ok(false))
}

pub(super) fn profile_rollout_with<'a>(
    args: &'a [String],
    missing_candidate: &'static str,
    mut extra: impl FnMut(&str, &mut std::slice::Iter<'a, String>) -> Result<bool>,
) -> Result<ProfileRollout<'a>> {
    let mut catalog = None;
    let mut candidate = None;
    let mut review = None;
    let mut profiles = Vec::new();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        if extra(flag, &mut args)? {
            continue;
        }
        let value = args
            .next()
            .with_context(|| format!("{flag} requires a value"))?;
        let target = match flag.as_str() {
            "--profiles" => &mut catalog,
            "--candidate" => &mut candidate,
            "--review" => &mut review,
            "--profile" => {
                profiles.push(value.clone());
                continue;
            }
            _ => bail!("unsupported profile rollout option {flag}"),
        };
        ensure!(
            target.replace(value.as_str()).is_none(),
            "specify {flag} only once"
        );
    }
    let candidate = path::absolute(candidate.context(missing_candidate)?)?;
    Ok(ProfileRollout {
        store: profile_store(catalog)?,
        profiles,
        candidate,
        review,
    })
}

pub(super) fn rollback_args(args: &[String]) -> Result<(&Path, Option<&str>)> {
    match args {
        [path] => Ok((Path::new(path), None)),
        [path, flag, token] if flag == "--review" => Ok((Path::new(path), Some(token.as_str()))),
        _ => bail!("Provide the saved rollout reply and optionally --review TOKEN"),
    }
}

pub(super) struct CaptureReportPaths {
    pub capture: PathBuf,
    pub report: PathBuf,
    pub settings: Option<PathBuf>,
}

impl CaptureReportPaths {
    pub(super) fn parse(args: &[String]) -> Result<Self> {
        let [capture, report, rest @ ..] = args else {
            bail!("Provide the capture and report paths");
        };
        let settings = match rest {
            [] => None,
            [flag, path] if flag == "--save-settings" => Some(path::absolute(path)?),
            _ => bail!("After the two paths, use --save-settings PATH at most once"),
        };
        Ok(Self {
            capture: path::absolute(capture)?,
            report: path::absolute(report)?,
            settings,
        })
    }
}

pub(super) fn parse_percentage_points(flag: &str, value: &str) -> Result<u16> {
    parse_unsigned_hundredths(value)
        .filter(|&hundredths| hundredths <= 10_000)
        .map(|hundredths| hundredths as u16)
        .with_context(|| {
            format!("{flag} requires a number from 0 to 100 with up to two decimal places")
        })
}

pub(super) fn write_report(
    stdout: &mut dyn Write,
    output_file: Option<&str>,
    write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> Result<()> {
    if let Some(path) = output_file {
        let output_file = path::absolute(path)?;
        transcript::save_with(&output_file, false, |file| write(file))?;
        write_reply(stdout, serde_json::json!({"path": output_file}))?;
    } else {
        write(stdout).context("Writing the offline report")?;
    }
    Ok(())
}

pub(super) fn write_reply(stdout: &mut dyn Write, result: impl serde::Serialize) -> Result<()> {
    let reply = Reply::from_result(Ok(serde_json::to_value(result)?));
    serde_json::to_writer(&mut *stdout, &reply)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}
