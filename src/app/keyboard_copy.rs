use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use w11term::copy_mode::{CopyKey, CopyMode, WordAction, WordTarget};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Original,
    OneLine,
    Markdown,
}

impl Format {
    pub(super) fn key(self) -> CopyKey {
        match self {
            Self::Original => CopyKey::Copy,
            Self::OneLine => CopyKey::CopyOneLine,
            Self::Markdown => CopyKey::CopyMarkdown,
        }
    }

    pub(super) fn write(self, selection: &str, sequence: u32) -> anyhow::Result<()> {
        use std::borrow::Cow;
        let text = match self {
            Self::Original => Cow::Borrowed(selection),
            Self::Markdown => Cow::Owned(selection_markdown(selection)?),
            Self::OneLine => {
                let line = w11term::clipboard::join_lines(selection);
                anyhow::ensure!(!line.is_empty(), "Select some non-blank text to copy.");
                Cow::Owned(line)
            }
        };
        anyhow::ensure!(
            w11term::clipboard::try_write_if_sequence(&text, sequence)?,
            "Clipboard changed while copying the selection. Try again."
        );
        Ok(())
    }
}

pub(super) fn selection_markdown(selection: &str) -> anyhow::Result<String> {
    let mut block = String::new();
    // Selection line breaks separate rows. A final break therefore represents
    // one more selected blank row before the closing Markdown fence.
    if selection.ends_with('\n') {
        command_history::markdown_block(&mut block, &format!("{selection}\n"));
    } else {
        command_history::markdown_block(&mut block, selection);
    }
    anyhow::ensure!(
        block.len() <= w11term::clipboard::MAX_TEXT,
        "Markdown exceeds the 1 MiB clipboard limit. Select less text."
    );
    Ok(block)
}

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);
const MAX_QUEUED_KEYS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    SelectAll(u64),
    Match(u64),
    Bookmark(u64),
    Word(u64),
    AwaitingFrame(u64, WordTarget),
    Clipboard(u64),
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FindTarget {
    Pane,
    AllPanes,
}

pub(super) struct ActiveCopy {
    pub pane: TabId,
    pub state: CopyMode,
    match_lifetime: Arc<()>,
    pending: Option<Pending>,
    queued: VecDeque<CopyKey>,
    count: MotionCount,
    help_open: bool,
    find_origin: Option<(clipboard_paste::Origin, FindTarget)>,
    error: Option<String>,
}

#[derive(Default)]
struct MotionCount(u16);

impl MotionCount {
    // Consume digits in queue order. In particular a word lookup may still
    // be in flight when a user starts typing the next movement.
    fn read(&mut self, key: CopyKey) -> Option<(CopyKey, u16)> {
        match key {
            CopyKey::Digit(0) if self.0 == 0 => Some((CopyKey::Home, 1)),
            CopyKey::Digit(digit) => {
                if self.0 < 1000 && digit < 10 {
                    self.0 = self.0 * 10 + u16::from(digit);
                }
                None
            }
            CopyKey::Backspace => {
                self.0 /= 10;
                None
            }
            _ => Some((key, std::mem::take(&mut self.0).max(1))),
        }
    }
}

impl ActiveCopy {
    fn begin_clipboard(&mut self, request: u64) {
        self.pending = Some(Pending::Clipboard(request));
        self.queued.clear();
    }

    pub fn instructions(&self) -> String {
        if let Some(error) = &self.error {
            return error.clone();
        }
        if self.count.0 != 0 {
            return format!(
                "Copy mode · Count {} · Backspace edit · F1 help",
                self.count.0
            );
        }
        self.state.instructions()
    }

