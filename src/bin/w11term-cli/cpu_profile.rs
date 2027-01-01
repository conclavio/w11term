use super::{
    diagnostics::{CaptureFlags, read_capture_flags},
    offline,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::Write,
    num::NonZeroU64,
    path::{self, Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};
use w11term::{
    control::{CpuCallGraph, CpuProfileOptions, Reply, Request},
    cpu_profile::{
        CallPathComparison, Comparison, HotspotSort, Profile, SymbolComparison,
        flame_graph::{Differential, ProfileSide, write_svg},
    },
    ssh::{CpuCaptureSettings, CpuProfileCaptureReport, verify_cpu_profile_report},
};

#[path = "cpu_profile/settings.rs"]
mod settings;
pub(super) use settings::{SAVE_SETTINGS_HELP, SAVE_SETTINGS_VERB, save_settings};

pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] preview-cpu-profile --pane ID --target-pid PID [--tid TID] ",
    "[SAMPLING OPTIONS | --settings-file PATH]\n",
    "w11term-cli [--pid PID] capture-cpu-profile --pane ID --target-pid PID [--tid TID --thread-start-ticks N] ",
    "[SAMPLING OPTIONS | --settings-file PATH] ",
    "--connection-generation N --process-start-ticks N --output-file PATH [--job-id HEX] [--perf-data PATH] [--report-file PATH]\n",
    "w11term-cli [--pid PID] stop-cpu-profile --pane ID --connection-generation N --job-id HEX\n",
    "w11term-cli [--pid PID] preview-cpu-command --pane ID (--program PROGRAM [COMMAND OPTIONS] | --settings-file PATH)\n",
    "w11term-cli [--pid PID] capture-cpu-command --pane ID (--program PROGRAM [COMMAND OPTIONS] | --settings-file PATH) ",
    "--connection-generation N --review-id ID --job-id HEX --output-file PATH [--perf-data PATH] [--report-file PATH]\n",
    "w11term-cli [--pid PID] stop-cpu-command --pane ID --connection-generation N --job-id HEX\n",
    "COMMAND OPTIONS: [--arg ARG ...] [--directory PATH] [SAMPLING OPTIONS]\n",
    "SAMPLING OPTIONS: [--seconds N] [--frequency HZ] [--call-graph fp|dwarf]",
);

pub(super) const COMPARE_VERB: &str = "compare-cpu-profiles";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-cpu-profiles BEFORE AFTER [--format json] [--filter TEXT] ",
    "[--before-report PATH] [--after-report PATH] [--max-stack-increase-pp POINTS] [--output-file PATH]\n",
    "w11term-cli compare-cpu-profiles BEFORE AFTER --format svg [--widths before|after] [--output-file PATH]",
);

pub(super) const INSPECT_VERB: &str = "inspect-cpu-profile";
pub(super) const INSPECT_HELP: &str = concat!(
    "w11term-cli inspect-cpu-profile PROFILE ",
    "[--filter TEXT | --symbol NAME [--offset N]] ",
    "[--sort self|inclusive] [--limit 1..500] [--output-file PATH]",
);

pub(super) fn inspect_file(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [input, rest @ ..] = args else {
        bail!("Provide the folded profile path");
    };
    let CaptureFlags { flags, .. } =
        read_capture_flags(INSPECT_VERB, rest.iter().cloned(), |flag| {
            matches!(
                flag,
                "--sort" | "--filter" | "--symbol" | "--offset" | "--limit" | "--output-file"
            )
        })?;
    let symbol = flags.get("--symbol");
    ensure!(
        symbol.is_none() || !flags.contains_key("--filter"),
        "Choose --symbol or --filter"
    );
    let offset = flags.get("--offset");
    ensure!(
        symbol.is_some() || offset.is_none(),
        "--offset requires --symbol"
    );
    let offset = parse_report_offset(offset)?;
    let sort = parse_hotspot_sort(flags.get("--sort").map(String::as_str))?;
    let limit = parse_report_limit(flags.get("--limit"))?;
    let input = Path::new(input);
    let profile = Profile::open(input)
        .with_context(|| format!("Reading the CPU profile {}", input.display()))?;
    let output_file = flags.get("--output-file").map(String::as_str);
    if let Some(symbol) = symbol {
        let paths = profile
            .find_symbol_call_paths(symbol, sort)
            .with_context(|| format!("No call paths for exact symbol {symbol:?}"))?;
        return offline::write_report(stdout, output_file, |dest| {
            paths.write_json(input, offset, limit, dest)
        });
    }
    let summary = profile.hotspots(
        flags.get("--filter").map_or("", String::as_str),
        sort,
        limit,
    );
    offline::write_report(stdout, output_file, |dest| summary.write_json(input, dest))
}

