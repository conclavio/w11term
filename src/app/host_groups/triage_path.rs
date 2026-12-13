use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

pub(super) fn output_directory(parent: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        parent.is_absolute(),
        "Choose a parent folder for Linux triage"
    );
    w11term::sftp::validate_download_name(name).context("Enter a valid Windows folder name")?;
    Ok(parent.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_one_valid_component_to_an_absolute_parent() {
        let local = Path::new(r"C:\fleet reviews");
        let share = Path::new(r"\\ops\incident reports");
        let name = "Linux triage · Zürich";
        assert_eq!(
            output_directory(local, name).unwrap(),
            Path::new(r"C:\fleet reviews\Linux triage · Zürich")
        );
        assert_eq!(
            output_directory(share, "linux-triage").unwrap(),
            Path::new(r"\\ops\incident reports\linux-triage")
        );
        for relative in ["", "reports", r"C:reports", r"\reports"] {
            assert!(
                output_directory(Path::new(relative), name).is_err(),
                "{relative:?}"
            );
        }
    }

    #[test]
    fn rejects_windows_aliases_paths_and_oversized_components() {
        let parent = Path::new(r"C:\fleet reviews");
        for name in [
            "",
            ".",
            "..",
            "trace.",
            "trace ",
            r"reports\trace",
            "reports/trace",
            r"C:\trace",
            r"\\ops\share",
            "trace:report",
            "trace\0report",
            "trace\nreport",
            "CON",
            "nul.json",
            "COM1 .json",
            "lpt¹.txt",
            "CONOUT$",
        ] {
            assert!(output_directory(parent, name).is_err(), "{name:?}");
        }
        assert!(output_directory(parent, &"😀".repeat(127)).is_ok());
        assert!(output_directory(parent, &"😀".repeat(128)).is_err());
    }
}
