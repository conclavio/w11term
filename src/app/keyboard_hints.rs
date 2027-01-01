use super::*;
use file_drawer::DocumentView;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use w11term::{
    hints::{self, Hint, Target},
    session::ClipboardPaste,
    terminal::Snapshot,
};

pub(super) struct Hints {
    pub pane: TabId,
    pub frame: Arc<Snapshot>,
    entries: Vec<Hint>,
    // Indices in this frozen viewport preserve order and repeated paths.
    marked: BTreeSet<usize>,
    prefix: String,
    selected: Option<(usize, HintBackend)>,
    // Only for the legend. Resolve and validate the full selection again on Q or I.
    arguments: ArgumentActions,
    opening_explorer: Option<PendingExplore>,
    message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyKind {
    Plain,
    Locations,
    Arguments,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArgumentActions {
    None,
    Copy,
    CopyAndInsert,
}

impl ArgumentActions {
    fn for_text(text: Option<&str>) -> Self {
        match text {
            Some(text) if ClipboardPaste::reviewable_line(text) => Self::CopyAndInsert,
            Some(_) => Self::Copy,
            None => Self::None,
        }
    }
}

enum HintBackend {
    Ssh(Option<String>),
    Local(Option<PathBuf>),
    Wsl {
        executable: PathBuf,
        distribution: String,
        directory: Option<String>,
    },
    Other,
}

#[derive(PartialEq, Eq)]
pub(super) enum Reveal {
    Sftp(String, Option<String>),
    Explorer(ExplorerReveal),
}

#[derive(PartialEq, Eq)]
pub(super) enum ExplorerReveal {
    Location(explorer::Location),
    Wsl {
        executable: PathBuf,
        distribution: String,
        directory: Option<String>,
        path: String,
    },
}

impl ExplorerReveal {
    pub(super) fn start(self, context: &ComponentContext<TerminalApp>) {
        context.spawn_background_with_rejection(
            move |cancel| {
                Message::ExplorerOpened(
                    self.open(|| cancel.is_cancelled())
                        .map_err(|error| format!("{error:#}")),
                )
            },
            Message::ExplorerOpened(Err("The Explorer request could not start.".into())),
        );
    }

    fn open(self, cancelled: impl Fn() -> bool) -> anyhow::Result<()> {
        let location = match self {
            Self::Location(location) => location,
            Self::Wsl {
                executable,
                distribution,
                directory,
                path,
            } => {
                let translated = wsl_path::translate(
                    &executable,
                    &distribution,
                    directory.as_deref(),
                    wsl_path::Direction::ToWindows,
                    &path,
                    Instant::now() + Duration::from_secs(8),
                    &cancelled,
                )?;
                explorer::Location::translated_from_wsl(&distribution, &translated).context(
                    "wslpath must return a local drive or a path in the pane’s distribution",
                )?
            }
        };
        anyhow::ensure!(!cancelled(), "The Explorer request was cancelled");
        location.reveal()
    }
}

struct PendingExplore {
    request: Arc<()>,
    task: ComponentTask,
}

impl HintBackend {
    // Resolve each label against its own position in the frozen frame. Two
    // identical paths in that frame can come from different build trees.
    fn for_hint(source: &Source, frame: &Snapshot, hint: &Hint) -> Self {
        let start = Point {
            row: frame.first_stable_row.saturating_add_unsigned(hint.row),
            col: hint.col,
        };
        Self::at(source, frame, start)
    }

    fn at(source: &Source, frame: &Snapshot, start: Point) -> Self {
        let report = frame.path_directory_report(start);
        match source {
            Source::Ssh(ssh) => Self::Ssh(file_drawer::shell_directory(report, &ssh.host)),
            Source::Local(shell) if let Some(distribution) = shell.wsl_distribution() => {
                Self::Wsl {
                    executable: shell.executable.clone(),
                    distribution: distribution.into(),
                    directory: directory_split::reported_wsl_directory(report, distribution),
                }
            }
            Source::Local(_) => Self::Local(directory_split::reported_local_directory(report)),
            _ => Self::Other,
        }
    }

    fn reveal_instruction(&self, target: &Target) -> &'static str {
        match self.resolve(target) {
            Some(Reveal::Sftp(_, Some(file))) if DocumentView::File.is_image(&file) => {
                " · R reveal in SFTP · P preview image · L open log"
            }
            Some(Reveal::Sftp(_, Some(_))) => " · R reveal in SFTP · P preview text · L open log",
            Some(Reveal::Sftp(_, None)) => " · R reveal in SFTP",
            Some(Reveal::Explorer(_)) => " · R reveal in File Explorer",
            None => "",
        }
    }

    fn resolve(&self, target: &Target) -> Option<Reveal> {
        self.resolve_path(target.file_path()?)
    }

    // Reuse reveal's path rules without starting Explorer, WSL or SFTP.
    fn absolute_path(&self, hint: &Hint) -> Option<String> {
        let path = hint.target.file_path()?;
        Some(match self.resolve_path(path)? {
            Reveal::Sftp(dir, Some(name)) => format!("{}/{}", dir.trim_end_matches('/'), name),
            Reveal::Sftp(dir, None) => dir,
            Reveal::Explorer(ExplorerReveal::Location(
                explorer::Location::Drive(path) | explorer::Location::Wsl(path),
            )) => path.into_os_string().into_string().ok()?,
            Reveal::Explorer(ExplorerReveal::Wsl { directory, .. }) => match directory {
                None => path.to_owned(),
                Some(base) if base.starts_with('/') => {
                    format!("{}/{}", base.trim_end_matches('/'), path)
                }
                Some(base) => explorer::resolve(path, Some(Path::new(&base)))?
                    .into_os_string()
                    .into_string()
                    .ok()?,
            },
        })
    }

    fn location(&self, hint: &Hint) -> Option<String> {
        let mut absolute = self.absolute_path(hint)?;
        if let Some(position) = hint.position {
            absolute.push(':');
            absolute.push_str(&position.to_string());
        }
        Some(absolute)
    }

    fn argument(&self, source: &Source, hint: &Hint) -> Option<String> {
        // Check the original text too, before normalizing Windows ".." segments.
        if w11term::diagnostic_text::approval_text(hint.target.text()) != hint.target.text() {
            return None;
        }
        let path = self.absolute_path(hint)?;
        match (self, source) {
            // WSL can display Windows paths too. Never guess mount points or
            // run wslpath while copying a hint.
            (Self::Wsl { .. }, _) if hint.target.text().contains(':') => None,
            (Self::Ssh(_) | Self::Wsl { .. }, _) => {
                Some(w11term::ssh::posix_shell_path(&path).ok()?.into_owned())
            }
            (Self::Local(_), Source::Local(shell)) => pane_drop::powershell_argument(shell, &path),
            _ => None,
        }
    }

    fn resolve_path(&self, path: &str) -> Option<Reveal> {
        match self {
            Self::Ssh(cwd) => {
                reveal_path(path, cwd.as_deref()).map(|(dir, name)| Reveal::Sftp(dir, name))
            }
            Self::Local(cwd) => drive_hint(path, cwd.as_deref()),
            Self::Wsl {
                executable,
                distribution,
                directory,
            } => {
                if let Some(drive) = drive_hint(path, None) {
                    return Some(drive);
                }
                if path.starts_with(r"\\") {
                    let location = explorer::Location::translated_from_wsl(distribution, path)?;
                    return Some(Reveal::Explorer(ExplorerReveal::Location(location)));
                }
                if path.contains('\\') {
                    return drive_hint(path, directory.as_deref().map(Path::new));
                }
                if path.starts_with('~') || path.starts_with("//") || !wsl_path::safe_text(path) {
                    return None;
                }
                let (directory, path) = if path.starts_with('/') {
                    (None, path.to_owned())
                } else {
                    // Prefix relative paths so a filename beginning with a
                    // dash is passed to wslpath as a path, not as an option.
                    (Some(directory.as_ref()?.clone()), format!("./{path}"))
                };
                Some(Reveal::Explorer(ExplorerReveal::Wsl {
                    executable: executable.clone(),
                    distribution: distribution.clone(),
                    directory,
                    path,
                }))
            }
            Self::Other => None,
        }
    }
}

pub(super) fn pointer_reveal(
    source: &Source,
    frame: &Snapshot,
    start: Point,
    path: &str,
) -> Option<Reveal> {
    HintBackend::at(source, frame, start).resolve_path(path)
}

fn drive_hint(path: &str, cwd: Option<&Path>) -> Option<Reveal> {
    let path = explorer::resolve(path, cwd)?;
    Some(Reveal::Explorer(ExplorerReveal::Location(
        explorer::Location::Drive(path),
    )))
}

// Only SFTP on this pane interprets the path. Its server resolves "." and "..",
// preserving symlink semantics. A relative path needs an absolute OSC 7 base.
fn reveal_path(path: &str, cwd: Option<&str>) -> Option<(String, Option<String>)> {
    if path.contains(['\\', ':'])
        || path.starts_with("//")
        || path.starts_with('~')
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{}/{}", cwd?.trim_end_matches('/'), path)
    };
    let (dir, name) = path.rsplit_once('/')?;
    if matches!(name, "" | "." | "..") {
        Some((path, None))
    } else {
        Some((
            if dir.is_empty() {
                "/".into()
            } else {
                dir.into()
            },
            Some(name.into()),
        ))
    }
}