pub(super) const EXPORT_VERB: &str = "export-cpu-flame-graph";
pub(super) const EXPORT_HELP: &str =
    "w11term-cli export-cpu-flame-graph PROFILE [--stack CALLER;CALLEE] [--output-file PATH]";

pub(super) fn export_flame_graph(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [input, rest @ ..] = args else {
        bail!("Provide the folded profile path");
    };
    let CaptureFlags { flags, .. } =
        read_capture_flags(EXPORT_VERB, rest.iter().cloned(), |flag| {
            matches!(flag, "--stack" | "--output-file")
        })?;
    let profile = Profile::open(Path::new(input))
        .with_context(|| format!("Reading the CPU profile {input}"))?;
    let root = match flags.get("--stack") {
        Some(stack) => profile
            .stack_frame(stack)
            .with_context(|| format!("No call path matches --stack {stack:?}"))?,
        None => 0,
    };
    offline::write_report(
        stdout,
        flags.get("--output-file").map(String::as_str),
        |dest| write_svg(&profile, root, dest),
    )
}

pub(super) const COMPARE_SYMBOLS_VERB: &str = "compare-cpu-symbols";
pub(super) const COMPARE_SYMBOLS_HELP: &str = concat!(
    "w11term-cli compare-cpu-symbols BEFORE AFTER [--sort self|inclusive] [--filter TEXT] ",
    "[--max-symbol-increase-pp POINTS] [--before-report PATH] [--after-report PATH] [--output-file PATH]\n",
    "w11term-cli compare-cpu-symbols BEFORE AFTER --symbol NAME [--sort self|inclusive] ",
    "[--offset N] [--limit 1..500] [--max-call-path-increase-pp POINTS] ",
    "[--before-report PATH] [--after-report PATH] [--output-file PATH]",
);

