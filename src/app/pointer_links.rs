//! File clicks use the same backend and directory rules as keyboard hints.
use super::*;
use keyboard_hints::Reveal;
use w11term::{
    copy_mode::ScreenId,
    hints::SourcePosition,
    interaction::{LinkSpans, PointerTarget, logical_rows, pointer_target},
    terminal::Snapshot,
};

// This is a display hint only. Opening a link still requires identical press
// and release targets, including the complete path and query.
pub(super) struct Hover {
    pub(super) spans: LinkSpans,
    web: Option<WebPreview>,
}

struct WebPreview {
    origin: String,
    screen: ScreenId,
    top: isize,
    row: usize,
    col: usize,
    detect: bool,
    logical_rows: (usize, usize),
    lines: Vec<(usize, std::sync::Weak<wezterm_term::Line>)>,
}

pub(super) fn web_origin(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    // Never put credentials, path tokens, mail addresses or queries in
    // the footer. Use ASCII domain labels even when the URI contains IDNs.
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

impl Hover {
    pub(super) fn new(
        spans: LinkSpans,
        origin: Option<String>,
        frame: &Snapshot,
        hit: &crate::renderer::CellHit,
        detect: bool,
    ) -> Self {
        let web = origin
            .filter(|_| hit.inside && hit.row < frame.rows.len())
            .map(|origin| {
                let (first, last) = logical_rows(frame, hit.row);
                // OSC 8 groups can underline other captions for this same
                // destination. Recheck those rows too, even across blank lines.
                let mut lines = (first..=last)
                    .map(|i| (i, Arc::downgrade(&frame.rows[i])))
                    .collect::<Vec<_>>();
                for (row, _) in &spans {
                    let i = (*row - frame.first_stable_row) as usize;
                    if !(first..=last).contains(&i)
                        && lines.last().is_none_or(|(prev, _)| *prev != i)
                    {
                        lines.push((i, Arc::downgrade(&frame.rows[i])));
                    }
                }
                WebPreview {
                    origin,
                    screen: frame.into(),
                    top: frame.first_stable_row,
                    row: hit.row,
                    col: hit.col,
                    detect,
                    logical_rows: (first, last),
                    lines,
                }
            });
        Self { spans, web }
    }

    pub(super) fn origin(&self) -> Option<&str> {
        self.web.as_ref().map(|web| web.origin.as_str())
    }

    // Recheck the exact snapshot being painted. A terminal can replace the
    // destination without changing a single character in its caption.
    pub(super) fn refresh(current: &mut Option<Self>, frame: &Snapshot) {
        let Some(web) = current.as_ref().and_then(|hover| hover.web.as_ref()) else {
            return;
        };
        if web.screen != frame.into() || web.top != frame.first_stable_row {
            *current = None;
            return;
        }
        // Unrelated SSH output usually shares these rows. Keep weak
        // references so the pointer can't pin old lines and graphics.
        if web.logical_rows == logical_rows(frame, web.row)
            && web
                .lines
                .iter()
                .all(|(i, old)| Arc::as_ptr(&frame.rows[*i]) == old.as_ptr())
        {
            return;
        }
        let hit = crate::renderer::CellHit {
            row: web.row,
            col: web.col,
            inside: true,
        };
        *current = link_at(frame, hit.point(frame), web.detect)
            .map(|link| Self::new(link.spans, web_origin(&link.uri), frame, &hit, web.detect));
    }
}

// Resolve on both press and release. A repaint may change the filename,
// source coordinates, reported directory or authenticated connection.
#[derive(PartialEq, Eq)]
pub(super) enum Click {
    Url(String),
    Forward {
        pane: u64,
        screen: ScreenId,
        url: local_forwards::LoopbackUrl,
    },
    Command {
        pane: u64,
        row: isize,
        link: w11term::events::CommandLink,
    },
    File {
        pane: u64,
        screen: ScreenId,
        start: Point,
        reveal: Reveal,
        position: Option<SourcePosition>,
    },
}

impl Click {
    fn url(uri: String, pane: u64, frame: &Snapshot, ssh: bool, modifiers: KeyModifiers) -> Self {
        if ssh
            && modifiers == (KeyModifiers::CTRL | KeyModifiers::SHIFT)
            && let Some(url) = local_forwards::LoopbackUrl::parse(&uri)
        {
            return Self::Forward {
                pane,
                screen: frame.into(),
                url,
            };
        }
        Self::Url(uri)
    }

    fn file(
        pane: u64,
        frame: &Snapshot,
        source: &Source,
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
        let reveal = keyboard_hints::pointer_reveal(source, frame, start, path)?;
        Some(Self::File {
            pane,
            screen: frame.into(),
            start,
            reveal,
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
            Self::Forward { pane, screen, url } => {
                let Some(Page::Terminal(tab)) = app.tabs.active().map(|tab| &tab.page) else {
                    return;
                };
                let frame = tab.session.frames.load();
                if tab.session.pane_id == pane
                    && frame.prompt.is_none()
                    && !tab.browsing_sessions()
                    && ScreenId::from(frame.as_ref()) == screen
                {
                    app.prepare_web_forward(pane, frame.connection_generation, url, context);
                }
            }
            Self::Command { pane, link, .. } => {
                if app.can_open_window_dialog()
                    && app.tabs.active_id() == app.tab_for_pane(pane)
                    && !app.has_pending_history_save(pane)
                {
                    app.open_command_history(pane, Some(link), context);
                }
            }
            Self::File {
                pane,
                screen,
                reveal,
                position,
                ..
            } => {
                let Some(Page::Terminal(tab)) = app.tabs.active().map(|tab| &tab.page) else {
                    return;
                };
                let frame = tab.session.frames.load();
                if !app.can_open_window_dialog()
                    || tab.session.pane_id != pane
                    || frame.prompt.is_some()
                    || ScreenId::from(frame.as_ref()) != screen
                {
                    return;
                }
                let generation = frame.connection_generation;
                let (directory, name) = match reveal {
                    Reveal::Explorer(request) => {
                        if matches!(tab.source, Source::Local(_)) {
                            request.start(context);
                        }
                        return;
                    }
                    Reveal::Sftp(directory, name) => (directory, name),
                };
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

    pub(super) fn into_parts(
        self,
        tab: &LiveTab,
        frame: &Snapshot,
        modifiers: KeyModifiers,
    ) -> (Option<Click>, Option<LinkSpans>) {
        match self {
            Self::None => (None, None),
            Self::Url(link) => (
                Some(Click::url(
                    link.uri,
                    tab.session.pane_id,
                    frame,
                    matches!(tab.source, Source::Ssh(_)),
                    modifiers,
                )),
                Some(link.spans),
            ),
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
    if !hit.inside {
        return Target::None;
    }
    // Leave mouse reporting to the remote application. Preserve Ctrl+Shift
    // selection and avoid trying to resolve a path on ordinary pointer moves.
    let paths = !frame.mouse_grabbed
        && (modifiers == KeyModifiers::CTRL
            || matches!(tab.clicked_link.as_deref(), Some(Click::File { .. })))
        && matches!(tab.source, Source::Ssh(_) | Source::Local(_));
    match pointer_target(frame, point, detect, paths) {
        Some(PointerTarget::Url(link)) => Target::Url(link),
        Some(PointerTarget::Path {
            path,
            position,
            spans,
        }) => {
            if frame.prompt.is_some()
                || (matches!(tab.source, Source::Ssh(_))
                    && (!tab.files.can_reveal_path()
                        || tab.session.ssh_connection_generation()
                            != Some(frame.connection_generation)
                        || tab.browsing_sessions()))
            {
                return Target::None;
            }
            let Some(click) = Click::file(
                tab.session.pane_id,
                frame,
                &tab.source,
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
    fn web_preview_only_displays_the_ascii_web_origin() {
        for (uri, origin) in [
            (
                "HTTPS://account:password@bücher.example:443/path/token?secret=123#fragment",
                "https://xn--bcher-kva.example",
            ),
            ("http://[::1]:8090/app", "http://[::1]:8090"),
            (
                "https://trusted.example@actual.example/",
                "https://actual.example",
            ),
        ] {
            assert_eq!(web_origin(uri).as_deref(), Some(origin));
        }
        for uri in [
            "mailto:user@example.com",
            "file:///tmp/foo",
            "https://",
            "javascript:alert()",
        ] {
            assert!(web_origin(uri).is_none());
        }
    }

    fn hover_first_cell(frame: &Snapshot, detect: bool) -> Option<Hover> {
        let hit = crate::renderer::CellHit {
            row: 0,
            col: 0,
            inside: true,
        };
        let link = link_at(frame, hit.point(frame), detect)?;
        Some(Hover::new(
            link.spans,
            web_origin(&link.uri),
            frame,
            &hit,
            detect,
        ))
    }

    #[test]
    fn stationary_web_preview_rechecks_an_identical_caption_and_drops_hidden_links() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        term.advance_bytes("\x1b]8;;https://first.example/?key=secret\x07Dashboard\x1b]8;;\x07");
        let first = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut hover = hover_first_cell(&first, false);
        assert_eq!(
            hover.as_ref().unwrap().origin(),
            Some("https://first.example")
        );
        term.advance_bytes("\r\x1b]8;;https://second.example:8443/path\x07Dashboard\x1b]8;;\x07");
        let next = Snapshot::capture(&term, None, 2, 0, String::new(), 0);
        Hover::refresh(&mut hover, &next);
        assert_eq!(
            hover.as_ref().unwrap().origin(),
            Some("https://second.example:8443")
        );
        term.advance_bytes("\r\x1b[8m\x1b]8;;https://hidden.example/\x07Dashboard\x1b]8;;\x07");
        let hidden = Snapshot::capture(&term, None, 3, 0, String::new(), 0);
        Hover::refresh(&mut hover, &hidden);
        assert!(hover.is_none());
    }

    #[test]
    fn stationary_web_preview_drops_a_second_caption_when_it_changes_destination() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(TerminalSize::default(), tx);
        term.advance_bytes("\x1b]8;;https://a.test/\x07A\r\n\r\nB\x1b]8;;\x07");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let mut hover = hover_first_cell(&frame, false);
        assert_eq!(hover.as_ref().unwrap().spans.len(), 2);
        term.advance_bytes("\r\x1b]8;;https://b.test/\x07B\x1b]8;;\x07");
        let next = Snapshot::capture(&term, Some(&frame), 2, 0, String::new(), 0);
        Hover::refresh(&mut hover, &next);
        let updated = hover.unwrap();
        assert_eq!(updated.spans, [(next.first_stable_row, 0..1)]);
        assert_eq!(updated.origin(), Some("https://a.test"));
    }

    #[test]
    fn stationary_web_preview_rechecks_the_suffix_of_a_wrapped_url() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(
            TerminalSize {
                cols: 12,
                rows: 3,
                ..Default::default()
            },
            tx,
        );
        term.advance_bytes("https://www.one.test/");
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        assert!(hover_first_cell(&frame, false).is_none());
        let mut hover = hover_first_cell(&frame, true);
        assert_eq!(
            hover.as_ref().unwrap().origin(),
            Some("https://www.one.test")
        );
        term.advance_bytes("\rtwo.test/");
        let mut next = Snapshot::capture(&term, Some(&frame), 2, 0, String::new(), 0);
        Hover::refresh(&mut hover, &next);
        assert_eq!(
            hover.as_ref().unwrap().origin(),
            Some("https://www.two.test")
        );
        next.connection_generation += 1;
        Hover::refresh(&mut hover, &next);
        assert!(hover.is_none());
    }

    #[test]
    fn forward_click_requires_the_same_ssh_screen_link_and_modifiers_on_release() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let term = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&term, None, 0, 0, String::new(), 0);
        frame.connection_generation = 9;
        let url = "http://localhost:3210/app";
        let mods = KeyModifiers::CTRL | KeyModifiers::SHIFT;
        let down = Click::url(url.into(), 1, &frame, true, mods);
        assert!(matches!(down, Click::Forward { .. }));
        assert!(down == Click::url(url.into(), 1, &frame, true, mods));
        assert!(down != Click::url(url.into(), 2, &frame, true, mods));
        assert!(down != Click::url(format!("{url}#other"), 1, &frame, true, mods));
        assert!(matches!(
            Click::url(url.into(), 1, &frame, false, mods),
            Click::Url(_)
        ));
        assert!(matches!(
            Click::url(url.into(), 1, &frame, true, KeyModifiers::CTRL),
            Click::Url(_)
        ));
        frame.connection_generation = 10;
        assert!(down != Click::url(url.into(), 1, &frame, true, mods));
    }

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
        let click = |frame: &Snapshot, host: &str| {
            let source = Source::Ssh(
                serde_json::from_value(serde_json::json!({
                    "host":host, "user":"ops", "auth":"none"
                }))
                .unwrap(),
            );
            Click::file(7, frame, &source, &path, position, &spans)
        };
        let press = click(&frame, "build").unwrap();
        assert!(matches!(
            &press,
            Click::File { start, reveal: Reveal::Sftp(directory, Some(file)), position: Some(number), .. }
                if *start == (Point { row, col: 0 }) && directory == "/old/src"
                    && file == "界.rs" && number.to_string() == "12:3"
        ));
        assert!(click(&frame, "other").is_none());
        frame.connection_generation += 1;
        assert!(click(&frame, "build").unwrap() != press);
    }

    #[test]
    fn local_diagnostic_click_checks_the_screen_path_and_pane_on_release() {
        let source = Source::Local(
            serde_json::from_value(serde_json::json!({
                "executable":"powershell.exe"
            }))
            .unwrap(),
        );
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(concat!(
            "\x1b]7;file:///C:/old\x07\x1b]133;C\x07src/a.rs:17:3\x1b]133;D;1\x07",
            "\x1b]7;file:///D:/new\x07"
        ));
        let mut frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let point = Point { row: 0, col: 10 };
        let Some(PointerTarget::Path {
            path,
            position,
            spans,
        }) = pointer_target(&frame, point, true, true)
        else {
            panic!("missing local diagnostic");
        };
        let click = |frame: &Snapshot, pane, path: &str| {
            Click::file(pane, frame, &source, path, position, &spans)
        };
        let press = click(&frame, 7, &path).unwrap();
        assert!(matches!(
            &press,
            Click::File { reveal: Reveal::Explorer(keyboard_hints::ExplorerReveal::Location(explorer::Location::Drive(file))), .. }
                if file == std::path::Path::new(r"C:\old\src\a.rs")
        ));
        assert!(click(&frame, 7, &path).unwrap() == press);
        assert!(click(&frame, 8, &path).unwrap() != press);
        assert!(click(&frame, 7, "src/b.rs").unwrap() != press);
        assert!(click(&frame, 7, r"\\other\share\file").is_none());
        assert!(Click::file(7, &frame, &Source::Demo, &path, position, &spans).is_none());
        frame.connection_generation += 1;
        assert!(click(&frame, 7, &path).is_none_or(|new| new != press));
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
