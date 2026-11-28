use super::sampling;
use crate::{
    diagnostics::{CaptureFlags, read_capture_flags},
    offline,
};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, io::Write, path::Path};
use w11term::{
    control::{CpuCallGraph, CpuLaunchOptions},
    ssh::CpuCaptureSettings,
};

pub(super) const SAMPLING_FLAGS: &[&str] = &["--seconds", "--frequency", "--call-graph"];
pub(super) const COMMAND_FLAGS: &[&str] = &["--program", "--arg", "--directory"];

pub(crate) const SAVE_SETTINGS_VERB: &str = "save-cpu-capture-settings";
pub(crate) const SAVE_SETTINGS_HELP: &str = concat!(
    "w11term-cli save-cpu-capture-settings --mode process [SAMPLING OPTIONS] [--output-file PATH]\n",
    "w11term-cli save-cpu-capture-settings --mode command --program PROGRAM ",
    "[--arg ARG ...] [--directory PATH] [SAMPLING OPTIONS] [--output-file PATH]\n",
    "SAMPLING OPTIONS: [--seconds N] [--frequency HZ] [--call-graph fp|dwarf]",
);

pub(crate) fn save_settings(args: &[String], output: &mut dyn Write) -> Result<()> {
    let CaptureFlags {
        mut flags,
        arguments,
    } = read_capture_flags(SAVE_SETTINGS_VERB, args.iter().cloned(), |flag| {
        SAMPLING_FLAGS.contains(&flag)
            || COMMAND_FLAGS.contains(&flag)
            || matches!(flag, "--mode" | "--output-file")
    })?;
    let settings = match flags.remove("--mode").as_deref() {
        Some("process") => {
            ensure!(
                arguments.is_empty() && !has_flags(&flags, COMMAND_FLAGS),
                "Process settings use sampling options. Use command mode for executable inputs."
            );
            let (seconds, frequency, call_graph) = sampling(&mut flags)?;
            CpuCaptureSettings::Process {
                seconds,
                frequency,
                call_graph,
            }
        }
        Some("command") => {
            CpuCaptureSettings::Command(literal_command_options(&mut flags, arguments)?)
        }
        _ => bail!("Choose --mode process or command"),
    };
    let contents = settings.settings_json()?;
    offline::write_report(
        output,
        flags.get("--output-file").map(String::as_str),
        |writer| writer.write_all(contents.as_bytes()),
    )
}

pub(super) fn process_sampling(
    flags: &mut BTreeMap<String, String>,
) -> Result<(u8, u8, CpuCallGraph)> {
    let Some(file) = flags.remove("--settings-file") else {
        return sampling(flags);
    };
    ensure!(
        !has_flags(flags, SAMPLING_FLAGS),
        "Use --settings-file by itself for CPU sampling options"
    );
    match CpuCaptureSettings::load_settings(Path::new(&file))? {
        CpuCaptureSettings::Process {
            seconds,
            frequency,
            call_graph,
        } => Ok((seconds, frequency, call_graph)),
        CpuCaptureSettings::Command(_) => bail!("Choose process CPU capture settings"),
    }
}

pub(super) fn command_options(
    flags: &mut BTreeMap<String, String>,
    arguments: Vec<String>,
) -> Result<CpuLaunchOptions> {
    let Some(file) = flags.remove("--settings-file") else {
        return literal_command_options(flags, arguments);
    };
    ensure!(
        arguments.is_empty()
            && !has_flags(flags, SAMPLING_FLAGS)
            && !has_flags(flags, COMMAND_FLAGS),
        "Use --settings-file by itself for CPU command inputs"
    );
    match CpuCaptureSettings::load_settings(Path::new(&file))? {
        CpuCaptureSettings::Command(options) => Ok(options),
        CpuCaptureSettings::Process { .. } => bail!("Choose command CPU capture settings"),
    }
}

fn literal_command_options(
    flags: &mut BTreeMap<String, String>,
    arguments: Vec<String>,
) -> Result<CpuLaunchOptions> {
    let (seconds, frequency, call_graph) = sampling(flags)?;
    let options = CpuLaunchOptions {
        program: flags.remove("--program").context("provide --program")?,
        arguments,
        directory: flags.remove("--directory").unwrap_or_default(),
        seconds,
        frequency,
        call_graph,
    };
    options.validate()?;
    Ok(options)
}

fn has_flags(flags: &BTreeMap<String, String>, candidates: &[&str]) -> bool {
    candidates.iter().any(|flag| flags.contains_key(*flag))
}