impl Hints {
    pub fn visible_labels(&self) -> impl Iterator<Item = (&Hint, bool)> {
        let prefix = self
            .selected()
            .map_or(&self.prefix, |(hint, _)| &hint.label);
        self.entries
            .iter()
            .enumerate()
            .filter_map(move |(index, hint)| {
                let marked = self.marked.contains(&index);
                (marked || hint.label.starts_with(prefix)).then_some((hint, marked))
            })
    }

    fn copy_text(&self, kind: CopyKind, source: &Source) -> anyhow::Result<String> {
        let separator = if kind == CopyKind::Arguments {
            " "
        } else {
            "\r\n"
        };
        self.join_text(kind, source, separator)
    }

    fn join_text(&self, kind: CopyKind, source: &Source, between: &str) -> anyhow::Result<String> {
        let mut text = String::new();
        let single = self
            .selected
            .as_ref()
            .filter(|_| self.marked.is_empty())
            .map(|s| s.0);
        for index in self.marked.iter().copied().chain(single) {
            let hint = &self.entries[index];
            let resolved;
            let value = match kind {
                CopyKind::Plain => hint.target.text(),
                CopyKind::Locations | CopyKind::Arguments => {
                    let backend = HintBackend::for_hint(source, &self.frame, hint);
                    let (value, missing) = if kind == CopyKind::Arguments {
                        (backend.argument(source, hint), "safe shell path")
                    } else {
                        (backend.location(hint), "absolute path")
                    };
                    resolved = value.ok_or_else(|| {
                        anyhow::anyhow!(
                            "Hint {} has no {missing}. Use C for plain text",
                            hint.label
                        )
                    })?;
                    resolved.as_str()
                }
            };
            let separator = if text.is_empty() { "" } else { between };
            anyhow::ensure!(
                text.len() + separator.len() + value.len() <= w11term::clipboard::MAX_TEXT,
                "Hints exceed 1 MiB. Unmark some with Space"
            );
            text.push_str(separator);
            text.push_str(value);
        }
        Ok(text)
    }

    fn copy_kind(&self, vk: u32) -> Option<CopyKind> {
        // A, C and Q still belong to the label alphabet until a hint is selected.
        match vk {
            0x41 if self.selected.is_some() => Some(CopyKind::Locations),
            0x51 if self.selected.is_some() => Some(CopyKind::Arguments),
            0x0d | 0x43 if !self.marked.is_empty() && (vk == 0x0d || self.selected.is_some()) => {
                Some(CopyKind::Plain)
            }
            _ => None,
        }
    }

    fn select(&mut self, source: &Source, index: usize) {
        let backend = HintBackend::for_hint(source, &self.frame, &self.entries[index]);
        if self.marked.is_empty() {
            self.arguments = ArgumentActions::for_text(
                backend.argument(source, &self.entries[index]).as_deref(),
            );
        }
        self.selected = Some((index, backend));
    }

