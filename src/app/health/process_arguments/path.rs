//! Treat a process argument as a hint. Resolve the literal
//! spelling locally. Only an explicit document action requests file contents.
use super::{Connection, FileAction, printable};
use crate::app::file_drawer::DocumentView;

pub(super) const LABEL: &str = "Show path in SSH Files";
pub(super) const DRAFT: &str = "Add path to command draft";
pub(super) const PREVIEW: &str = "Preview file";
pub(super) const LOG: &str = "Open as log";

pub enum Action {
    Reveal,
    Preview,
    Log,
}

pub(super) struct Destination {
    pub(super) directory: String,
    pub(super) name: Option<String>,
}

impl Destination {
    pub(super) fn request(
        self,
        Connection { pane, generation }: Connection,
        action: Action,
    ) -> Option<FileAction> {
        let Self { directory, name } = self;
        let view = match action {
            Action::Reveal => return Some(FileAction::Reveal(pane, generation, directory, name)),
            Action::Preview => DocumentView::File,
            Action::Log => DocumentView::Log,
        };
        let name = name?;
        let kind = view.preview(&name, None);
        Some(FileAction::RevealPreview(
            pane, generation, directory, name, kind,
        ))
    }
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

fn absolute_path(raw: &[u8], cwd: Option<&str>) -> Option<String> {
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
    w11term::profiles::bookmark_directory(&absolute)?;
    Some(absolute)
}

pub(super) fn draft_argument(raw: &[u8], cwd: Option<&str>) -> Option<String> {
    let absolute = absolute_path(raw, cwd)?;
    Some(w11term::ssh::posix_shell_path(&absolute).ok()?.into_owned())
}

pub(super) fn destination(raw: &[u8], cwd: Option<&str>) -> Option<Destination> {
    let mut path = absolute_path(raw, cwd)?;
    if path.ends_with('/') {
        if path != "/" {
            path.pop();
        }
        return Some(Destination {
            directory: path,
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
    use crate::app::file_drawer::{LogStart, PreviewKind};

    #[test]
    fn draft_argument_is_one_absolute_path_without_the_process_option() {
        for (arg, cwd, expected) in [
            (
                "--config=./it's $file.toml",
                Some("/srv/app dir"),
                "/srv/app dir/it's $file.toml",
            ),
            ("-c=out/logs/", Some("/"), "/out/logs/"),
            ("--file=/tmp/a=b", None, "/tmp/a=b"),
            ("/", None, "/"),
            ("./-dash;echo", Some("/srv"), "/srv/-dash;echo"),
        ] {
            let word = draft_argument(arg.as_bytes(), cwd).unwrap();
            assert_eq!(shlex::split(&word).unwrap(), [expected]);
        }
        assert!(draft_argument(b"--config=./local.ini", None).is_none());
        assert!(draft_argument(b"--log=../outside", Some("/srv")).is_none());
        assert!(draft_argument(b"bad\nnew.sh", Some("/srv")).is_none());
    }

    #[test]
    fn document_requests_require_a_name_and_keep_the_login_and_literal_path() {
        let source = Connection {
            pane: 4,
            generation: 8,
        };
        let request = |arg: &str, action| {
            destination(arg.as_bytes(), Some("/srv/app"))
                .unwrap()
                .request(source, action)
        };
        assert!(matches!(request("--config=./a b.ini", Action::Preview),
            Some(FileAction::RevealPreview(4, 8, dir, name, PreviewKind::Text(None)))
                if dir == "/srv/app" && name == "a b.ini"));
        assert!(matches!(
            request("/srv/chart.png", Action::Preview),
            Some(FileAction::RevealPreview(4, 8, _, _, PreviewKind::Image))
        ));
        assert!(matches!(request("--log=/var/log/error", Action::Log),
            Some(FileAction::RevealPreview(4, 8, dir, name, PreviewKind::Log(LogStart::Page(None))))
                if dir == "/var/log" && name == "error"));
        assert!(request("logs/", Action::Preview).is_none());
        assert!(request("/", Action::Log).is_none());
        assert!(matches!(request("logs/", Action::Reveal),
            Some(FileAction::Reveal(4, 8, dir, None)) if dir == "/srv/app/logs"));
    }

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
