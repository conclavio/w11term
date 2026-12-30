//! Compare bounded local text without contacting a w11term instance.
use super::offline;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{
    io::Write,
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    diagnostic_text::approval_text_preview,
    sftp::{
        ComparisonArchive, TextComparison, TransferCancel, comparison_lines, local_preview_text,
    },
};

pub(super) const COMPARE_VERB: &str = "compare-text-files";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-text-files BEFORE AFTER [--ignore-line-endings] [--ignore-timestamps] [--require-match] [--save-comparison PATH]\n",
    "Compare two local UTF-8 files up to 256 KiB each. With --require-match a difference exits 2."
);
pub(super) const CHECK_VERB: &str = "check-file-comparison";
pub(super) const CHECK_HELP: &str = concat!(
    "w11term-cli check-file-comparison PATH [--ignore-line-endings] [--ignore-timestamps] [--output-only] [--require-match] [--max-duration-increase-ms N]\n",
    "A command duration limit implies --require-match. Missing timing exits 1. Exceeding the limit exits 2.\n",
    "Recheck saved text and any recorded command exit codes. Use --output-only to ignore exit codes. With --require-match a difference exits 2."
);

#[derive(Default)]
struct Options {
    comparison: TextComparison,
    require_match: bool,
    max_duration_increase_ms: Option<u64>,
    output_only: bool,
    save: Option<PathBuf>,
}

fn file_path(value: &str) -> Result<PathBuf> {
    if value.is_empty() || value.starts_with("--") {
        bail!("Expected a file path")
    }
    Ok(path::absolute(value)?)
}

fn options(args: &[String], allow_save: bool) -> Result<Options> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--ignore-line-endings" if !options.comparison.ignore_line_endings => {
                options.comparison.ignore_line_endings = true
            }
            "--ignore-timestamps" if !options.comparison.ignore_timestamps => {
                options.comparison.ignore_timestamps = true
            }
            "--require-match" if !options.require_match => options.require_match = true,
            "--max-duration-increase-ms"
                if !allow_save && options.max_duration_increase_ms.is_none() =>
            {
                let value = args
                    .next()
                    .context("--max-duration-increase-ms requires a value")?;
                options.max_duration_increase_ms =
                    Some(super::compare_command_output::duration_limit(value)?);
            }
            "--output-only" if !allow_save && !options.output_only => options.output_only = true,
            "--save-comparison" if allow_save && options.save.is_none() => {
                options.save = Some(file_path(
                    args.next().context("--save-comparison requires a path")?,
                )?)
            }
            _ => bail!("Unexpected or duplicate option {arg}"),
        }
    }
    Ok(options)
}

fn snapshot(path: &Path, side: &str) -> Result<(String, String)> {
    let name = path
        .file_name()
        .context("Expected a file name")?
        .to_string_lossy();
    let label = format!("{side} · {}", approval_text_preview(&name, 120));
    let text = local_preview_text(path, &TransferCancel::default())
        .with_context(|| format!("Reading the {side} file"))?;
    Ok((label, text))
}

pub(super) fn compare(args: &[String], out: &mut dyn Write) -> Result<ExitCode> {
    let [before, after, flags @ ..] = args else {
        bail!("Supply the before and after files")
    };
    let options = options(flags, true)?;
    let before = file_path(before)?;
    let after = file_path(after)?;
    let pair = ComparisonArchive::new(snapshot(&before, "Before")?, snapshot(&after, "After")?)?;
    report(pair, options, out)
}

pub(super) fn check(args: &[String], out: &mut dyn Write) -> Result<ExitCode> {
    let (archive, flags) = args.split_first().context("Supply the saved comparison")?;
    let options = options(flags, false)?;
    let pair = ComparisonArchive::open(&file_path(archive)?)?;
    report(pair, options, out)
}

fn report(pair: ComparisonArchive, options: Options, out: &mut dyn Write) -> Result<ExitCode> {
    let before = pair.before().1;
    let after = pair.after().1;
    let difference = options.comparison.first_difference(before, after);
    let codes = pair.command_exit_codes();
    let same_exit = codes.map(|[left, right]| left == right);
    let compare_codes = codes.is_some() && !options.output_only;
    let matches = difference.is_none() && (!compare_codes || same_exit == Some(true));
    let counts = |text: &str| json!({"bytes":text.len(), "lines":comparison_lines(text).count()});
    let mut result = json!({
        "kind": if pair.is_pane_text() {"pane"} else {"file"},
        "matches": matches, "first_difference": difference,
        "output_matches": difference.is_none(), "exit_codes_match": same_exit,
        "exit_codes_compared": compare_codes,
        "ignore_line_endings": options.comparison.ignore_line_endings,
        "ignore_timestamps": options.comparison.ignore_timestamps,
        "exact_output_matches": before == after,
        "before": counts(before), "after": counts(after),
    });
    if let Some([left, right]) = codes {
        result["before"]["exit_code"] = json!(left);
        result["after"]["exit_code"] = json!(right);
    }
    let times = pair.command_durations_ms().unwrap_or([None; 2]);
    if codes.is_some()
        || pair.command_durations_ms().is_some()
        || options.max_duration_increase_ms.is_some()
    {
        result["before"]["duration_ms"] = json!(times[0]);
        result["after"]["duration_ms"] = json!(times[1]);
        result["duration_delta_ms"] = json!(w11term::command_timing::delta_ms(times));
    }
    if let Some(path) = options.save {
        pair.save_new(&path)?;
        result["saved_comparison"] = json!(path);
    }
    let exit = if let Some(maximum) = options.max_duration_increase_ms {
        w11term::command_timing::apply_limit(&mut result, times, maximum);
        super::compare_command_output::timed_exit(&result)
    } else if options.require_match && !matches {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    };
    offline::write_reply(out, result)?;
    Ok(exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_each_option_before_opening_inputs() {
        for flags in [
            &["--ignore-line-endings", "--ignore-line-endings"][..],
            &["--ignore-timestamps", "--ignore-timestamps"],
            &["--require-match", "--require-match"],
            &["--output-only"],
            &["--save-comparison"],
            &["--save-comparison", "--require-match"],
            &["--save-comparison", "one", "--save-comparison", "two"],
            &["--pid", "5"],
            &["extra.txt"],
        ] {
            let flags = flags.iter().map(|v| v.to_string()).collect::<Vec<_>>();
            assert!(options(&flags, true).is_err());
        }
        assert!(options(&["--save-comparison".into(), "two".into()], false).is_err());
        assert!(options(&["--output-only".into(), "--output-only".into()], false).is_err());
    }
}