    pub fn overlay(&self, frame: &w11term::terminal::Snapshot) -> View {
        let mut text = self.instructions();
        if frame
            .scrollback_bookmarks
            .binary_search(&self.state.cursor.row)
            .is_ok()
        {
            text.push_str(" · Bookmarked");
        }
        let status = TextBlock::new()
            .font_size(13.0)
            .text_wrapping(TextWrapping::Wrap)
            .text(text);
        let body = if self.help_open {
            let shortcuts = [
                ("Move", "Arrows or h j k l · 3j down three rows"),
                (
                    "Words",
                    "w b e move · i select · Hold Shift for a whole field",
                ),
                (
                    "Scroll",
                    "Page Up/Down · g G first/last row · Home/End edges · Shift skips blanks",
                ),
                ("Jump", "[ ] outputs · { } failures · , . bookmarks"),
                ("Retrace", "Ctrl+O or - back · Ctrl+I or = forward"),
                (
                    "Pairs",
                    "% or t jump · u brackets · q quotes · Shift includes delimiters",
                ),
                ("Mark", "m add or remove a bookmark at the copy cursor"),
                (
                    "Find",
                    "* / # search selection or word · n next match · Shift+N previous",
                ),
                (
                    "Select",
                    "v characters · Shift+V rows · r rectangle · c command output",
                ),
                ("Adjust", "x swap ends · Repeat a selection key to clear"),
                (
                    "Copy",
                    "y or Enter copy · o one line · Shift+M Markdown · s save text",
                ),
                (
                    "Review",
                    "a analyze · f follow-up · p pin · d compare · F2 compose",
                ),
                ("Close", "F1 or ? hide help · Esc exit copy mode"),
            ];
            let rows = shortcuts.into_iter().map(|(label, keys)| {
                KeyedView::new(
                    label,
                    Grid::new()
                        .columns([GridLength::Pixel(58.0), GridLength::STAR])
                        .column_spacing(6.0)
                        .children((
                            TextBlock::new()
                                .font_size(13.0)
                                .foreground(Color::rgb(124, 204, 255))
                                .text(label),
                            TextBlock::new()
                                .grid_column(1)
                                .font_size(13.0)
                                .text_wrapping(TextWrapping::Wrap)
                                .text(keys),
                        )),
                )
            });
            ScrollViewer::new().max_height(300.0).content(
                StackPanel::new()
                    .spacing(8.0)
                    .children((status, StackPanel::new().spacing(5.0).keyed_children(rows))),
            )
        } else {
            status.into()
        };
        Border::new()
            .background(Color::rgb(28, 34, 41))
            .border_brush(Color::rgb(66, 82, 96))
            .border_thickness(1.0)
            .corner_radius(6.0)
            .margin(4.0)
            .padding(Thickness::new(10.0, 5.0, 10.0, 5.0))
            .horizontal_alignment(HorizontalAlignment::Left)
            .vertical_alignment(if self.state.cursor_in_lower_half() {
                VerticalAlignment::Top
            } else {
                VerticalAlignment::Bottom
            })
            .content(body)
    }

    fn enqueue(&mut self, key: CopyKey) -> bool {
        if self.find_origin.is_some() {
            return false;
        }
        if matches!(self.pending, Some(Pending::Clipboard(_) | Pending::Stopped)) {
            return false;
        }
        // Help is local to the overlay. It must never consume a pending
        // count, fill the motion queue or interrupt a word lookup.
        if key == CopyKey::Help {
            self.help_open = !self.help_open;
            return false;
        }
        self.help_open = false;
        if self.queued.len() == MAX_QUEUED_KEYS {
            // An incomplete selection must never be copied after dropping a key.
            self.queued.clear();
            self.pending = Some(Pending::Stopped);
            self.error = Some("Copy mode · Too many queued keys · Esc to start again".into());
            return false;
        }
        self.queued.push_back(key);
        self.pending.is_none()
    }
}

impl TerminalApp {
    pub(super) fn request_copy_mode_find(
        &mut self,
        target: FindTarget,
        ctx: &ComponentContext<Self>,
    ) -> bool {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active.as_mut() else {
            return false;
        };
        if Some(mode.pane) != self.tabs.active_id() {
            return false;
        }
        if mode.find_origin.is_some() {
            return true;
        }
        // Finish the motions already accepted before opening Find. Preserve the
        // intent across an earlier explicit Copy, which consumes the key queue.
        mode.find_origin = self.paste_origin().map(|origin| (origin, target));
        let pane = mode.pane;
        if mode.pending == Some(Pending::Stopped) {
            drop(active);
            self.finish_copy_or_find(pane, None, ctx);
        } else if mode.pending.is_none() {
            drop(active);
            self.drain_copy_keys(ctx);
        }
        true
    }

    pub(super) fn copy_mode_target(&self) -> Option<(TabId, &LiveTab)> {
        let id = self.tabs.active_id()?;
        let Page::Terminal(tab) = &self.tabs.get(id)?.page else {
            return None;
        };
        (!tab.find.open
            && tab.find_available()
            && !tab.files.entry_dialog_open()
            && !tab.files.filter_editing()
            && self.title_editor.is_none()
            && !self.clipboard.is_open())
        .then_some((id, tab))
    }

    pub(super) fn open_copy_mode(&mut self, keep_selection: bool) -> bool {
        self.close_hints();
        let Some((id, tab)) = self
            .copy_mode_target()
            .filter(|_| self.picker.is_none() && self.switcher.is_none())
        else {
            self.keyboard.set_copy_mode(false);
            return false;
        };
        let frame = tab.session.frames.load();
        if self.copy_mode.borrow().is_some() {
            return true;
        }
        let mode = tab
            .selection
            .borrow()
            .as_ref()
            .filter(|_| keep_selection)
            .and_then(|selection| CopyMode::from_selection(&frame, selection))
            .unwrap_or_else(|| CopyMode::new(&frame));
        self.start_copy_mode(id, tab, mode);
        true
    }

