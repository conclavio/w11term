//! Treat a process argument as a hint. Resolve the literal
//! spelling locally and let the user request just the containing SFTP listing.
use super::printable;

pub(super) const LABEL: &str = "Show path in SSH Files";

pub(super) struct Destination {
    pub(super) directory: String,
    pub(super) name: Option<String>,
}

fn option_value(value: &str) -> Option<&str> {
    if !value.starts_with('-') {
        return Some(value);
    }
    let (option, path) = value.split_once('=')?;
    let name = option
        .strip_prefix("--")
        .or_else(|| option.strip_prefix('-'))?;
    (name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')))
    .then_some(path)
}

pub(super) fn destination(raw: &[u8], cwd: Option<&str>) -> Option<Destination> {
    let value = option_value(printable(raw)?)?;
    if value.is_empty() || value.len() > 4096 || value.contains('\\') {
        return None;
    }
    let absolute = if value.starts_with('/') {
        value.to_owned()
    } else {
        let base = cwd?;
        if !base.starts_with('/')
            || base.len() > 4096
            || value.starts_with(['~', '$', '-'])
            || value.contains([':', '='])
        {
            return None;
        }
        let relative = value.strip_prefix("./").unwrap_or(value);
        if !value.contains('/')
            && !value.rsplit_once('.').is_some_and(|(_, ext)| {
                ext.starts_with(|c: char| c.is_alphabetic())
                    && ext
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            })
        {
            return None;
        }
        format!("{}/{}", base.trim_end_matches('/'), relative)
    };
    if absolute.len() > 4096 || absolute.contains('\\') || printable(absolute.as_bytes()).is_none()
    {
        return None;
    }
    let path = w11term::profiles::bookmark_directory(&absolute)?;
    if value.ends_with('/') {
        return Some(Destination {
            directory: path.to_owned(),
            name: None,
        });
    }
    let (parent, name) = path.rsplit_once('/')?;
    Some(Destination {
        directory: if parent.is_empty() {
            "/".into()
        } else {
            parent.to_owned()
        },
        name: Some(name.to_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_paths_use_a_verified_directory_only_when_relative() {
        for (arg, cwd, directory, name) in [
            ("--config=/etc/game.ini", None, "/etc", Some("game.ini")),
            ("/settings", None, "/", Some("settings")),
            (
                "-c=run.toml",
                Some("/srv/app"),
                "/srv/app",
                Some("run.toml"),
            ),
            ("./script", Some("/"), "/", Some("script")),
            ("logs/", Some("/srv"), "/srv/logs", None),
            (
                "src/it's $literal [a].rs",
                Some("/tree"),
                "/tree/src",
                Some("it's $literal [a].rs"),
            ),
            ("/", None, "/", None),
        ] {
            let target = destination(arg.as_bytes(), cwd).unwrap();
            assert_eq!(target.directory, directory);
            assert_eq!(target.name.as_deref(), name);
        }
        assert!(destination(b"script.py", None).is_none());
    }

    #[test]
    fn ignore_options_non_paths_controls_and_ambiguous_components() {
        for arg in [
            "",
            "worker",
            "-u",
            "--flag",
            "--=/etc/passwd",
            "--token=abc",
            "https://host/file",
            "foo=dir/path",
            "127.0.0.1",
            "$HOME/script",
            "~/log",
            "a/../log",
            "/x/./a",
            "//x",
            "/etc//a",
            "/a\nb",
            "/a\u{202e}b",
            r"C:\logs",
        ] {
            assert!(
                destination(arg.as_bytes(), Some("/srv")).is_none(),
                "{arg:?}"
            );
        }
        assert!(destination(b"logs/file", Some("/srv/\u{202e}")).is_none());
        assert!(destination(b"/x/\xff", None).is_none());
        assert!(destination("/abc".repeat(2000).as_bytes(), None).is_none());
    }
}