pub(super) fn compare_symbols(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [before, after, rest @ ..] = args else {
        bail!("Provide the Before and After folded profile paths");
    };
    let CaptureFlags { flags, .. } =
        read_capture_flags(COMPARE_SYMBOLS_VERB, rest.iter().cloned(), |flag| {
            matches!(
                flag,
                "--sort"
                    | "--filter"
                    | "--symbol"
                    | "--offset"
                    | "--limit"
                    | "--before-report"
                    | "--after-report"
                    | "--output-file"
                    | "--max-symbol-increase-pp"
                    | "--max-call-path-increase-pp"
            )
        })?;
    let symbol = flags.get("--symbol");
    let offset = flags.get("--offset");
    let page_limit = flags.get("--limit");
    ensure!(
        symbol.is_some() || (offset.is_none() && page_limit.is_none()),
        "--offset and --limit require --symbol for {COMPARE_SYMBOLS_VERB}"
    );
    ensure!(
        symbol.is_none() || !flags.contains_key("--filter"),
        "Choose --symbol or --filter"
    );
    ensure!(
        symbol.is_none() || !flags.contains_key("--max-symbol-increase-pp"),
        "--max-symbol-increase-pp applies to aggregate symbol comparisons"
    );
    ensure!(
        symbol.is_some() || !flags.contains_key("--max-call-path-increase-pp"),
        "--max-call-path-increase-pp requires --symbol"
    );
    let offset = parse_report_offset(offset)?;
    let page_limit = parse_report_limit(page_limit)?;
    let sort = parse_hotspot_sort(flags.get("--sort").map(String::as_str))?;
    let limit_flag = if symbol.is_some() {
        "--max-call-path-increase-pp"
    } else {
        "--max-symbol-increase-pp"
    };
    let limit = flags
        .get(limit_flag)
        .map(|value| offline::parse_percentage_points(limit_flag, value))
        .transpose()?;
    let paths = [PathBuf::from(before), PathBuf::from(after)];
    let profiles = read_comparison_profiles(&paths)?.map(Arc::new);
    let reports = verify_comparison_reports(
        &paths,
        [flags.get("--before-report"), flags.get("--after-report")],
    )?;
    let paths = paths.each_ref().map(PathBuf::as_path);
    let reports = reports.each_ref().map(Option::as_ref);
    let output_file = flags.get("--output-file").map(String::as_str);
    let mut passed = true;
    if let Some(symbol) = symbol {
        let comparison = CallPathComparison::new(profiles, symbol, sort).with_context(|| {
            format!("No call paths for exact symbol {symbol:?} in either profile")
        })?;
        offline::write_report(stdout, output_file, |dest| {
            if let Some(limit) = limit {
                passed = comparison.write_json_with_path_increase_limit(
                    paths, reports, offset, page_limit, limit, dest,
                )?;
                Ok(())
            } else {
                comparison.write_json(paths, reports, offset, page_limit, dest)
            }
        })?;
        return Ok(comparison_exit_code(passed));
    }
    let comparison = SymbolComparison::new(
        profiles,
        flags.get("--filter").map_or("", String::as_str),
        sort,
    );
    offline::write_report(stdout, output_file, |dest| {
        if let Some(limit) = limit {
            passed =
                comparison.write_json_with_symbol_increase_limit(paths, reports, limit, dest)?;
            Ok(())
        } else {
            comparison.write_json(paths, reports, dest)
        }
    })?;
    Ok(comparison_exit_code(passed))
}

fn parse_report_offset(value: Option<&String>) -> Result<usize> {
    Ok(value
        .map(|value| value.parse::<usize>())
        .transpose()
        .context("--offset requires a nonnegative integer")?
        .unwrap_or_default())
}

fn parse_report_limit(value: Option<&String>) -> Result<usize> {
    value
        .map_or("20", String::as_str)
        .parse::<usize>()
        .ok()
        .filter(|limit| (1..=500).contains(limit))
        .context("--limit requires an integer from 1 to 500")
}

fn parse_hotspot_sort(value: Option<&str>) -> Result<HotspotSort> {
    match value {
        None | Some("self") => Ok(HotspotSort::SelfSamples),
        Some("inclusive") => Ok(HotspotSort::Inclusive),
        Some(_) => bail!("--sort requires self or inclusive"),
    }
}

pub(super) const VERIFY_REPORT_VERB: &str = "verify-cpu-profile-report";
pub(super) const VERIFY_REPORT_HELP: &str = "w11term-cli verify-cpu-profile-report PROFILE REPORT [--perf-data PATH] [--save-settings PATH]";

pub(super) fn verify_report(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [profile, report, rest @ ..] = args else {
        bail!("Provide the folded profile and report paths");
    };
    let CaptureFlags { mut flags, .. } =
        read_capture_flags(VERIFY_REPORT_VERB, rest.iter().cloned(), |flag| {
            matches!(flag, "--perf-data" | "--save-settings")
        })?;
    let perf_data = flags
        .remove("--perf-data")
        .map(path::absolute)
        .transpose()?;
    let save_settings = flags
        .remove("--save-settings")
        .map(path::absolute)
        .transpose()?;
    let profile = path::absolute(profile)?;
    let report = path::absolute(report)?;
    let verified = verify_cpu_profile_report(&profile, &report, perf_data.as_deref())?;
    let mut result = serde_json::json!({
        "profile_path": profile,
        "report_path": report,
        "verified_perf_data_path": perf_data,
        "report": verified,
    });
    if let Some(path) = save_settings {
        CpuCaptureSettings::from(&verified).save_settings(&path)?;
        result["settings_path"] = serde_json::json!(path);
    }
    let reply = Reply::from_result(Ok(result));
    serde_json::to_writer(&mut *stdout, &reply)?;
    writeln!(stdout)?;
    Ok(())
}

