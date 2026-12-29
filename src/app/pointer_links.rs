//! A path from an SSH grid only opens through that pane's SFTP session.
use super::*;
use w11term::{
    hints::SourcePosition,
    interaction::{LinkSpans, PointerTarget, pointer_target},
    terminal::Snapshot,
};

// Resolve on both press and release. A repaint may change the filename,
// source coordinates, reported directory or authenticated connection.
#[derive(PartialEq, Eq)]
pub(super) enum Click {
    Url(String),
    Command {
        pane: u64,
        row: isize,
        link: w11term::events::CommandLink,
    },
    Sftp {
        pane: u64,
        generation: u64,
        start: Point,
        directory: String,
        name: Option<String>,
        position: Option<SourcePosition>,
    },
}

impl Click {
    fn sftp(
        pane: u64,
        frame: &Snapshot,
        host: &str,
        path: &str,
        position: Option<SourcePosition>,
        spans: &[(isize, std::ops::Range<usize>)],
    ) -> Option<Self> {
        // Use the beginning even when the click is on the wrapped suffix.
        let (row, span) = spans.first()?;
        let start = Point {
            row: *row,
            col: span.start,
        };
        let cwd = keyboard_hints::ssh_path_directory(frame, host, start);
        let (directory, name) = keyboard_hints::reveal_path(path, cwd.as_deref())?;
        Some(Self::Sftp {
            pane,
            generation: frame.connection_generation,
            start,
            directory,
            name,
            position,
        })
    }

    pub(super) fn command(
        pane: u64,
        frame: &Snapshot,
        hit: &crate::renderer::CellHit,
    ) -> Option<Self> {
        if !hit.inside || frame.mouse_grabbed {
            return None;
        }
        let row = hit.point(frame).row;
        Some(Self::Command {
            pane,
            row,
            link: frame.command_on_row(row)?,
        })
    }

    pub(super) fn open(self, app: &mut TerminalApp, context: &ComponentContext<TerminalApp>) {
        match self {
            Self::Url(uri) => TerminalApp::open_terminal_link(&uri),
            Self::Command { pane, link, .. } => {
                if app.can_open_window_dialog()
                    && app.tabs.active_id() == app.tab_for_pane(pane)
                    && !app.has_pending_history_save(pane)
                {
                    app.open_command_history(pane, Some(link), context);
                }
            }
            Self::Sftp {
                pane,
                generation,
                directory,
                name,
                position,
                ..
            } => {
                if !app.can_open_window_dialog() || app.tabs.active_id() != app.tab_for_pane(pane) {
                    return;
                }
                let request = match (name, position) {
                    (Some(name), Some(number)) => {
                        let kind = file_drawer::DocumentView::File.preview(&name, Some(number));
                        FileAction::RevealPreview(pane, generation, directory, name, kind)
                    }
                    (name, _) => FileAction::Reveal(pane, generation, directory, name),
                };
                app.file_action(request, context);
            }
        }
    }
}

pub(super) enum Target {
    None,
    Url(Link),
    File(Click, LinkSpans),
}

impl Target {
    pub(super) fn url(&self) -> Option<&Link> {
        if let Self::Url(link) = self {
            Some(link)
        } else {
            None
        }
    }

    pub(super) fn into_parts(self) -> (Option<Click>, Option<LinkSpans>) {
        match self {
            Self::None => (None, None),
            Self::Url(link) => (Some(Click::Url(link.uri)), Some(link.spans)),
            Self::File(click, spans) => (Some(click), Some(spans)),
        }
    }
}

pub(super) fn target(
    tab: &LiveTab,
    frame: &Snapshot,
    hit: &crate::renderer::CellHit,
    point: Point,
    detect: bool,
    modifiers: KeyModifiers,
) -> Target {
    // Leave mouse reporting to the remote application. Preserve Ctrl+Shift
    // selection and avoid trying to resolve a path on ordinary pointer moves.
    let paths = hit.inside
        && !frame.mouse_grabbed
        && (modifiers == KeyModifiers::CTRL
            || matches!(tab.clicked_link, Some(Click::Sftp { .. })))
        && matches!(tab.source, Source::Ssh(_));
    match pointer_target(frame, point, detect, paths) {
        Some(PointerTarget::Url(link)) => Target::Url(link),
        Some(PointerTarget::Path {
            path,
            position,
            spans,
        }) => {
            let Source::Ssh(ssh) = &tab.source else {
                return Target::None;
            };
            if frame.prompt.is_some()
                || !tab.files.can_reveal_path()
                || tab.session.ssh_connection_generation() != Some(frame.connection_generation)
                || tab.browsing_sessions()
            {
                return Target::None;
            }
            let Some(click) = Click::sftp(
                tab.session.pane_id,
                frame,
                &ssh.host,
                &path,
                position,
                &spans,
            ) else {
                return Target::None;
            };
            Target::File(click, spans)
        }
        None => Target::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_click_on_a_wrapped_line_number_uses_the_build_directory_and_connection() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(
            TerminalSize {
                cols: 8,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes(concat!(
            "before\r\nbefore\r\n\x1b]7;file://build/old\x07\x1b]133;C\x07",
            "src/界.rs:12:3\x1b]133;D;1\x07\r\n\x1b]7;file://build/new\x07",
            "after\r\nafter\r\n",
        ));
        let mut frame = Snapshot::capture(&term, None, 1, 2, String::new(), 0);
        frame.connection_generation = 4;
        let row = frame.first_stable_row;
        assert!(row > 0);
        let Some(PointerTarget::Path {
            path,
            position,
            spans,
        }) = pointer_target(
            &frame,
            Point {
                row: row + 1,
                col: 3,
            },
            true,
            true,
        )
        else {
            panic!("missing wrapped diagnostic");
        };
        let click =
            |frame: &Snapshot, host: &str| Click::sftp(7, frame, host, &path, position, &spans);
        let press = click(&frame, "build").unwrap();
        assert!(matches!(
            &press,
            Click::Sftp { generation: 4, start, directory, name: Some(file), position: Some(number), .. }
                if *start == (Point { row, col: 0 }) && directory == "/old/src"
                    && file == "界.rs" && number.to_string() == "12:3"
        ));
        assert!(click(&frame, "other").is_none());
        frame.connection_generation += 1;
        assert!(click(&frame, "build").unwrap() != press);
    }

    #[test]
    fn middle_click_requires_the_same_pane_connection_and_output_row() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(b"\x1b]133;C\x07one\r\ntwo\x1b]133;D;0\x07");
        let mut frame = Snapshot::capture(&term, None, 0, 0, String::new(), 0);
        let mut hit = crate::renderer::CellHit {
            col: 0,
            row: 0,
            inside: true,
        };
        let press = Click::command(7, &frame, &hit).unwrap();
        hit.col = 1;
        assert!(Click::command(7, &frame, &hit).as_ref() == Some(&press));
        assert!(Click::command(8, &frame, &hit).as_ref() != Some(&press));
        hit.row = 1;
        assert!(Click::command(7, &frame, &hit).unwrap() != press);
        hit.row = 0;
        hit.inside = false;
        assert!(Click::command(7, &frame, &hit).is_none());
        hit.inside = true;
        frame.mouse_grabbed = true;
        assert!(Click::command(7, &frame, &hit).is_none());
        frame.mouse_grabbed = false;
        frame.connection_generation += 1;
        assert!(Click::command(7, &frame, &hit).unwrap() != press);
    }
}