    pub(super) fn start_copy_mode(&self, id: TabId, tab: &LiveTab, state: CopyMode) {
        if state.top != tab.session.frames.load().first_stable_row {
            let _ = tab.session.input.send(Command::ScrollTo(state.top));
        }
        tab.selection.borrow_mut().take();
        self.keyboard.set_selection(false);
        *self.copy_mode.borrow_mut() = Some(ActiveCopy {
            pane: id,
            state,
            match_lifetime: Arc::new(()),
            pending: None,
            queued: VecDeque::new(),
            count: MotionCount::default(),
            help_open: false,
            find_origin: None,
            error: None,
        });
        self.keyboard.set_copy_mode(true);
        tab.surface.invalidator.invalidate();
    }

    pub(super) fn select_all(
        &mut self,
        origin: Option<clipboard_paste::Origin>,
        ctx: &ComponentContext<Self>,
    ) {
        if origin.is_none() || self.paste_origin() != origin {
            // A pane switch can overtake a queued shortcut. Release its input
            // capture without changing an overlay already open on the new pane.
            if self.copy_mode.borrow().is_none() && self.hints.borrow().is_none() {
                self.keyboard.set_copy_mode(false);
            }
            return;
        }
        if !self.open_copy_mode(false) {
            return;
        }
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active.as_mut() else { return };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(mode.pane)
        else {
            return;
        };
        if mode.find_origin.is_some()
            || matches!(
                mode.pending,
                Some(Pending::Clipboard(_) | Pending::SelectAll(_))
            )
        {
            return;
        }
        let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
        mode.pending = Some(Pending::SelectAll(request));
        mode.state.begin_jump(&tab.session.frames.load());
        mode.help_open = false;
        mode.queued.clear();
        mode.count = MotionCount::default();
        mode.error = None;
        let (reply, result) = tokio::sync::oneshot::channel();
        let _ = tab.session.input.send(Command::SelectAll {
            screen: mode.state.screen,
            reply,
        });
        let id = mode.pane;
        ctx.spawn_background_with_rejection(
            move |_| {
                Message::SelectAllResult(
                    id,
                    request,
                    result
                        .blocking_recv()
                        .unwrap_or(Err("Pane closed before selecting")),
                )
            },
            Message::SelectAllResult(id, request, Err("Unable to receive the selection")),
        );
    }