    fn cycle(&mut self, source: &Source, backwards: bool) {
        // A partial label narrows the cycle. After a fully typed label,
        // stepping visits the whole viewport, starting at that selection.
        if self
            .selected()
            .is_some_and(|(hint, _)| hint.label == self.prefix)
        {
            self.prefix.clear();
        }
        let current = self.selected.as_ref().map(|&(index, _)| index);
        let mut matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, hint)| hint.label.starts_with(&self.prefix));
        let next = if backwards {
            matches
                .clone()
                .rfind(|(index, _)| current.is_none_or(|i| *index < i))
                .or_else(|| matches.next_back())
        } else {
            matches
                .clone()
                .find(|(index, _)| current.is_none_or(|i| *index > i))
                .or_else(|| matches.next())
        };
        if let Some((index, _)) = next {
            self.select(source, index);
        }
    }

    fn navigate(&mut self, source: &Source, vk: u32, mods: KeyModifiers) -> bool {
        match vk {
            0x08 => self.backspace(),
            0x09 => self.cycle(source, mods.contains(KeyModifiers::SHIFT)),
            0x20 if mods.is_empty() => {
                if let Some(&(index, _)) = self.selected.as_ref() {
                    if !self.marked.insert(index) {
                        self.marked.remove(&index);
                    }
                    self.arguments = ArgumentActions::for_text(
                        self.copy_text(CopyKind::Arguments, source).ok().as_deref(),
                    );
                }
            }
            0x25 | 0x26 => self.cycle(source, true),
            0x27 | 0x28 => self.cycle(source, false),
            _ => return false,
        }
        true
    }

    fn backspace(&mut self) {
        if self
            .selected()
            .is_none_or(|(hint, _)| hint.label == self.prefix)
        {
            self.prefix.pop();
        }
        self.selected = None;
    }

    fn selected(&self) -> Option<(&Hint, &HintBackend)> {
        self.selected
            .as_ref()
            .map(|(i, backend)| (&self.entries[*i], backend))
    }

    pub fn instructions(&self, writable: bool, can_draft: bool) -> String {
        if let Some(message) = &self.message {
            return message.clone();
        }
        let draft = if can_draft && self.arguments == ArgumentActions::CopyAndInsert {
            " · F2 draft"
        } else {
            ""
        };
        if !self.marked.is_empty() {
            let count = self.marked.len();
            let Some(&(index, _)) = self.selected.as_ref() else {
                return format!(
                    "{count} marked · Type a hint label · Tab next · Enter copy marked · Esc cancel   {}",
                    self.prefix
                );
            };
            let action = if self.marked.contains(&index) {
                "unmark"
            } else {
                "mark"
            };
            let hint = &self.entries[index];
            let text = hint.target.text();
            let locations = if self
                .marked
                .iter()
                .all(|&i| self.entries[i].target.file_path().is_some())
            {
                match self.arguments {
                    ArgumentActions::CopyAndInsert if writable => {
                        " · A copy locations · Q copy arguments · I insert arguments"
                    }
                    ArgumentActions::None => " · A copy locations",
                    _ => " · A copy locations · Q copy arguments",
                }
            } else {
                ""
            };
            let end = text.floor_char_boundary(text.len().min(160));
            let tail = if end < text.len() { "…" } else { "" };
            return format!(
                "{count} marked · Space {action} · Tab next · C or Enter copy marked{locations}{draft} · Esc cancel   {} · {}{tail}",
                hint.label,
                &text[..end]
            );
        }
        let Some((hint, backend)) = self.selected() else {
            return if self.entries.is_empty() {
                "No matching hints in this pane · Esc close".into()
            } else {
                format!(
                    "Type a hint label · Tab next · Shift+Tab previous · Esc cancel   {}",
                    self.prefix
                )
            };
        };
        const OPTIONS: &str = "Space mark · F find · Shift+F all panes · V select · Esc cancel";
        let location = match self.arguments {
            ArgumentActions::CopyAndInsert if writable => {
                " · A copy location · Q copy argument · I insert argument"
            }
            ArgumentActions::None => " · A copy location",
            _ => " · A copy location · Q copy argument",
        };
        let forward =
            if matches!(backend, HintBackend::Ssh(_)) && hint_web_link(&hint.target).is_some() {
                " · T forward via SSH"
            } else {
                ""
            };
        match &hint.target {
            Target::Url(uri) => {
                const PREVIEW_BYTES: usize = 160;
                let end = uri.floor_char_boundary(uri.len().min(PREVIEW_BYTES));
                let tail = if end < uri.len() { "…" } else { "" };
                format!(
                    "Enter open · C copy{forward} · {OPTIONS}   {}{tail}",
                    &uri[..end]
                )
            }
            target @ Target::Path(path) => {
                let actions = backend.reveal_instruction(target);
                let location = if actions.is_empty() { "" } else { location };
                if let Some(line) = hint.position
                    && matches!(backend.resolve(target), Some(Reveal::Sftp(_, Some(_))))
                {
                    return format!(
                        "Enter copy{location}{draft}{actions} at line {line} · {OPTIONS}   {path}"
                    );
                }
                format!("Enter copy{location}{draft}{actions} · {OPTIONS}   {path}")
            }
            target @ Target::Pattern { name, text } => {
                let action = if target.pattern_url().is_some() {
                    " · O open URL"
                } else {
                    backend.reveal_instruction(target)
                };
                let location = if !action.is_empty() && target.file_path().is_some() {
                    location
                } else {
                    ""
                };
                format!(
                    "{name} · Enter copy{action}{forward}{location}{draft} · {OPTIONS}   {text}"
                )
            }
        }
    }
}

fn hint_web_link(target: &Target) -> Option<local_forwards::LoopbackUrl> {
    match target {
        Target::Url(url) => local_forwards::LoopbackUrl::parse(url),
        Target::Pattern { .. } => local_forwards::LoopbackUrl::parse(&target.pattern_url()?),
        Target::Path(_) => None,
    }
}

impl TerminalApp {
    pub(super) fn hint_insert_origin(&self, hints: &Hints) -> Option<clipboard_paste::Origin> {
        if self.tabs.active_id()? != hints.pane || hints.frame.alternate {
            return None;
        }
        let origin = self.paste_origin()?;
        if hints.frame.connection_generation != origin.connection {
            return None;
        }
        let live = self.pane_paste_target(hints.pane, origin)?;
        self.can_insert_shell_text(origin, &live.session.frames.load())
            .then_some(origin)
    }

