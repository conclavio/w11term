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
            let cwd = file_drawer::shell_directory(frame.reported_directory.as_deref(), &ssh.host);
            let Some((directory, name)) = keyboard_hints::reveal_path(&path, cwd.as_deref()) else {
                return Target::None;
            };
            let Some((row, span)) = spans.first() else {
                return Target::None;
            };
            let click = Click::Sftp {
                pane: tab.session.pane_id,
                generation: frame.connection_generation,
                start: Point {
                    row: *row,
                    col: span.start,
                },
                directory,
                name,
                position,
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