pub(super) fn compare_files(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let mut args = args.iter();
    let before = args.next().context("provide the BEFORE folded profile")?;
    let after = args.next().context("provide the AFTER folded profile")?;
    let mut filter = None;
    let mut output_file = None;
    let mut format = None;
    let mut widths = None;
    let mut before_report = None;
    let mut after_report = None;
    let mut increase_limit = None;
    while let Some(flag) = args.next() {
        let target = match flag.as_str() {
            "--filter" => &mut filter,
            "--output-file" => &mut output_file,
            "--format" => &mut format,
            "--widths" => &mut widths,
            "--before-report" => &mut before_report,
            "--after-report" => &mut after_report,
            "--max-stack-increase-pp" => &mut increase_limit,
            _ => bail!("unknown option {flag} for {COMPARE_VERB}"),
        };
        ensure!(target.is_none(), "specify {flag} only once");
        *target = Some(
            args.next()
                .with_context(|| format!("{flag} requires a value"))?,
        );
    }
    let widths = widths.map(String::as_str);
    let svg_side = match format.map(String::as_str) {
        None | Some("json") => {
            ensure!(widths.is_none(), "--widths requires --format svg");
            None
        }
        Some("svg") => {
            ensure!(
                filter.is_none(),
                "SVG uses both full profiles. --filter applies to JSON reports"
            );
            ensure!(
                before_report.is_none() && after_report.is_none(),
                "--before-report and --after-report apply to JSON comparisons"
            );
            ensure!(
                increase_limit.is_none(),
                "--max-stack-increase-pp applies to JSON comparisons"
            );
            Some(match widths {
                None | Some("after") => ProfileSide::After,
                Some("before") => ProfileSide::Before,
                Some(_) => bail!("--widths requires before or after"),
            })
        }
        Some(_) => bail!("--format requires json or svg"),
    };
    let increase_limit = increase_limit
        .map(|value| offline::parse_percentage_points("--max-stack-increase-pp", value))
        .transpose()?;
    let paths = [PathBuf::from(before), PathBuf::from(after)];
    let profiles = read_comparison_profiles(&paths)?.map(Arc::new);
    let output_file = output_file.map(String::as_str);
    let mut passed = true;
    match svg_side {
        Some(side) => {
            let comparison = Arc::new(Comparison::new(profiles, paths));
            offline::write_report(stdout, output_file, |dest| {
                Differential { comparison, side }.write_svg(0, dest)
            })
        }
        None => {
            let reports = verify_comparison_reports(&paths, [before_report, after_report])?;
            let comparison = Arc::new(Comparison::new(profiles, paths));
            let report = comparison.filter(filter.map_or("", String::as_str));
            offline::write_report(stdout, output_file, |dest| {
                let reports = reports.each_ref().map(Option::as_ref);
                if let Some(limit) = increase_limit {
                    passed = report.write_json_with_stack_increase_limit(dest, reports, limit)?;
                    Ok(())
                } else {
                    report.write_json_with_capture_reports(dest, reports)
                }
            })
        }
    }?;
    Ok(comparison_exit_code(passed))
}