    pub(super) fn finish_select_all(
        &mut self,
        id: TabId,
        request: u64,
        result: Result<CopyMode, &'static str>,
        ctx: &ComponentContext<Self>,
    ) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active
            .as_mut()
            .filter(|m| m.pane == id && m.pending == Some(Pending::SelectAll(request)))
        else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        if self.tabs.active_id() != Some(id)
            || self.copy_mode_target().is_none()
            || mode.state.screen != (&*frame).into()
        {
            drop(active);
            self.finish_copy_or_find(id, None, ctx);
            return;
        }
        match result {
            Ok(selected) if selected.valid(&frame) => {
                mode.state.replace_with_all(selected, &frame);
                mode.pending = None;
            }
            outcome => {
                mode.state.cancel_jump();
                let requested_find = mode.find_origin.is_some();
                mode.pending = Some(Pending::Stopped);
                mode.queued.clear();
                let reason = outcome
                    .err()
                    .unwrap_or("The terminal changed while selecting");
                mode.error = Some(format!("Copy mode · {reason} · Esc cancel"));
                if requested_find {
                    drop(active);
                    self.finish_copy_or_find(id, None, ctx);
                    return;
                }
            }
        }
        tab.surface.invalidator.invalidate();
        if mode.find_origin.is_some() || !mode.queued.is_empty() {
            drop(active);
            self.drain_copy_keys(ctx);
        }
    }

    pub(super) fn close_copy_mode(&mut self) {
        let Some(mode) = self.copy_mode.borrow_mut().take() else {
            return;
        };
        self.header.borrow_mut().take();
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(mode.pane)
        {
            if mode.state.screen == (&*tab.session.frames.load()).into() {
                let restore = mode
                    .state
                    .original_top
                    .map_or(Command::ScrollEdge(false), Command::ScrollTo);
                let _ = tab.session.input.send(restore);
            }
            tab.surface.invalidator.invalidate();
        }
        self.keyboard.set_copy_mode(false);
    }

    fn finish_copy_or_find(
        &mut self,
        pane: TabId,
        selection: Option<w11term::interaction::FindSelection>,
        ctx: &ComponentContext<Self>,
    ) {
        let origin = self
            .copy_mode
            .borrow()
            .as_ref()
            .filter(|m| m.pane == pane)
            .and_then(|m| m.find_origin);
        if let Some((origin, target)) = origin
            && Find::same_origin(Some(origin), self.paste_origin())
            && self.copy_mode_target().is_some_and(|(id, _)| id == pane)
        {
            match target {
                FindTarget::Pane => self.show_find(false, None, selection, ctx),
                FindTarget::AllPanes => self.show_text_picker(selection, ctx),
            }
        } else {
            self.close_copy_mode();
        }
    }

    pub(super) fn refresh_copy_mode(&mut self, id: TabId, ctx: &ComponentContext<Self>) {
        let active = self.copy_mode.borrow();
        let Some(mode) = active.as_ref().filter(|m| m.pane == id) else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(id)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        if frame.prompt.is_none() && mode.state.valid(&frame) {
            if let Some(Pending::AwaitingFrame(request, target)) = mode.pending {
                drop(active);
                self.finish_copy_word(id, request, Some(target), ctx);
                return;
            }
            let top = mode.state.top.max(frame.oldest_stable_row);
            if top != frame.first_stable_row {
                let _ = tab.session.input.send(Command::ScrollTo(top));
            } else if mode.pending.is_none()
                && (mode.find_origin.is_some() || !mode.queued.is_empty())
            {
                drop(active);
                self.drain_copy_keys(ctx);
            }
            return;
        }
        drop(active);
        self.finish_copy_or_find(id, None, ctx);
    }

    pub(super) fn copy_key(&mut self, key: CopyKey, ctx: &ComponentContext<Self>) {
        if key == CopyKey::Cancel {
            self.close_copy_mode();
            return;
        }
        let ready = self
            .copy_mode
            .borrow_mut()
            .as_mut()
            .is_some_and(|m| m.enqueue(key));
        if ready {
            self.drain_copy_keys(ctx);
        }
    }

    fn drain_copy_keys(&mut self, ctx: &ComponentContext<Self>) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active.as_mut() else { return };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(mode.pane)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        if frame.prompt.is_some() || !mode.state.valid(&frame) {
            let pane = mode.pane;
            drop(active);
            self.finish_copy_or_find(pane, None, ctx);
            return;
        }
        mode.error = None;
        let previous = mode.state.top;
        let pane = mode.pane;
        while let Some(key) = mode.queued.pop_front() {
            // A queued motion can have requested a different viewport.
            // refresh_copy_mode drains the queue once those rows arrive.
            if key == CopyKey::Compose
                && mode.state.top.max(frame.oldest_stable_row) != frame.first_stable_row
            {
                mode.queued.push_front(key);
                break;
            }
            // Wait for the actual row to skip wide graphemes or check the
            // bookmark revision. Keep the count until the key is consumed.
            if matches!(
                key,
                CopyKey::Left
                    | CopyKey::Right
                    | CopyKey::FirstText
                    | CopyKey::LastText
                    | CopyKey::ToggleBookmark
            ) && !(frame.first_stable_row..frame.first_stable_row + frame.rows.len() as isize)
                .contains(&mode.state.cursor.row)
            {
                // Select All preserves the viewport, so its active end
                // may still be offscreen even with no scroll in flight.
                mode.state.reveal_cursor(&frame);
                mode.queued.push_front(key);
                break;
            }
            let Some((key, count)) = mode.count.read(key) else {
                continue;
            };
            match key {
                CopyKey::History { forward } => {
                    if !mode.state.retrace(forward, count, &frame) {
                        mode.queued.clear();
                        mode.error = Some(
                            if forward {
                                "Copy mode · No newer jump"
                            } else {
                                "Copy mode · No earlier jump"
                            }
                            .into(),
                        );
                        if mode.find_origin.is_some() {
                            drop(active);
                            self.finish_copy_or_find(pane, None, ctx);
                            return;
                        }
                        break;
                    }
                }
                CopyKey::ToggleBookmark => {
                    let Some(target) = frame.copy_bookmark_target(mode.state.cursor) else {
                        mode.error = Some(
                            if frame.alternate {
                                "Copy mode · Bookmarks require the primary screen"
                            } else {
                                "Copy mode · Multiple bookmarks on this row · Use bookmark search"
                            }
                            .into(),
                        );
                        continue;
                    };
                    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
                    mode.pending = Some(Pending::Bookmark(request));
                    let (reply, result) = tokio::sync::oneshot::channel();
                    let _ = tab
                        .session
                        .input
                        .send(Command::ToggleCopyBookmark(target, reply));
                    ctx.spawn_background_with_rejection(
                        move |_| {
                            Message::CopyMarkResult(
                                pane,
                                request,
                                result.blocking_recv().unwrap_or(false),
                            )
                        },
                        Message::CopyMarkResult(pane, request, false),
                    );
                    break;
                }
                CopyKey::FindMatch { previous } | CopyKey::Occurrence { previous } => {
                    let from = match mode.state.match_lookup(
                        matches!(key, CopyKey::Occurrence { .. }),
                        &frame,
                        || {
                            self.appearance
                                .read()
                                .unwrap()
                                .interaction
                                .word_delimiters
                                .clone()
                        },
                    ) {
                        Ok(from) => from,
                        Err(reason) => {
                            mode.error = Some(format!("Copy mode · {reason}"));
                            mode.queued.clear();
                            break;
                        }
                    };
                    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
                    mode.pending = Some(Pending::Match(request));
                    mode.state.begin_jump(&frame);
                    let (reply, result) = tokio::sync::oneshot::channel();
                    let count = count as isize;
                    let _ = tab.session.input.send(Command::StepCopyMatch {
                        screen: mode.state.screen,
                        lifetime: Arc::downgrade(&mode.match_lifetime),
                        from,
                        direction: if previous { -count } else { count },
                        reply,
                    });
                    ctx.spawn_background_with_rejection(
                        move |_| {
                            Message::CopyMatchResult(
                                pane,
                                request,
                                result.blocking_recv().unwrap_or(Err("Search interrupted")),
                            )
                        },
                        Message::CopyMatchResult(pane, request, Err("Search unavailable")),
                    );
                    break;
                }
                CopyKey::Word(_)
                | CopyKey::Field(_)
                | CopyKey::SelectWord { .. }
                | CopyKey::MatchBracket
                | CopyKey::SelectPair { .. }
                | CopyKey::SelectQuote { .. } => {
                    let action = match key {
                        CopyKey::Word(motion) | CopyKey::Field(motion) => WordAction::Move(motion),
                        CopyKey::MatchBracket => WordAction::MatchBracket,
                        CopyKey::SelectPair { around } => WordAction::SelectPair { around },
                        CopyKey::SelectQuote { around } => WordAction::SelectQuote { around },
                        _ => WordAction::Select,
                    };
                    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
                    mode.pending = Some(Pending::Word(request));
                    if key == CopyKey::MatchBracket {
                        mode.state.begin_jump(&frame);
                    }
                    let (reply, result) = tokio::sync::oneshot::channel();
                    let _ = tab.session.input.send(Command::CopyWord {
                        screen: mode.state.screen,
                        cursor: mode.state.cursor,
                        action,
                        count,
                        delimiters: if matches!(
                            key,
                            CopyKey::Word(_) | CopyKey::SelectWord { field: false }
                        ) {
                            self.appearance
                                .read()
                                .unwrap()
                                .interaction
                                .word_delimiters
                                .clone()
                        } else {
                            String::new()
                        },
                        reply,
                    });
                    ctx.spawn_background_with_rejection(
                        move |_| {
                            Message::CopyWordResult(
                                pane,
                                request,
                                result.blocking_recv().ok().flatten(),
                            )
                        },
                        Message::CopyWordResult(pane, request, None),
                    );
                    break;
                }
                CopyKey::SelectOutput => {
                    if !mode.state.select_output(&frame) {
                        mode.error = Some(
                            "Copy mode · No intact command output here · Requires OSC 133".into(),
                        );
                    }
                }
                CopyKey::Compose => {
                    let Some(selection) = mode.state.selection() else {
                        mode.error = Some("Copy mode · Select a command first".into());
                        continue;
                    };
                    // Opening the picker restores the old viewport. Capture
                    // the exact cells first, after all queued motions.
                    match self.copy_draft_line(pane, selection, &frame) {
                        Ok((origin, line)) => {
                            drop(active);
                            self.open_seeded_draft(origin, line, ctx);
                            return;
                        }
                        Err(reason) => mode.error = Some(format!("Copy mode · {reason}")),
                    }
                }
                CopyKey::Analyze | CopyKey::FollowUp => {
                    if mode.state.selection().is_none() {
                        mode.error = Some("Copy mode · Select text before opening Analysis".into());
                        continue;
                    }
                    if self.tabs.active_id() != Some(pane)
                        || self
                            .paste_origin()
                            .is_none_or(|o| o.connection != frame.connection_generation)
                    {
                        return;
                    }
                    if !self.can_start_analysis() {
                        mode.error =
                            Some("Copy mode · Finish the current review or dialog first".into());
                        continue;
                    }
                    let action = if key == CopyKey::FollowUp {
                        let Some(target) = self.terminal_text_follow_up() else {
                            mode.error = Some(
                                "Copy mode · No available follow-up for this pane · Press a to analyze"
                                    .into(),
                            );
                            continue;
                        };
                        openrouter_assistance::Action::AttachSelected(target)
                    } else {
                        openrouter_assistance::Action::Show(w11term::openrouter::Task::Explain)
                    };
                    // Dispatch synchronously: capture from the original pane
                    // before activating the analysis tab clears copy mode.
                    drop(active);
                    self.update(Message::OpenRouter(action), ctx);
                    return;
                }
                CopyKey::PinText | CopyKey::CompareText | CopyKey::SaveText => {
                    if mode.state.selection().is_none() {
                        mode.error = Some("Select text with v, Shift+V or r first.".into());
                        continue;
                    }
                    if self.tabs.active_id() != Some(pane) {
                        return;
                    }
                    if self.export.pending.is_some() {
                        mode.error =
                            Some("An export is in progress. Try again when it finishes.".into());
                        continue;
                    }
                    let Some(origin) = self
                        .paste_origin()
                        .filter(|origin| origin.connection == frame.connection_generation)
                    else {
                        return;
                    };
                    match self.pane_text.selection_request(origin, key) {
                        Ok(request) => {
                            drop(active);
                            self.capture_pane_text_action(request, ctx);
                            return;
                        }
                        Err(reason) => mode.error = Some(reason.into()),
                    }
                }
                CopyKey::Copy | CopyKey::CopyOneLine | CopyKey::CopyMarkdown => {
                    let format = match key {
                        CopyKey::CopyMarkdown => Format::Markdown,
                        CopyKey::CopyOneLine => Format::OneLine,
                        _ => Format::Original,
                    };
                    let Some(selection) = mode.state.selection() else {
                        continue;
                    };
                    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
                    mode.begin_clipboard(request);
                    // Scrollback capture is asynchronous. A newer copy takes precedence.
                    let sequence = w11term::clipboard::sequence();
                    let (reply, rx) = tokio::sync::oneshot::channel();
                    let _ = tab.session.input.send(Command::CopyRange {
                        screen: mode.state.screen,
                        selection,
                        trim_block: self
                            .appearance
                            .read()
                            .unwrap()
                            .interaction
                            .trim_block_selection,
                        reply,
                    });
                    ctx.spawn_background_with_rejection(
                        move |_| {
                            let result = rx
                                .blocking_recv()
                                .unwrap_or(Err("Pane closed before copying"))
                                .map_err(str::to_owned)
                                .and_then(|s| {
                                    format.write(&s, sequence).map_err(|e| e.to_string())
                                });
                            Message::CopyResult(pane, request, result)
                        },
                        Message::CopyResult(
                            pane,
                            request,
                            Err("Unable to receive the copied text".into()),
                        ),
                    );
                    break;
                }
                _ => {
                    let before = mode.state.cursor.row;
                    mode.state.navigate_by(key, count, &frame);
                    if let CopyKey::Jump { mark, previous } = key
                        && mode.state.cursor.row == before
                    {
                        mode.error = Some(format!(
                            "Copy mode · {} · Esc exit",
                            mark.unavailable(previous)
                        ));
                    }
                }
            }
        }
        if mode.find_origin.is_some() && mode.pending.is_none() && mode.queued.is_empty() {
            let selection = mode.state.selection().and_then(|s| s.find_target(&frame));
            drop(active);
            self.finish_copy_or_find(pane, selection, ctx);
            return;
        }
        if mode.state.top != previous {
            let _ = tab.session.input.send(Command::ScrollTo(mode.state.top));
        }
        tab.surface.invalidator.invalidate();
    }

    pub(super) fn finish_copy_mark(
        &mut self,
        pane: TabId,
        request: u64,
        changed: bool,
        ctx: &ComponentContext<Self>,
    ) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active
            .as_mut()
            .filter(|m| m.pane == pane && m.pending == Some(Pending::Bookmark(request)))
        else {
            return;
        };
        mode.pending = None;
        if !changed {
            mode.queued.clear();
            mode.error = Some(
                "Copy mode · Could not change the bookmark · Check the row and bookmark limit"
                    .into(),
            );
        }
        if mode.find_origin.is_some() || !mode.queued.is_empty() {
            drop(active);
            self.drain_copy_keys(ctx);
        }
    }

    pub(super) fn finish_copy_match(
        &mut self,
        pane: TabId,
        request: u64,
        hit: Result<w11term::search::CopyMatch, &'static str>,
        ctx: &ComponentContext<Self>,
    ) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active
            .as_mut()
            .filter(|m| m.pane == pane && m.pending == Some(Pending::Match(request)))
        else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(pane)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        let previous = mode.state.top;
        mode.pending = None;
        if let Err(reason) = hit.and_then(|hit| {
            (self.tabs.active_id() == Some(pane) && mode.state.select_match(hit, &frame))
                .then_some(())
                .ok_or("Terminal changed · Try again")
        }) {
            // Never let a queued copy, save or analysis use the old selection.
            mode.state.cancel_jump();
            mode.queued.clear();
            mode.error = Some(format!("Copy mode · {reason}"));
            if mode.find_origin.is_some() {
                drop(active);
                self.finish_copy_or_find(pane, None, ctx);
            }
            return;
        }
        if mode.state.top != previous {
            let _ = tab.session.input.send(Command::ScrollTo(mode.state.top));
        }
        tab.surface.invalidator.invalidate();
        if mode.find_origin.is_some() || !mode.queued.is_empty() {
            drop(active);
            self.drain_copy_keys(ctx);
        }
    }

    pub(super) fn finish_copy_word(
        &mut self,
        pane: TabId,
        request: u64,
        target: Option<WordTarget>,
        ctx: &ComponentContext<Self>,
    ) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active.as_mut().filter(|m| {
            m.pane == pane
                && matches!(m.pending,
                Some(Pending::Word(id) | Pending::AwaitingFrame(id, _)) if id == request)
        }) else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get(pane)
        else {
            return;
        };
        let frame = tab.session.frames.load();
        let Some(target) = target.filter(|target| {
            let first = match target {
                WordTarget::Move(point) | WordTarget::Bracket(point) => point.row,
                WordTarget::Select { start, .. } => start.row,
                WordTarget::NoSelection(_) | WordTarget::Unavailable(_) => mode.state.cursor.row,
            };
            frame.prompt.is_none() && mode.state.valid(&frame) && first >= frame.oldest_stable_row
        }) else {
            mode.state.cancel_jump();
            let requested_find = mode.find_origin.is_some();
            mode.queued.clear();
            mode.pending = Some(Pending::Stopped);
            mode.error =
                Some("Copy mode · Could not locate the text in this screen · Esc to exit".into());
            if requested_find {
                drop(active);
                self.finish_copy_or_find(pane, None, ctx);
            }
            return;
        };
        // The worker can have read output that WinUI has yet to paint. Wait for
        // its frame rather than clamping this destination to an unrelated row.
        let last = match target {
            WordTarget::Move(point) | WordTarget::Bracket(point) => point.row,
            WordTarget::Select { end, .. } => end.row,
            WordTarget::NoSelection(_) | WordTarget::Unavailable(_) => mode.state.cursor.row,
        };
        if last >= frame.first_stable_row + frame.scroll_offset as isize + frame.rows.len() as isize
        {
            mode.pending = Some(Pending::AwaitingFrame(request, target));
            return;
        }
        mode.pending = None;
        let previous = mode.state.top;
        mode.state.apply_word_target(target, &frame);
        if let WordTarget::NoSelection(reason) | WordTarget::Unavailable(reason) = target {
            mode.state.cancel_jump();
            tab.surface.invalidator.invalidate();
            // Don't let queued copy, review or Find use the previous range.
            mode.queued.clear();
            mode.error = Some(format!("Copy mode · {reason}"));
            if mode.find_origin.is_some() {
                drop(active);
                self.finish_copy_or_find(pane, None, ctx);
            }
            return;
        }
        if mode.state.top != previous {
            let _ = tab.session.input.send(Command::ScrollTo(mode.state.top));
        }
        tab.surface.invalidator.invalidate();
        if mode.find_origin.is_some() || !mode.queued.is_empty() {
            drop(active);
            self.drain_copy_keys(ctx);
        }
    }

    pub(super) fn finish_keyboard_copy(
        &mut self,
        pane: TabId,
        request: u64,
        result: Result<(), String>,
        ctx: &ComponentContext<Self>,
    ) {
        let mut active = self.copy_mode.borrow_mut();
        let Some(mode) = active
            .as_mut()
            .filter(|m| m.pane == pane && m.pending == Some(Pending::Clipboard(request)))
        else {
            return;
        };
        mode.pending = None;
        if mode.find_origin.is_some() {
            drop(active);
            self.finish_copy_or_find(pane, None, ctx);
        } else if let Err(e) = result {
            mode.error = Some(format!("Copy mode · {e} · Esc cancel"));
        } else {
            drop(active);
            self.close_copy_mode();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::terminal::Snapshot;

    #[test]
    fn selection_markdown_keeps_blank_rows_indent_and_rectangular_padding() {
        assert_eq!(Format::Markdown.key(), CopyKey::CopyMarkdown);
        assert_eq!(
            selection_markdown("  雪\r\n\r\n\tmiddle\r\n").unwrap(),
            "```text\n  雪\n\n\tmiddle\n\n```\n",
        );
        assert_eq!(
            selection_markdown("731\r\n42 \r\n8  ").unwrap(),
            "```text\n731\n42 \n8  \n```\n",
        );
    }

    #[test]
    fn selection_markdown_contains_only_one_safe_text_block() {
        use pulldown_cmark::{Event, Parser, Tag};
        let text = "``````\r\n# title\r\n![img](https://example.invalid/a)\r\n\u{202e}\x1b";
        let block = selection_markdown(text).unwrap();
        assert!(block.starts_with("```````text\n"));
        assert!(!block.contains(['\u{202e}', '\x1b', '\r']));
        let mut count = 0;
        for event in Parser::new(&block) {
            if let Event::Start(tag) = event {
                assert!(matches!(tag, Tag::CodeBlock(_)));
                count += 1;
            }
        }
        assert_eq!(count, 1);
    }

    #[test]
    fn selection_markdown_counts_fences_toward_the_clipboard_limit() {
        let max = w11term::clipboard::MAX_TEXT;
        let overhead = selection_markdown("x").unwrap().len() - 1;
        let mut text = "x".repeat(max - overhead);
        assert_eq!(selection_markdown(&text).unwrap().len(), max);
        text.push('x');
        assert!(selection_markdown(&text).is_err());
    }

    #[test]
    fn copy_mode_counts_are_editable_bounded_and_apply_to_one_key() {
        use CopyKey::*;
        let mut count = MotionCount::default();
        assert_eq!(count.read(Digit(0)), Some((Home, 1)));
        for digit in [1, 2, 3, 4, 5] {
            assert_eq!(count.read(Digit(digit)), None);
        }
        assert_eq!(count.0, 1234);
        assert_eq!(count.read(Backspace), None);
        assert_eq!(count.read(Digit(0)), None);
        assert_eq!(count.read(Down), Some((Down, 1230)));
        assert_eq!(count.read(Up), Some((Up, 1)));
        count.read(Digit(4));
        count.read(Backspace);
        assert_eq!(count.read(Digit(0)), Some((Home, 1)));
    }

    #[test]
    fn find_selected_text_after_a_word_and_copy_remembers_the_original_pane() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let mut mode = ActiveCopy {
            pane: 2,
            state: CopyMode::new(&frame),
            match_lifetime: Arc::new(()),
            pending: Some(Pending::Word(7)),
            queued: VecDeque::new(),
            count: MotionCount::default(),
            help_open: false,
            find_origin: None,
            error: None,
        };
        assert!(!mode.enqueue(CopyKey::Right));
        assert!(!mode.enqueue(CopyKey::Help));
        assert!(mode.help_open);
        assert_eq!(mode.queued.len(), 1);
        assert!(!mode.enqueue(CopyKey::Copy));
        assert!(!mode.help_open);
        let origin = clipboard_paste::Origin {
            pane: 2,
            group: 4,
            connection: 6,
        };
        mode.find_origin = Some((origin, FindTarget::AllPanes));
        assert!(!mode.enqueue(CopyKey::Left));
        assert_eq!(mode.queued.pop_front(), Some(CopyKey::Right));
        assert_eq!(mode.queued.pop_front(), Some(CopyKey::Copy));
        mode.begin_clipboard(8);
        assert_eq!(mode.find_origin, Some((origin, FindTarget::AllPanes)));
        assert!(mode.queued.is_empty());
    }

    #[test]
    fn overflowing_pending_word_keys_cannot_copy_a_partial_selection() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let mut mode = ActiveCopy {
            pane: 1,
            state: CopyMode::new(&frame),
            match_lifetime: Arc::new(()),
            pending: Some(Pending::Word(17)),
            queued: VecDeque::new(),
            count: MotionCount::default(),
            help_open: false,
            find_origin: None,
            error: None,
        };
        for _ in 0..MAX_QUEUED_KEYS {
            assert!(!mode.enqueue(CopyKey::Right));
        }
        assert!(!mode.enqueue(CopyKey::Copy));
        assert!(matches!(mode.pending, Some(Pending::Stopped)));
        assert!(mode.queued.is_empty());
        assert!(!mode.enqueue(CopyKey::Copy));
        assert!(mode.instructions().contains("Esc"));
    }
}
