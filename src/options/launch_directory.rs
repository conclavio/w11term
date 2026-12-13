//! Folder overrides apply to a freshly resolved launch, never to the catalog.
use super::{Profiles, Source};
use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

/// Resolve relative Windows paths at the caller, before crossing a process
/// boundary. POSIX paths must survive unchanged for the SSH and WSL launchers.
pub fn resolve_launch_directory(directory: String) -> Result<String> {
    validate(&directory)?;
    let path = Path::new(&directory);
    if directory.starts_with('/') || path.is_absolute() {
        return Ok(directory);
    }
    ensure!(
        !path.has_root()
            && !matches!(
                path.components().next(),
                Some(std::path::Component::Prefix(_))
            ),
        "Use a fully qualified or relative Windows directory"
    );
    std::path::absolute(path)?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("The launch directory is not valid Unicode"))
}

fn validate(directory: &str) -> Result<()> {
    ensure!(
        !directory.is_empty() && !directory.chars().any(char::is_control),
        "Expected a nonempty --directory without control characters"
    );
    Ok(())
}

impl Profiles {
    pub fn launch_source(&self, profile: &str, directory: Option<String>) -> Result<Source> {
        let source = self
            .source(profile)
            .with_context(|| format!("unknown profile {profile}"))?;
        match directory {
            Some(path) => source.with_launch_directory(path),
            None => Ok(source),
        }
    }
}

impl Source {
    pub fn with_launch_directory(mut self, directory: String) -> Result<Self> {
        validate(&directory)?;
        match &mut self {
            Self::Ssh(ssh) => {
                ssh.remote_starting_directory = directory;
                ssh.profile_startup().context("Invalid SSH --directory")?;
            }
            Self::Local(shell) if shell.wsl_distribution().is_some() => {
                ensure!(
                    directory.starts_with('/'),
                    "Expected an absolute Linux directory for WSL"
                );
                *shell = shell
                    .wsl_in_directory(directory)
                    .context("Choose a named interactive WSL shell")?;
            }
            Self::Local(shell) => {
                ensure!(
                    !shell
                        .executable
                        .file_stem()
                        .is_some_and(|name| name.eq_ignore_ascii_case("wsl")),
                    "Use a named interactive WSL shell for --directory"
                );
                ensure!(
                    Path::new(&directory).is_absolute(),
                    "Expected an absolute Windows directory"
                );
                shell.cwd = Some(directory.into());
                shell.check_launch_paths()?;
            }
            _ => bail!("--directory requires a local shell or an SSH connection"),
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::Options;

    fn parse(args: &[&str]) -> Result<Options> {
        let dir = tempfile::tempdir()?;
        let catalog = dir.path().join("profiles.json");
        std::fs::write(&catalog, serde_json::json!({
            "profiles": {
                "Remote":{"host":"example.test","user":"dev","auth":"none","remote_starting_directory":"/original"},
                "Windows PowerShell":{"host":"other.test","user":"dev","auth":"none"},
                "Linux":{"backend":"local","executable":"wsl.exe","args":["-d","Ubuntu","--cd","/old","-u","dev"]},
                "Task":{"backend":"local","executable":"wsl.exe","args":["-d","Ubuntu","--","make"]},
                "Desk":{"backend":"local","executable":"pwsh.exe","args":["-NoLogo"],"cwd":"."},
                "Keep":{"host":"example.test","user":"dev","auth":"none","durable":true}
            },
            "startup_profile":"Remote",
            "startup_workspace":{"legacy":"Original desk"}
        }).to_string())?;
        Options::parse_from(
            ["--profiles", catalog.to_str().unwrap()]
                .into_iter()
                .chain(args.iter().copied())
                .map(str::to_owned),
        )?
        .context("missing launch")
    }

    #[test]
    fn folder_only_uses_system_powershell_and_skips_saved_startup() {
        let opts = parse(&["--directory", ".", "--tab", "Remote"]).unwrap();
        let Source::Local(local) = opts.source else {
            panic!("expected Windows PowerShell")
        };
        assert!(local.executable.is_absolute() && local.executable.ends_with("powershell.exe"));
        assert_eq!(local.cwd.unwrap(), std::env::current_dir().unwrap());
        assert_eq!(opts.extra_profiles, ["Remote"]);
        assert!(opts.initial_profile.is_none() && opts.startup_workspace.is_none());
    }

    #[test]
    fn a_directory_overrides_only_the_requested_shell() {
        let opts = parse(&["--profile", "Desk", "--directory", "."]).unwrap();
        assert_eq!(opts.initial_profile.as_deref(), Some("Desk"));
        let Source::Local(local) = opts.source else {
            panic!("expected a local profile")
        };
        assert_eq!(local.args, ["-NoLogo"]);
        assert_eq!(local.cwd.unwrap(), std::env::current_dir().unwrap());
        let path = "/srv/Team's 雪; $(echo hi) ";
        let opts = parse(&["--directory", path, "--profile", "Linux"]).unwrap();
        let Source::Local(wsl) = opts.source else {
            panic!("expected WSL")
        };
        assert_eq!(wsl.args, ["-d", "Ubuntu", "--cd", path, "-u", "dev"]);
        for args in [
            ["--profile", "Remote", "--directory", path],
            ["ssh", "dev@example.test", "--directory", path],
        ] {
            let Source::Ssh(ssh) = parse(&args).unwrap().source else {
                panic!("expected SSH")
            };
            let startup = ssh.profile_startup().unwrap().unwrap();
            assert_eq!(startup.directory, path);
            assert!(startup.command.is_empty());
        }
    }

    #[test]
    fn a_directory_cannot_silently_change_the_launch_target() {
        for extra in [
            &["--demo"][..],
            &["--replay", "example.vt"],
            &["--workspace", "dev"],
            &["--benchmark"],
            &["--list-profiles"],
            &["--open-packet-excerpts", "."],
            &["--directory", "."],
            &["--profile", "Task"],
            &["--profile", "Keep"],
            &["--profile", "Desk"],
            &["ssh", "test@host", "--profile", "Remote"],
        ] {
            let mut args = vec!["--directory", "/linux"];
            args.extend_from_slice(extra);
            assert!(parse(&args).is_err(), "{args:?}");
        }
        for path in ["relative", "C:\\src", "", "/bad\npath"] {
            for name in ["Remote", "Linux"] {
                assert!(
                    parse(&["--profile", name, "--directory", path]).is_err(),
                    "{path:?}"
                );
            }
        }
        assert!(parse(&["--directory"]).is_err());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file.txt");
        std::fs::write(&file, "content").unwrap();
        assert!(parse(&["--directory", file.to_str().unwrap()]).is_err());
    }
}