fn comparison_exit_code(passed: bool) -> ExitCode {
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn read_comparison_profiles(paths: &[PathBuf; 2]) -> Result<[Profile; 2]> {
    let read = |side: usize, label| {
        Profile::open(&paths[side])
            .with_context(|| format!("Reading the {label} CPU profile {}", paths[side].display()))
    };
    Ok([read(0, "before")?, read(1, "after")?])
}

fn verify_comparison_reports(
    paths: &[PathBuf; 2],
    [before, after]: [Option<&String>; 2],
) -> Result<[Option<CpuProfileCaptureReport>; 2]> {
    let verify = |side: usize, label, path: Option<&String>| {
        path.map(|path| {
            let profile = path::absolute(&paths[side])?;
            let report = path::absolute(path)?;
            verify_cpu_profile_report(&profile, &report, None)
                .with_context(|| format!("Verifying the {label} capture report {path}"))
        })
        .transpose()
    };
    Ok([verify(0, "Before", before)?, verify(1, "After", after)?])
}

pub(super) fn parse(
    verb: &str,
    args: impl Iterator<Item = String>,
    pane: Option<u64>,
) -> Result<Request> {
    let preview = verb == "preview-cpu-profile";
    let stop = verb == "stop-cpu-profile";
    let CaptureFlags { mut flags, .. } = read_capture_flags(verb, args, |flag| {
        flag == "--pane"
            || !preview && matches!(flag, "--connection-generation" | "--job-id")
            || !stop
                && (matches!(flag, "--target-pid" | "--tid" | "--settings-file")
                    || settings::SAMPLING_FLAGS.contains(&flag))
            || !preview
                && !stop
                && matches!(
                    flag,
                    "--process-start-ticks"
                        | "--thread-start-ticks"
                        | "--output-file"
                        | "--perf-data"
                        | "--report-file"
                )
    })?;
    let pane = capture_pane(&mut flags, pane)?;
    if stop {
        return Ok(Request::StopCpuProfile {
            pane,
            connection_generation: reviewed_generation(&mut flags, "preview-cpu-profile")?,
            job_id: flags.remove("--job-id").context("provide --job-id")?,
        });
    }
    let target_pid = flags
        .remove("--target-pid")
        .context("provide --target-pid from the remote Linux host")?
        .parse()
        .context("--target-pid requires a positive Linux PID")?;
    let (seconds, frequency, call_graph) = settings::process_sampling(&mut flags)?;
    let options = CpuProfileOptions {
        target_pid,
        target_tid: flags
            .remove("--tid")
            .map(|tid| tid.parse())
            .transpose()
            .context("--tid requires a positive Linux thread ID")?,
        thread_start_ticks: flags
            .remove("--thread-start-ticks")
            .map(|ticks| ticks.parse())
            .transpose()
            .context("--thread-start-ticks requires the Linux thread start time in ticks")?,
        seconds,
        frequency,
        call_graph,
    };
    if preview {
        return Ok(Request::PreviewCpuProfile {
            pane,
            options: options.validate()?,
        });
    }
    Ok(Request::CaptureCpuProfile {
        pane,
        options: options.validate_capture()?,
        connection_generation: reviewed_generation(&mut flags, "preview-cpu-profile")?,
        process_start_ticks: flags
            .remove("--process-start-ticks")
            .context("provide --process-start-ticks from preview-cpu-profile")?
            .parse()
            .context("--process-start-ticks requires the Linux process start time in ticks")?,
        job_id: flags.remove("--job-id"),
        output_file: path::absolute(
            flags
                .remove("--output-file")
                .context("provide --output-file for the folded CPU profile")?,
        )?,
        perf_data_file: flags
            .remove("--perf-data")
            .map(path::absolute)
            .transpose()?,
        report_file: flags
            .remove("--report-file")
            .map(path::absolute)
            .transpose()?,
    })
}

pub(super) fn parse_command(
    verb: &str,
    args: impl Iterator<Item = String>,
    pane: Option<u64>,
) -> Result<Request> {
    let preview = verb == "preview-cpu-command";
    let stop = verb == "stop-cpu-command";
    let CaptureFlags {
        mut flags,
        arguments,
    } = read_capture_flags(verb, args, |flag| {
        flag == "--pane"
            || !preview && matches!(flag, "--connection-generation" | "--job-id")
            || !preview
                && !stop
                && matches!(
                    flag,
                    "--review-id" | "--output-file" | "--perf-data" | "--report-file"
                )
            || !stop
                && (flag == "--settings-file"
                    || settings::COMMAND_FLAGS.contains(&flag)
                    || settings::SAMPLING_FLAGS.contains(&flag))
    })?;
    let pane = capture_pane(&mut flags, pane)?;
    if stop {
        let (connection_generation, job_id) = command_job(&mut flags)?;
        return Ok(Request::StopCpuCommand {
            pane,
            connection_generation,
            job_id,
        });
    }
    let options = settings::command_options(&mut flags, arguments)?;
    if preview {
        return Ok(Request::PreviewCpuCommand { pane, options });
    }
    let (connection_generation, job_id) = command_job(&mut flags)?;
    Ok(Request::CaptureCpuCommand {
        pane,
        options,
        connection_generation,
        job_id,
        review_id: flags
            .remove("--review-id")
            .context("provide --review-id from preview-cpu-command")?,
        output_file: path::absolute(
            flags
                .remove("--output-file")
                .context("provide --output-file for the folded CPU profile")?,
        )?,
        perf_data_file: flags
            .remove("--perf-data")
            .map(path::absolute)
            .transpose()?,
        report_file: flags
            .remove("--report-file")
            .map(path::absolute)
            .transpose()?,
    })
}

fn capture_pane(flags: &mut BTreeMap<String, String>, pane: Option<u64>) -> Result<u64> {
    let explicit = flags
        .remove("--pane")
        .map(|arg| arg.parse())
        .transpose()
        .context("--pane requires an integer")?;
    ensure!(
        pane.is_none() || explicit.is_none(),
        "specify --pane only once"
    );
    pane.or(explicit)
        .filter(|pane| *pane > 0)
        .context("provide a positive --pane ID")
}

fn sampling(flags: &mut BTreeMap<String, String>) -> Result<(u8, u8, CpuCallGraph)> {
    let seconds = flags
        .remove("--seconds")
        .map(|arg| arg.parse())
        .transpose()
        .context("--seconds requires an integer from 1 to 30")?
        .unwrap_or(CpuProfileOptions::DEFAULT_SECONDS);
    let frequency = flags
        .remove("--frequency")
        .map(|arg| arg.parse())
        .transpose()
        .context("--frequency requires an integer from 1 to 199")?
        .unwrap_or(CpuProfileOptions::DEFAULT_FREQUENCY);
    let call_graph = match flags.remove("--call-graph").as_deref() {
        None | Some("fp") => CpuCallGraph::Fp,
        Some("dwarf") => CpuCallGraph::Dwarf,
        Some(_) => bail!("--call-graph requires fp or dwarf"),
    };
    Ok((seconds, frequency, call_graph))
}

fn command_job(flags: &mut BTreeMap<String, String>) -> Result<(NonZeroU64, String)> {
    let generation = reviewed_generation(flags, "preview-cpu-command")?;
    let job = flags.remove("--job-id").context("provide --job-id")?;
    Ok((generation, job))
}

fn reviewed_generation(flags: &mut BTreeMap<String, String>, verb: &str) -> Result<NonZeroU64> {
    flags
        .remove("--connection-generation")
        .with_context(|| format!("provide --connection-generation from {verb}"))?
        .parse()
        .context("--connection-generation requires a positive integer")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(verb: &str, args: &[&str]) -> Result<Request> {
        parse(verb, args.iter().map(|arg| arg.to_string()), Some(7))
    }

    #[test]
    fn settings_leave_the_current_pid_and_review_binding_explicit() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cpu settings.json");
        CpuCaptureSettings::Process {
            seconds: 3,
            frequency: 71,
            call_graph: CpuCallGraph::Dwarf,
        }
        .save_settings(&path)
        .unwrap();
        let path = path.to_str().unwrap();
        let loaded = ["--settings-file", path, "--target-pid", "73"];
        let request = invoke("preview-cpu-profile", &loaded).unwrap();
        assert!(matches!(request, Request::PreviewCpuProfile { options, .. }
            if options.target_pid.get() == 73 && options.frequency == 71
                && matches!(options.call_graph, CpuCallGraph::Dwarf)));
        let worker = [loaded.as_slice(), &["--tid", "75"]].concat();
        assert!(matches!(invoke("preview-cpu-profile", &worker).unwrap(),
            Request::PreviewCpuProfile { options, .. }
            if options.target_tid.map(|tid| tid.get()) == Some(75) && options.frequency == 71));
        assert!(invoke("preview-cpu-profile", &loaded[..2]).is_err());
        let mixed = [&loaded[..], &["--seconds", "7"]].concat();
        assert!(invoke("preview-cpu-profile", &mixed).is_err());
        assert!(invoke("capture-cpu-profile", &loaded).is_err());
        let wrong_type = parse_command(
            "preview-cpu-command",
            loaded[..2].iter().map(|arg| arg.to_string()),
            Some(7),
        );
        let Err(error) = wrong_type else {
            panic!("expected a mode mismatch");
        };
        assert!(
            error
                .to_string()
                .contains("Choose command CPU capture settings")
        );
    }

    #[test]
    fn thread_capture_pins_both_start_times_and_keeps_the_connection_generation() {
        let preview = ["--tid", "75", "--target-pid", "73"];
        let request = invoke("preview-cpu-profile", &preview).unwrap();
        let json = serde_json::to_value(request).unwrap();
        assert_eq!(json["options"]["target_tid"], 75);
        assert_eq!(json["options"]["target_pid"], 73);
        assert!(json["options"].get("thread_start_ticks").is_none());

        let capture = [
            "--target-pid",
            "73",
            "--connection-generation",
            "9",
            "--process-start-ticks",
            "800",
            "--output-file",
            "thread.folded",
        ];
        let thread = ["--tid", "75", "--thread-start-ticks", "885"];
        let args = [capture.as_slice(), &thread].concat();
        let json = serde_json::to_value(invoke("capture-cpu-profile", &args).unwrap()).unwrap();
        assert_eq!(json["connection_generation"], 9);
        assert_eq!(json["process_start_ticks"], 800);
        assert_eq!(json["options"]["target_pid"], 73);
        assert_eq!(json["options"]["target_tid"], 75);
        assert_eq!(json["options"]["thread_start_ticks"], 885);

        for invalid in [
            &thread[..2],
            &thread[2..],
            &["--tid", "75", "--thread-start-ticks", "-1"],
            &["--tid", "75", "--thread-start-ticks", "1.5"],
        ] {
            let args = [capture.as_slice(), invalid].concat();
            assert!(invoke("capture-cpu-profile", &args).is_err(), "{invalid:?}");
        }
        assert!(invoke("preview-cpu-profile", &thread[..2]).is_err());
        assert!(invoke("preview-cpu-profile", &args).is_err());
    }

    #[test]
    fn thread_flags_are_limited_to_running_process_profiles() {
        let pid = ["--target-pid", "73"];
        for invalid in [
            &["--tid", "0"][..],
            &["--tid", "2147483648"],
            &["--tid", "75", "--tid", "76"],
            &["--tid", "75", "--thread-start-ticks", "885"],
        ] {
            let args = [pid.as_slice(), invalid].concat();
            assert!(invoke("preview-cpu-profile", &args).is_err(), "{invalid:?}");
        }
        let stop = ["--connection-generation", "9", "--job-id", "job"];
        for flag in ["--tid", "--thread-start-ticks"] {
            assert!(
                invoke(
                    "stop-cpu-profile",
                    &[stop.as_slice(), &[flag, "75"]].concat()
                )
                .is_err()
            );
            let args = ["--program", "worker", flag, "75"];
            assert!(
                parse_command(
                    "preview-cpu-command",
                    args.into_iter().map(String::from),
                    Some(7)
                )
                .is_err()
            );
        }
    }

    #[test]
    fn command_capture_and_stop_require_their_binding_fields() {
        let parse = |verb, args: &[&str]| {
            parse_command(verb, args.iter().map(|arg| arg.to_string()), Some(7))
        };
        let error = |result: Result<Request>, expected: &str| {
            let Err(error) = result else {
                panic!("expected an invalid command request");
            };
            assert!(error.to_string().contains(expected), "{error:#}");
        };
        error(
            parse(
                "preview-cpu-command",
                &["--program", "worker", "--job-id", "unneeded"],
            ),
            "Unsupported option --job-id",
        );
        error(
            parse(
                "preview-cpu-command",
                &["--program", "worker", "--directory", "relative"],
            ),
            "absolute Linux path",
        );
        error(
            parse("capture-cpu-command", &["--program", "worker"]),
            "provide --connection-generation",
        );
        error(
            parse(
                "capture-cpu-command",
                &[
                    "--program",
                    "worker",
                    "--connection-generation",
                    "2",
                    "--job-id",
                    "job",
                    "--output-file",
                    "cpu.folded",
                ],
            ),
            "provide --review-id",
        );
        error(
            parse("stop-cpu-command", &["--connection-generation", "2"]),
            "provide --job-id",
        );
    }

    #[test]
    fn optional_capture_artifact_paths_are_absolute() {
        let args = [
            "--target-pid",
            "54",
            "--connection-generation",
            "9",
            "--process-start-ticks",
            "800",
            "--output-file",
            "stacks.folded",
        ];
        let original = invoke("capture-cpu-profile", &args).unwrap();
        let json = serde_json::to_value(original).unwrap();
        assert!(json.get("job_id").is_none());
        assert!(json.get("perf_data_file").is_none());
        assert!(json.get("report_file").is_none());
        let artifacts = [
            args.as_slice(),
            &[
                "--perf-data",
                "raw.perf.data",
                "--report-file",
                "capture report.json",
            ],
        ]
        .concat();
        assert!(matches!(invoke("capture-cpu-profile", &artifacts).unwrap(),
            Request::CaptureCpuProfile { perf_data_file: Some(raw), report_file: Some(report), .. }
                if raw.is_absolute() && report.is_absolute()));
        assert!(
            invoke(
                "preview-cpu-profile",
                &["--target-pid", "54", "--perf-data", "raw.perf.data"]
            )
            .is_err()
        );
    }

    #[test]
    fn stopping_a_pid_capture_requires_a_job_and_reviewed_connection() {
        let flags = ["--connection-generation", "9", "--job-id", "job"];
        let request = invoke("stop-cpu-profile", &flags).unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "stop-cpu-profile",
                "pane": 7,
                "connection_generation": 9,
                "job_id": "job",
            })
        );
        assert!(invoke("stop-cpu-profile", &flags[..2]).is_err());
        assert!(invoke("stop-cpu-profile", &flags[2..]).is_err());
        let with_target = [flags.as_slice(), &["--target-pid", "54"]].concat();
        assert!(invoke("stop-cpu-profile", &with_target).is_err());
    }

    #[test]
    fn reviews_only_supported_settings() {
        let request = invoke(
            "preview-cpu-profile",
            &["--target-pid", "54", "--call-graph", "dwarf"],
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(request).unwrap(),
            serde_json::json!({
                "verb": "preview-cpu-profile",
                "pane": 7,
                "options": {"target_pid": 54, "seconds": 10, "frequency": 99, "call_graph": "dwarf"}
            })
        );
        for (flag, value) in [
            ("--target-pid", "2147483648"),
            ("--target-pid", "0"),
            ("--seconds", "31"),
            ("--frequency", "200"),
            ("--output-file", "stacks.folded"),
        ] {
            let mut args = vec![flag, value];
            if flag != "--target-pid" {
                args.extend(["--target-pid", "54"]);
            }
            assert!(
                invoke("preview-cpu-profile", &args).is_err(),
                "{flag} {value}"
            );
        }
    }

    #[test]
    fn capture_requires_reviewed_identity_and_absolute_destination() {
        let args = [
            "--target-pid",
            "54",
            "--connection-generation",
            "9",
            "--process-start-ticks",
            "800",
            "--output-file",
            "stacks.folded",
        ];
        assert!(matches!(
            invoke("capture-cpu-profile", &args).unwrap(),
            Request::CaptureCpuProfile { pane: 7, process_start_ticks: 800, output_file, .. }
                if output_file.is_absolute()
        ));
        assert!(invoke("capture-cpu-profile", &args[..6]).is_err());
        assert!(invoke("capture-cpu-profile", &[&args[..4], &args[6..]].concat()).is_err());
        assert!(invoke("capture-cpu-profile", &[&args[..2], &args[4..]].concat()).is_err());
    }
}