    pub(super) fn open_hints(&mut self) {
        self.close_copy_mode();
        let Some(id) = self.tabs.active_id() else {
            self.keyboard.set_hints(false);
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
        else {
            self.keyboard.set_hints(false);
            return;
        };
        if tab.find.open
            || tab.session.frames.load().prompt.is_some()
            || tab.browsing_sessions()
            || self.picker.is_some()
            || self.switcher.is_some()
            || tab.device_busy
        {
            self.keyboard.set_hints(false);
            return;
        }
        let frame = tab.session.frames.load();
        let entries = {
            let settings = self.appearance.read().unwrap();
            hints::viewport_with_patterns(
                &frame,
                settings.interaction.detect_urls,
                &settings.hint_patterns,
            )
        };
        *self.hints.borrow_mut() = Some(Hints {
            pane: id,
            frame,
            entries,
            marked: BTreeSet::new(),
            prefix: String::new(),
            selected: None,
            arguments: ArgumentActions::None,
            opening_explorer: None,
            message: None,
        });
        if let Some(inspector) = &mut self.inspection {
            inspector.clear_pointer();
        }
        self.keyboard.set_hints(true);
        tab.surface.invalidator.invalidate();
    }

    pub(super) fn close_hints(&self) {
        if let Some(hints) = self.hints.borrow_mut().take() {
            if let Some(pending) = hints.opening_explorer {
                pending.task.cancel();
            }
            self.keyboard.set_hints(false);
            if let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.get(hints.pane)
            {
                tab.surface.invalidator.invalidate();
            }
        }
    }

    pub(super) fn find_hint(&mut self, all_panes: bool, context: &ComponentContext<Self>) {
        let mut state = self.hints.borrow_mut();
        let Some(hints) = state.as_mut() else { return };
        let Some((hint, _)) = hints.selected() else {
            return;
        };
        let Some(Page::Terminal(tab)) = self.tabs.active().map(|tab| &tab.page) else {
            return;
        };
        if hints.opening_explorer.is_some()
            || self.picker.is_some()
            || tab.find.open
            || !tab.find_available()
        {
            return;
        }
        if self.tabs.active_id() != Some(hints.pane)
            || tab.session.frames.load().connection_generation != hints.frame.connection_generation
        {
            drop(state);
            self.close_hints();
            return;
        }
        let Some(query) = hint.find_text(&hints.frame) else {
            hints.message = Some("Find needs a single line of up to 4 KiB · Esc close".into());
            return;
        };
        let id = hints.pane;
        drop(state);
        self.close_hints();
        if all_panes {
            self.find_hint_in_all_panes(query, context);
        } else if let Some(Page::Terminal(tab)) = self.tabs.get_mut(id).map(|tab| &mut tab.page) {
            tab.find.set_literal(query);
            self.show_find(false, None, None, context);
        }
    }

    fn prepare_hint_draft(
        &self,
        hints: &Hints,
        tab: &LiveTab,
    ) -> anyhow::Result<(clipboard_paste::Origin, String)> {
        let origin = self
            .paste_origin()
            .filter(|o| {
                o.connection == hints.frame.connection_generation
                    && o.connection == tab.connection_generation
                    && o.pane == tab.session.pane_id
            })
            .ok_or_else(|| anyhow::anyhow!("The connection changed"))?;
        anyhow::ensure!(
            self.picker.is_none() && self.switcher.is_none() && self.can_open_window_dialog(),
            "Close the current dialog before composing"
        );
        // Quote each original path separately. A PowerShell comma array
        // cannot be reconstructed by splitting the text copied by Q.
        let between = if tab.session.is_direct_ssh_shell() {
            " "
        } else {
            ", "
        };
        let args = hints.join_text(CopyKind::Arguments, &tab.source, between)?;
        anyhow::ensure!(
            ClipboardPaste::reviewable_line(&args),
            "Choose one line of paths up to 4096 bytes"
        );
        let line = tab.hint_draft_line(&args).map_err(anyhow::Error::msg)?;
        Ok((origin, line))
    }

    pub(super) fn hint_key(
        &mut self,
        vk: u32,
        mods: KeyModifiers,
        context: &ComponentContext<Self>,
    ) {
        if vk == 0x1b {
            self.close_hints();
            return;
        }
        let mut state = self.hints.borrow_mut();
        let Some(h) = &mut *state else { return };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(h.pane)
        else {
            return;
        };
        if self.tabs.active_id() != Some(h.pane)
            || tab.session.frames.load().connection_generation != h.frame.connection_generation
        {
            drop(state);
            self.close_hints();
            return;
        }
        if h.opening_explorer.is_some() {
            return;
        }
        h.message = None;
        if h.navigate(&tab.source, vk, mods) {
            tab.surface.invalidator.invalidate();
            return;
        }
        if vk == 0x71 && mods.is_empty() && h.selected.is_some() {
            // Leave the selection, marks and existing draft intact on error.
            match self.prepare_hint_draft(h, tab) {
                Ok((origin, line)) => {
                    drop(state);
                    self.close_hints();
                    self.show_path_draft_line(origin, line, context);
                }
                Err(error) => h.message = Some(format!("Draft unchanged · {error} · Esc close")),
            }
            return;
        }
        // Before selection I remains part of the label alphabet.
        if vk == 0x49 && mods.is_empty() && h.selected.is_some() {
            let Some(origin) = self.hint_insert_origin(h) else {
                h.message = Some("Insert failed: choose a writable idle shell with broadcast typing off · Esc close".into());
                return;
            };
            let text = match h.copy_text(CopyKind::Arguments, &tab.source) {
                Ok(text) if ClipboardPaste::reviewable_line(&text) => text,
                Ok(_) => {
                    h.message = Some("Insert failed: use one line up to 4096 bytes · Q copy arguments · Esc close".into());
                    return;
                }
                Err(error) => {
                    h.message = Some(format!("Insert failed: {error} · Esc close"));
                    return;
                }
            };
            drop(state);
            self.close_hints();
            self.insert_hint_arguments(origin, text, context);
            return;
        }
        if let Some(kind) = h.copy_kind(vk) {
            if let Err(error) = h
                .copy_text(kind, &tab.source)
                .and_then(|text| w11term::clipboard::write(&text))
            {
                h.message = Some(format!("Copy failed: {error} · Esc close"));
                return;
            }
            drop(state);
            self.close_hints();
            return;
        }
        let Some((hint, backend)) = h.selected() else {
            if (0x41..=0x5a).contains(&vk) {
                h.prefix.push((vk as u8 as char).to_ascii_lowercase());
                if h.entries.iter().any(|e| e.label.starts_with(&h.prefix)) {
                    if let Some(index) = h.entries.iter().position(|e| e.label == h.prefix) {
                        h.select(&tab.source, index);
                    }
                } else {
                    h.prefix.pop();
                }
                tab.surface.invalidator.invalidate();
            }
            return;
        };
        let target = &hint.target;
        let mut reveal = None;
        match (vk, target) {
            (0x54, _)
                if mods.is_empty()
                    && h.marked.is_empty()
                    && matches!(backend, HintBackend::Ssh(_)) =>
            {
                let Some(url) = hint_web_link(target) else {
                    return;
                };
                let pane = tab.session.pane_id;
                let generation = h.frame.connection_generation;
                if tab.session.ssh_connection_generation() != Some(generation)
                    || tab.browsing_sessions()
                {
                    h.message = Some("SSH connection unavailable · Esc close".into());
                    return;
                }
                drop(state);
                self.close_hints();
                self.prepare_web_forward(pane, generation, url, context);
                return;
            }
            (0x56, _) => {
                let Some((id, tab)) = self.copy_mode_target() else {
                    return;
                };
                let Some(mode) = hint.copy_mode(&h.frame, &tab.session.frames.load()) else {
                    h.message = Some("Hint text changed · Esc close and reopen hints".into());
                    return;
                };
                drop(state);
                self.close_hints();
                self.start_copy_mode(id, tab, mode);
                return;
            }
            (0x46, _) => {
                drop(state);
                self.find_hint(mods.contains(KeyModifiers::SHIFT), context);
                return;
            }
            (0x0d, Target::Url(uri)) => Self::open_terminal_link(uri),
            (0x4f, Target::Pattern { .. }) => {
                let Some(uri) = target.pattern_url() else {
                    return;
                };
                Self::open_terminal_link(&uri);
            }
            (0x0d | 0x43, _) => {
                if let Err(error) = w11term::clipboard::write(target.text()) {
                    h.message = Some(format!("Copy failed: {error} · Esc close"));
                    return;
                }
            }
            (0x52 | 0x50 | 0x4c, _) => match backend.resolve(target) {
                Some(Reveal::Explorer(explorer)) if vk == 0x52 => {
                    let request = Arc::new(());
                    h.message = Some("Opening File Explorer… · Esc close".into());
                    let rejected = Message::HintRevealed(
                        request.clone(),
                        Err("File Explorer is unavailable".into()),
                    );
                    let result_request = request.clone();
                    let task = context.spawn_background_with_rejection(
                        move |cancel| {
                            Message::HintRevealed(
                                result_request,
                                explorer
                                    .open(|| cancel.is_cancelled())
                                    .map_err(|e| format!("{e:#}")),
                            )
                        },
                        rejected,
                    );
                    h.opening_explorer = Some(PendingExplore { request, task });
                    return;
                }
                Some(Reveal::Sftp(dir, name)) => {
                    let pane = tab.session.pane_id;
                    let generation = h.frame.connection_generation;
                    if tab.session.ssh_connection_generation() != Some(generation) {
                        h.message = Some("SSH connection changed · Esc close".into());
                        return;
                    }
                    let (key, action) = match (vk, name) {
                        (0x50 | 0x4c, Some(file)) => {
                            let view = if vk == 0x50 {
                                DocumentView::File
                            } else {
                                DocumentView::Log
                            };
                            let kind = view.preview(&file, hint.position);
                            (
                                vk as u8 as char,
                                FileAction::RevealPreview(pane, generation, dir, file, kind),
                            )
                        }
                        (0x52, name) => ('R', FileAction::Reveal(pane, generation, dir, name)),
                        _ => return,
                    };
                    if !tab.files.can_reveal_path() {
                        h.message = Some(format!("File drawer busy · {key} retry · Esc cancel"));
                        return;
                    }
                    reveal = Some(action);
                }
                _ => return,
            },
            _ => return,
        }
        drop(state);
        self.close_hints();
        if let Some(action) = reveal {
            self.file_action(action, context);
        }
    }

    pub(super) fn hint_revealed(&mut self, request: Arc<()>, result: Result<(), String>) {
        let mut state = self.hints.borrow_mut();
        let Some(h) = state.as_mut() else { return };
        if !h
            .opening_explorer
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(&pending.request, &request))
        {
            return;
        }
        h.opening_explorer = None;
        if let Err(error) = result {
            h.message = Some(format!("Reveal failed: {error} · R retry · Esc cancel"));
            return;
        }
        drop(state);
        self.close_hints();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hint_list(text: &str) -> Hints {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(text);
        let frame = Arc::new(Snapshot::capture(&term, None, 1, 0, String::new(), 0));
        Hints {
            pane: 1,
            entries: hints::viewport(&frame, true),
            marked: BTreeSet::new(),
            frame,
            prefix: String::new(),
            selected: None,
            arguments: ArgumentActions::None,
            opening_explorer: None,
            message: None,
        }
    }

    #[test]
    fn marked_hints_keep_duplicate_targets_and_screen_order_through_navigation() {
        let mut list = hint_list("build.rs https://example.org/file build.rs temp.txt");
        assert_eq!(list.entries.len(), 4);
        let press = |list: &mut Hints, key| {
            assert!(list.navigate(&Source::Demo, key, KeyModifiers::NONE));
        };
        press(&mut list, 0x20);
        assert_eq!(list.copy_kind(0x43), None);
        list.select(&Source::Demo, 2);
        press(&mut list, 0x20);
        assert!(list.instructions(false, false).contains("Space unmark"));
        press(&mut list, 0x25);
        assert!(list.instructions(false, false).contains("Space mark"));
        assert_eq!(list.copy_kind(0x0d), Some(CopyKind::Plain)); // a URL under the cursor must not open
        press(&mut list, 0x20);
        press(&mut list, 0x25);
        press(&mut list, 0x20);
        assert_eq!(list.copy_kind(0x43), Some(CopyKind::Plain));
        assert_eq!(
            list.visible_labels().filter(|(_, marked)| *marked).count(),
            3
        );
        assert_eq!(
            list.copy_text(CopyKind::Plain, &Source::Demo).unwrap(),
            "build.rs\r\nhttps://example.org/file\r\nbuild.rs"
        );
        press(&mut list, 0x20);
        list.backspace();
        assert_eq!(list.copy_kind(0x43), None); // C can select the third hint
        assert_eq!(list.copy_kind(0x0d), Some(CopyKind::Plain));
        assert_eq!(
            list.copy_text(CopyKind::Plain, &Source::Demo).unwrap(),
            "https://example.org/file\r\nbuild.rs"
        );
    }

    #[test]
    fn marked_hints_size_limit_counts_line_breaks_and_keeps_the_selection() {
        let mut list = hint_list("a.txt b.txt");
        list.marked.extend([0, 1]);
        list.entries[0].target = Target::Path("a".repeat(w11term::clipboard::MAX_TEXT - 6));
        assert!(list.copy_text(CopyKind::Plain, &Source::Demo).is_err());
        assert_eq!(list.marked.len(), 2);
        list.marked.remove(&1);
        assert!(list.copy_text(CopyKind::Plain, &Source::Demo).is_ok());
    }

    #[test]
    fn tab_and_arrows_cycle_only_matching_labels_and_backspace_restores_the_filter() {
        let mut list = hint_list(&(0..28).map(|i| format!("log{i}.txt ")).collect::<String>());
        assert_eq!(list.entries.len(), 28);
        list.prefix.push('b');
        assert_eq!(list.visible_labels().count(), 2);
        for (vk, mods, label) in [
            (9, KeyModifiers::SHIFT, "bb"),
            (9, KeyModifiers::NONE, "ba"),
            (0x25, KeyModifiers::NONE, "bb"),
            (0x27, KeyModifiers::NONE, "ba"),
            (0x28, KeyModifiers::NONE, "bb"),
            (0x26, KeyModifiers::NONE, "ba"),
        ] {
            assert!(list.navigate(&Source::Demo, vk, mods));
            assert_eq!(list.visible_labels().count(), 1);
            assert_eq!(list.selected().unwrap().0.label, label);
        }
        list.backspace();
        assert!(list.selected().is_none());
        assert_eq!(list.visible_labels().count(), 2);
        list.backspace();
        assert_eq!(list.visible_labels().count(), 28);
        list.prefix = "bb".into();
        list.select(&Source::Demo, 27);
        list.cycle(&Source::Demo, false);
        assert_eq!(list.selected().unwrap().0.label, "aa");
        list.backspace();
        assert_eq!(list.visible_labels().count(), 28);
    }

    #[test]
    fn cycling_handles_empty_lists_and_recomputes_each_selected_directory() {
        let mut empty = hint_list("no hints");
        empty.cycle(&Source::Demo, false);
        empty.cycle(&Source::Demo, true);
        assert!(empty.selected().is_none());
        let mut list = hint_list(concat!(
            "\x1b]7;file:///C:/one\x07\x1b]133;C\x07src/a.rs\x1b]133;D;0\x07 ",
            "\x1b]7;file:///C:/two\x07\x1b]133;C\x07src/a.rs\x1b]133;D;0\x07",
        ));
        let source = Source::Local(
            serde_json::from_value(serde_json::json!({
                "executable": "powershell.exe"
            }))
            .unwrap(),
        );
        for expected in [r"C:\one", r"C:\two", r"C:\one"] {
            list.cycle(&source, false);
            assert!(matches!(list.selected().unwrap().1,
                HintBackend::Local(Some(path)) if path == Path::new(expected)));
        }
    }

    fn ssh_source() -> Source {
        Source::Ssh(
            serde_json::from_value(serde_json::json!({
                "host": "build", "user": "ops", "auth": "none"
            }))
            .unwrap(),
        )
    }

    fn ssh_file(frame: &Snapshot, hint: &Hint) -> Option<(String, String)> {
        let source = ssh_source();
        match HintBackend::for_hint(&source, frame, hint).resolve(&hint.target)? {
            Reveal::Sftp(dir, Some(name)) => Some((dir, name)),
            _ => None,
        }
    }

    #[test]
    fn copy_locations_uses_each_build_directory_and_preserves_marks_on_error() {
        let mut list = hint_list(concat!(
            "\x1b]7;file://build/first%20tree\x07\x1b]133;C\x07src/a.rs:12:3\x1b]133;D;1\x07 ",
            "\x1b]7;file://build/second\x07\x1b]133;C\x07src/a.rs:42\x1b]133;D;0\x07 ",
            "\x1b]7;file://build/current\x07https://example.org",
        ));
        let source = ssh_source();
        list.select(&source, 1);
        assert_eq!(
            list.copy_text(CopyKind::Locations, &source).unwrap(),
            "/second/src/a.rs:42"
        );
        list.marked.extend([1, 0, 2]);
        list.select(&source, 2);
        assert!(list.copy_text(CopyKind::Locations, &source).is_err());
        assert_eq!(list.marked.len(), 3);
        list.marked.remove(&2);
        assert!(list.instructions(false, false).contains("A copy locations"));
        assert_eq!(
            list.copy_text(CopyKind::Locations, &source).unwrap(),
            "/first tree/src/a.rs:12:3\r\n/second/src/a.rs:42"
        );
        assert_eq!(
            list.copy_text(CopyKind::Plain, &Source::Demo).unwrap(),
            "src/a.rs\r\nsrc/a.rs"
        );
    }

    #[test]
    fn hint_insert_legend_requires_safe_arguments_and_writable_input() {
        let source = ssh_source();
        let mut list = hint_list("/tmp/x /tmp/y https://example.org");
        assert!(!list.instructions(true, false).contains("I insert"));
        list.select(&source, 0);
        assert!(!list.instructions(false, false).contains("I insert"));
        assert!(list.instructions(true, false).contains("I insert argument"));
        assert!(!list.instructions(true, false).contains("F2 draft"));
        assert!(list.instructions(false, true).contains("F2 draft"));
        list.navigate(&source, 0x20, KeyModifiers::NONE);
        list.select(&source, 1);
        list.navigate(&source, 0x20, KeyModifiers::NONE);
        assert!(
            list.instructions(true, false)
                .contains("I insert arguments")
        );
        assert!(list.instructions(false, true).contains("F2 draft"));
        assert_eq!(
            list.join_text(CopyKind::Arguments, &source, ", ").unwrap(),
            "/tmp/x, /tmp/y"
        );
        list.select(&source, 2);
        list.navigate(&source, 0x20, KeyModifiers::NONE);
        assert!(!list.instructions(true, true).contains("F2 draft"));
        assert!(!list.instructions(true, false).contains("I insert"));
        list.entries[2].target = Target::Path(format!("/{}", "x".repeat(4096)));
        list.marked.clear();
        list.select(&source, 2);
        assert!(list.instructions(true, false).contains("Q copy argument"));
        assert!(!list.instructions(true, false).contains("I insert"));
        assert!(!list.instructions(true, true).contains("F2 draft"));
    }

    #[test]
    fn argument_copy_uses_each_command_directory_without_diagnostic_coordinates() {
        let mut list = hint_list(concat!(
            "\x1b]7;file://build/first%20tree\x07\x1b]133;C\x07src/a.rs:12:3\x1b]133;D;1\x07 ",
            "\x1b]7;file://build/second\x07\x1b]133;C\x07src/a.rs:42 src/a.rs:17\x1b]133;D;0\x07 ",
            "\x1b]7;file://build/current\x07https://example.org",
        ));
        let source = ssh_source();
        assert_eq!(list.copy_kind(0x51), None);
        list.select(&source, 0);
        assert_eq!(list.copy_kind(0x51), Some(CopyKind::Arguments));
        assert!(
            list.instructions(false, false)
                .contains("A copy location · Q copy argument")
        );
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            "'/first tree/src/a.rs'"
        );
        for i in [2, 0, 1] {
            list.select(&source, i);
            assert!(list.navigate(&source, 0x20, KeyModifiers::NONE));
        }
        list.backspace();
        assert_eq!(list.copy_kind(0x51), None);
        list.select(&source, 3);
        assert!(
            list.instructions(false, false)
                .contains("A copy locations · Q copy arguments")
        );
        let expected = "'/first tree/src/a.rs' /second/src/a.rs /second/src/a.rs";
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            expected
        );
        assert!(list.navigate(&source, 0x20, KeyModifiers::NONE));
        assert!(!list.instructions(false, false).contains("Q copy"));
        assert!(
            list.copy_text(CopyKind::Arguments, &source)
                .unwrap_err()
                .to_string()
                .contains("Hint d has no safe shell path")
        );
        assert_eq!(list.marked.len(), 4);
        assert!(list.navigate(&source, 0x20, KeyModifiers::NONE));
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            expected
        );
    }

    #[test]
    fn shell_arguments_reject_unknown_bases_raw_patterns_and_hidden_characters() {
        let mut list = hint_list("/tmp/a.rs main.rs:10");
        let source = ssh_source();
        list.marked.extend([0, 1]);
        assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
        for text in ["ticket-1", "https://example.org/file"] {
            list.entries[1].target = Target::Pattern {
                name: "Item".into(),
                text: text.into(),
            };
            assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
        }
        for path in ["/tmp/b\nc", "/tmp/a\u{202e}.rs", "/tmp/\u{200b}b"] {
            list.entries[1].target = Target::Path(path.into());
            assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
        }
        list.entries[1].target = Target::Pattern {
            name: "File".into(),
            text: "/tmp/O'Brien $(test).rs".into(),
        };
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            r"/tmp/a.rs '/tmp/O'\''Brien $(test).rs'"
        );
        // Quotes, escapes and the separating space all count towards the cap.
        list.entries[1].target =
            Target::Path(format!("/{}", "'".repeat(w11term::clipboard::MAX_TEXT / 4)));
        assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
        assert!(list.copy_text(CopyKind::Plain, &source).is_ok());
    }

    fn local_source(executable: &str, args: &[&str]) -> Source {
        Source::Local(
            serde_json::from_value(serde_json::json!({
                "executable": executable, "args": args,
            }))
            .unwrap(),
        )
    }

    #[test]
    fn shell_arguments_use_only_unambiguous_powershell_launches() {
        let mut list = hint_list("\x1b]7;file:///C:/Build%20%26%20Test\x07\"O'Brien.rs\":31:2");
        for source in [
            local_source("pwsh", &["-NoProfile"]),
            local_source("powershell.exe", &[]),
        ] {
            list.select(&source, 0);
            assert!(list.instructions(false, false).contains("Q copy argument"));
            assert_eq!(
                list.copy_text(CopyKind::Arguments, &source).unwrap(),
                r"'C:\Build & Test\O''Brien.rs'"
            );
        }
        for source in [
            local_source("cmd.exe", &[]),
            local_source("pwsh.exe", &["-Command", "cmd.exe"]),
            local_source("wsl.exe", &["-d", "Ubuntu", "--exec", "sh"]),
        ] {
            list.select(&source, 0);
            assert!(!list.instructions(false, false).contains("Q copy"));
            assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
            assert_eq!(
                list.copy_text(CopyKind::Locations, &source).unwrap(),
                r"C:\Build & Test\O'Brien.rs:31:2"
            );
        }
        let source = local_source("powershell.exe", &[]);
        list.entries[0].target = Target::Path("C:\\Build\\O'Brien\u{2019}s.rs".into());
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            r"('C:\Build\O''Brien'+[char]0x2019+'s.rs')"
        );
        list.entries[0].target = Target::Path("C:\\a\u{2066}b.rs".into());
        assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
    }

    #[test]
    fn wsl_arguments_require_a_linux_path_in_the_named_distribution() {
        let source = local_source("wsl.exe", &["-d", "Ubuntu"]);
        let mut list = hint_list(concat!(
            "\x1b]7;file://wsl.localhost/Ubuntu/dev%20dir\x07\x1b]133;C\x07src/a.rs:18\x1b]133;D;0\x07 ",
            "\x1b]7;file://wsl.localhost/Debian/elsewhere\x07\x1b]133;C\x07src/a.rs\x1b]133;D;0\x07 ",
            "\x1b]7;file:///C:/work\x07src/a.rs C:\\work\\a.rs /etc/hosts",
        ));
        list.select(&source, 0);
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            "'/dev dir/src/a.rs'"
        );
        for index in [1, 2, 3] {
            list.select(&source, index);
            assert!(list.copy_text(CopyKind::Arguments, &source).is_err());
            assert!(!list.instructions(false, false).contains("Q copy"));
        }
        list.select(&source, 4);
        assert_eq!(
            list.copy_text(CopyKind::Arguments, &source).unwrap(),
            "/etc/hosts"
        );
    }

    #[test]
    fn copy_locations_requires_a_known_base_only_for_relative_paths() {
        let source = ssh_source();
        let mut list = hint_list("main.rs:23 /boot.log:8 /tmp/file.txt");
        list.marked.extend([0, 1, 2]);
        assert!(list.copy_text(CopyKind::Locations, &source).is_err());
        list.marked.remove(&0);
        assert_eq!(
            list.copy_text(CopyKind::Locations, &source).unwrap(),
            "/boot.log:8\r\n/tmp/file.txt"
        );
        list.entries[1].target =
            Target::Path(format!("/{}", "x".repeat(w11term::clipboard::MAX_TEXT - 1)));
        list.marked.remove(&2);
        assert!(
            list.copy_text(CopyKind::Locations, &source).is_err(),
            "coordinates count toward the clipboard limit"
        );
    }

    #[test]
    fn copy_locations_resolves_native_and_wsl_build_paths_without_opening_explorer() {
        let list = hint_list("src/main.rs:14:2");
        let native = HintBackend::Local(Some(r"C:\work".into()));
        let linux = HintBackend::Wsl {
            executable: "wsl.exe".into(),
            distribution: "Ubuntu".into(),
            directory: Some("/work".into()),
        };
        assert_eq!(
            native.location(&list.entries[0]).as_deref(),
            Some(r"C:\work\src\main.rs:14:2")
        );
        assert_eq!(
            linux.location(&list.entries[0]).as_deref(),
            Some("/work/src/main.rs:14:2")
        );
    }

    #[test]
    fn ssh_hints_follow_individual_commands_sharing_a_row_and_unmarked_text() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(concat!(
            "\x1b]7;file://build/first%20tree\x07\x1b]133;C\x07src/a.rs:12:3\x1b]133;D;1\x07 ",
            "\x1b]7;file://build/second\x07\x1b]133;C\x07src/a.rs:42\x1b]133;D;0\x07 ",
            "\x1b]7;file://build/current\x07src/a.rs",
        ));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        term.advance_bytes(b"\x1b]7;file://build/later\x07");
        let entries = hints::viewport(&frame, true);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].position.unwrap().to_string(), "12:3");
        for (hint, expected) in
            entries
                .iter()
                .zip(["/first tree/src", "/second/src", "/current/src"])
        {
            assert_eq!(
                ssh_file(&frame, hint),
                Some((expected.into(), "a.rs".into()))
            );
        }
    }

    #[test]
    fn ssh_hints_never_replace_a_missing_or_invalid_command_directory_with_the_current_one() {
        for report in [
            "",
            "\x1b]7;file://other/old\x07",
            "\x1b]7;file://build/a%2Fb\x07",
        ] {
            let (tx, _) = tokio::sync::mpsc::unbounded_channel();
            let mut term = w11term::terminal::create(Default::default(), tx);
            term.advance_bytes(report);
            term.advance_bytes(
                b"\x1b]133;C\x07src/a.rs /etc/hosts\x1b]133;D;0\x07\x1b]7;file://build/new\x07",
            );
            let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
            let entries = hints::viewport(&frame, true);
            assert_eq!(entries.len(), 2);
            assert_eq!(ssh_file(&frame, &entries[0]), None);
            assert_eq!(
                ssh_file(&frame, &entries[1]),
                Some(("/etc".into(), "hosts".into()))
            );
        }
    }

    #[test]
    fn ssh_hints_do_not_rebase_old_output_after_history_eviction_or_reconnect() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(
            b"\x1b]7;file://build/old\x07\x1b]133;C\x07src/a.rs\r\n\x1b]133;D;0\x07",
        );
        term.advance_bytes(b"\x1b]7;file://build/new\x07");
        for _ in 0..64 {
            term.advance_bytes(b"\x1b]133;C\x07ok\r\n\x1b]133;D;0\x07");
        }
        let frame = Snapshot::capture(&term, None, 1, usize::MAX, String::new(), 0);
        assert_eq!(ssh_file(&frame, &hints::viewport(&frame, true)[0]), None);
        term.reset_connection();
        term.advance_bytes(b"\x1b]7;file://build/another\x07src/b.rs");
        let mut frame = Snapshot::capture(&term, None, 2, usize::MAX, String::new(), 0);
        frame.connection_generation = 2;
        assert_eq!(ssh_file(&frame, &hints::viewport(&frame, true)[0]), None);
        let mut live = Snapshot::capture(&term, None, 2, 0, String::new(), 0);
        live.connection_generation = 2;
        assert_eq!(
            ssh_file(&live, &hints::viewport(&live, true)[0]),
            Some(("/another/src".into(), "b.rs".into()))
        );
    }

    #[test]
    fn local_hints_resolve_identical_paths_against_each_completed_command() {
        let source = Source::Local(
            serde_json::from_value(serde_json::json!({
                "executable": "powershell.exe"
            }))
            .unwrap(),
        );
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(concat!(
            "\x1b]133;C\x07src/a.rs:1\x1b]133;D;1\x07 ",
            "\x1b]7;file:///C:/first%20tree\x07\x1b]133;C\x07src/a.rs:2\x1b]133;D;1\x07 ",
            "\x1b]7;file:///D:/second\x07\x1b]133;C\x07src/a.rs:3\x1b]133;D;0\x07 ",
            "\x1b]7;file:///C:/current\x07src/a.rs",
        ));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let entries = hints::viewport(&frame, true);
        assert_eq!(entries.len(), 4);
        let resolve =
            |hint: &Hint| HintBackend::for_hint(&source, &frame, hint).resolve(&hint.target);
        assert!(resolve(&entries[0]).is_none());
        for (hint, expected) in entries[1..].iter().zip([
            r"C:\first tree\src\a.rs",
            r"D:\second\src\a.rs",
            r"C:\current\src\a.rs",
        ]) {
            assert!(matches!(resolve(hint),
                Some(Reveal::Explorer(ExplorerReveal::Location(explorer::Location::Drive(path))))
                if path == Path::new(expected)
            ));
        }
    }

    #[test]
    fn wsl_hints_check_the_original_distribution_even_after_changing_directory() {
        let source = Source::Local(
            serde_json::from_value(serde_json::json!({
                "executable": "wsl.exe", "args": ["-d", "Ubuntu"]
            }))
            .unwrap(),
        );
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let mut term = w11term::terminal::create(Default::default(), tx);
        term.advance_bytes(concat!(
            "\x1b]7;file://wsl.localhost/Debian/project\x07\x1b]133;C\x07src/a.rs\x1b]133;D;0\x07 ",
            "\x1b]7;file://wsl.localhost/Ubuntu/first%20tree\x07\x1b]133;C\x07src/a.rs\x1b]133;D;0\x07 ",
            "\x1b]7;file://wsl.localhost/Ubuntu/second\x07src/a.rs",
        ));
        let frame = Snapshot::capture(&term, None, 1, 0, String::new(), 0);
        let entries = hints::viewport(&frame, true);
        assert_eq!(entries.len(), 3);
        let resolve =
            |hint: &Hint| HintBackend::for_hint(&source, &frame, hint).resolve(&hint.target);
        assert!(resolve(&entries[0]).is_none());
        for (hint, expected) in entries[1..].iter().zip(["/first tree", "/second"]) {
            assert!(matches!(resolve(hint),
                Some(Reveal::Explorer(ExplorerReveal::Wsl { distribution, directory: Some(directory), path, .. }))
                if distribution == "Ubuntu" && directory == expected && path == "./src/a.rs"
            ));
        }
    }

    #[test]
    fn wsl_hint_paths_use_the_captured_distribution_and_directory() {
        let backend = HintBackend::Wsl {
            executable: r"C:\Windows\System32\wsl.exe".into(),
            distribution: "QA Linux".into(),
            directory: Some("/home/dev/build tree".into()),
        };
        let path = |text: &str| Target::Path(text.into());
        assert!(matches!(
            backend.resolve(&path("../src/main.rs")),
            Some(Reveal::Explorer(ExplorerReveal::Wsl {
                executable, distribution, directory: Some(directory), path,
            })) if executable == Path::new(r"C:\Windows\System32\wsl.exe")
                && distribution == "QA Linux" && directory == "/home/dev/build tree"
                && path == "./../src/main.rs"
        ));
        assert!(matches!(
            backend.resolve(&path("/home/dev/main.rs")),
            Some(Reveal::Explorer(ExplorerReveal::Wsl { directory: None, path, .. }))
                if path == "/home/dev/main.rs"
        ));
        assert!(matches!(
            backend.resolve(&path("-a/file.txt")),
            Some(Reveal::Explorer(ExplorerReveal::Wsl { path, .. })) if path == "./-a/file.txt"
        ));
        assert!(matches!(
            backend.resolve(&path(r"\\wsl$\QA Linux\home\dev\main.rs")),
            Some(Reveal::Explorer(ExplorerReveal::Location(explorer::Location::Wsl(path))))
                if path == Path::new(r"\\wsl.localhost\QA Linux\home\dev\main.rs")
        ));
        for invalid in [
            "//host/share",
            r"\\host\share",
            "~/file.txt",
            "/home/file\nnext",
        ] {
            assert!(backend.resolve(&path(invalid)).is_none(), "{invalid:?}");
        }
        let unreported = HintBackend::Wsl {
            executable: "wsl.exe".into(),
            distribution: "QA Linux".into(),
            directory: None,
        };
        assert!(unreported.resolve(&path("src/main.rs")).is_none());
        assert!(unreported.resolve(&path("/etc/profile")).is_some());
    }
    #[test]
    fn only_resolvable_ssh_file_hints_offer_text_preview_and_log_viewer() {
        let ssh = HintBackend::Ssh(Some("/var/log".into()));
        let file = Target::Path("service/error.log".into());
        let pattern = Target::Pattern {
            name: "Diagnostics".into(),
            text: "/tmp/build.log".into(),
        };
        for actions in [
            ssh.reveal_instruction(&file),
            HintBackend::Ssh(None).reveal_instruction(&pattern),
        ] {
            assert!(actions.contains("P preview text"));
            assert!(actions.contains("L open log"));
        }
        assert_eq!(
            ssh.reveal_instruction(&Target::Path("service/".into())),
            " · R reveal in SFTP"
        );
        assert_eq!(
            ssh.reveal_instruction(&Target::Url("https://example.org/app.log".into())),
            ""
        );
        assert_eq!(HintBackend::Ssh(None).reveal_instruction(&file), "");
        assert!(
            ssh.reveal_instruction(&Target::Path("build/map.PNG".into()))
                .contains("P preview image")
        );
        let local = HintBackend::Local(Some(PathBuf::from(r"C:\logs")));
        assert_eq!(
            local.reveal_instruction(&file),
            " · R reveal in File Explorer"
        );
    }

    #[test]
    fn path_actions_follow_the_pane_that_produced_the_text() {
        let local = HintBackend::Local(Some(PathBuf::from(r"C:\build")));
        let remote = HintBackend::Ssh(Some("/srv/build".into()));
        let path = Target::Pattern {
            name: "Source".into(),
            text: "src/main.rs".into(),
        };
        assert!(
            matches!(local.resolve(&path), Some(Reveal::Explorer(ExplorerReveal::Location(explorer::Location::Drive(p)))) if p == Path::new(r"C:\build\src\main.rs"))
        );
        assert!(
            matches!(remote.resolve(&path), Some(Reveal::Sftp(dir, Some(name))) if dir == "/srv/build/src" && name == "main.rs")
        );
        assert!(HintBackend::Other.resolve(&path).is_none());
        assert!(HintBackend::Local(None).resolve(&path).is_none());
        assert!(
            local
                .resolve(&Target::Path("/etc/profile".into()))
                .is_none()
        );
        assert!(
            remote
                .resolve(&Target::Path(r"C:\work\code.rs".into()))
                .is_none()
        );
        assert!(
            local
                .resolve(&Target::Url("https://example.org/a.rs".into()))
                .is_none()
        );
    }

    #[test]
    fn ssh_reveal_resolves_unix_paths_against_the_reported_directory() {
        assert_eq!(
            reveal_path("src/main.rs", Some("/home/a b")),
            Some(("/home/a b/src".into(), Some("main.rs".into())))
        );
        assert_eq!(
            reveal_path("/error.log", None),
            Some(("/".into(), Some("error.log".into())))
        );
        assert_eq!(
            reveal_path("../src/", Some("/build")),
            Some(("/build/../src/".into(), None))
        );
        for s in [
            "rel.txt",
            "~user/file",
            "//server/share",
            "C:\\foo.txt",
            "sftp://elsewhere/path",
        ] {
            assert!(reveal_path(s, None).is_none());
        }
    }
}
