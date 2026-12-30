use super::*;
use std::time::Instant;
use w11term::diagnostic_text::bytes;

/// The stream parser reports the cumulative, append-only answer. Batch just
/// the new UTF-8 bytes for the next UI tick, even if many events arrived.
pub(super) struct Updates {
    received: usize,
    delta: String,
    tick_queued: bool,
    last_text: Instant,
    quiet_seconds: u64,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            received: 0,
            delta: String::new(),
            tick_queued: false,
            last_text: Instant::now(),
            quiet_seconds: 0,
        }
    }
}

impl Updates {
    pub(super) fn receive(&mut self, answer: &str) {
        if answer.len() != self.received {
            self.delta.push_str(&answer[self.received..]);
            self.received = answer.len();
            self.last_text = Instant::now();
            self.quiet_seconds = 0;
        }
    }

    pub(super) fn queue_tick(&mut self) -> bool {
        self.queue_at(Instant::now())
    }

    // Reuse the preview timer. Only wake the reader on a delta or a new
    // ten-second bucket. Keepalives and usage events aren't answer text.
    fn queue_at(&mut self, now: Instant) -> bool {
        if self.tick_queued {
            return false;
        }
        let elapsed = now.saturating_duration_since(self.last_text).as_secs();
        let quiet = elapsed / 10 * 10;
        if self.delta.is_empty() && quiet == self.quiet_seconds {
            return false;
        }
        self.quiet_seconds = quiet;
        self.tick_queued = true;
        true
    }

    fn take(&mut self) -> Option<String> {
        self.tick_queued = false;
        (!self.delta.is_empty()).then(|| std::mem::take(&mut self.delta))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Completion {
    Ready,
    Limited,
}

#[derive(Clone, Copy)]
pub(super) enum ReplyNotice {
    Ready,
    Limited,
    Interrupted,
    Failed,
}

pub enum PartialAction {
    Source(bool),
    Copy,
}

pub enum Stop {
    Keep,
    Discard,
}

pub enum Read {
    More(usize),
    Format {
        paused_at: Option<usize>,
        formatted: bool,
    },
}

pub enum Recovery {
    Reopen,
    KeepWithDraft(bool),
    Discard,
}

// Keep one interrupted answer with its draft. Release the rendered view,
// search state and all callbacks while the draft is open.
pub(super) struct InterruptedReply {
    ticket: Arc<()>,
    pub(super) text: String,
    pub(super) reason: String,
    source: bool,
    pub(super) keep_with_draft: bool,
}

#[derive(Default)]
struct PartialReader {
    reason: String,
    source: bool,
    keep_with_draft: bool,
    formatted: std::cell::OnceCell<View>,
    feedback: Option<String>,
}

#[derive(Default)]
pub(super) struct Preview {
    text: String,
    quiet_seconds: u64,
    paused_at: Option<usize>,
    completion: Option<Completion>,
    // Only parse a frozen prefix, never the growing buffer on every tick.
    formatted: Option<Box<std::cell::OnceCell<View>>>,
    partial: Option<Box<PartialReader>>,
    pub(super) updates: Arc<std::sync::Mutex<Updates>>,
    end: ElementRef<Grid>,
    pub(super) find: Option<Box<find::Panel>>,
}

impl PageState {
    // Tab captions and accessibility names may be visible outside the
    // analysis page. Do not include model output, prompt or error details.
    pub(in crate::app) fn background_activity(&self) -> Option<taskbar::Activity> {
        use taskbar::ActivityKind;
        if let Some(checks) = self.check_tab_activity() {
            return Some(checks);
        }
        let (kind, label) = if let Some(pending) = &self.pending {
            let preview = pending.preview.as_ref()?;
            if preview.text.is_empty() || preview.quiet_seconds > 0 {
                (ActivityKind::Working, "Waiting for reply")
            } else {
                (ActivityKind::Working, "Receiving reply")
            }
        } else {
            match self.reply_notice? {
                ReplyNotice::Ready => (ActivityKind::Done, "Reply ready"),
                ReplyNotice::Limited => (ActivityKind::Error, "Reply limit reached"),
                ReplyNotice::Interrupted => (ActivityKind::Error, "Reply interrupted"),
                ReplyNotice::Failed => (ActivityKind::Error, "Request failed"),
            }
        };
        Some(taskbar::Activity {
            kind,
            label: label.into(),
        })
    }

    pub(in crate::app) fn acknowledge_analysis_activity(&mut self) {
        self.reply_notice = None;
        self.acknowledge_checks();
    }

    pub(super) fn stream_preview(&self) -> Option<(&Arc<()>, &Preview)> {
        if let Some(pending) = &self.pending {
            Some((&pending.ticket, pending.preview.as_ref()?))
        } else {
            self.paused_reply
                .as_ref()
                .map(|(ticket, preview)| (ticket, preview))
        }
    }

    // Only a control from this live request can stop a stream. A delayed
    // catalog cancel must also leave a subsequent reply alone.
    pub(super) fn stop_waiting(&mut self, stream: Option<(&Arc<()>, Stop)>) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        let Some(cancel) = pending.cancel.as_ref() else {
            return;
        };
        let stop = match (stream, &pending.preview) {
            (None, None) => Stop::Discard,
            (Some((ticket, action)), Some(_)) if Arc::ptr_eq(ticket, &pending.ticket) => action,
            _ => return,
        };
        cancel.store(true, Ordering::Release);
        let status = if self.is_direct() {
            "Stopped waiting for the OpenAI endpoint."
        } else if self.web_model.is_some() {
            "Stopped waiting for Open WebUI."
        } else {
            "Stopped waiting for OpenRouter."
        };
        match stop {
            Stop::Keep => {
                // Use the interruption reader so we drain unpublished deltas,
                // preserve Find and retire the worker ticket before returning.
                self.finish(pending.ticket.clone(), Err(status.into()));
                self.reply_notice = None;
            }
            Stop::Discard => {
                self.pending = None;
                self.status = Some(status.into());
            }
        }
    }

    pub(super) fn read_preview(&mut self, ticket: &Arc<()>, action: Read) {
        let preview = if let Some(pending) = &mut self.pending {
            if !Arc::ptr_eq(ticket, &pending.ticket) {
                return;
            }
            pending.preview.as_mut()
        } else {
            self.paused_reply
                .as_mut()
                .filter(|(owner, _)| Arc::ptr_eq(ticket, owner))
                .map(|(_, preview)| preview)
        };
        let Some(preview) = preview else { return };
        if preview.interrupted() || preview.find.is_some() {
            return;
        }
        match action {
            Read::More(previous_len) if preview.paused_at == Some(previous_len) => {
                if let Some(tail) = preview.final_tail(&self.turns, self.opinion.as_deref()) {
                    preview.text.push_str(tail);
                }
                if preview.has_buffered_text() {
                    preview.include_buffered_text();
                }
            }
            Read::Format {
                paused_at,
                formatted,
            } if paused_at == preview.paused_at
                && !preview.visible().is_empty()
                && formatted != preview.formatted.is_some() =>
            {
                preview.follow(false);
                preview.formatted = formatted.then(Box::default);
            }
            _ => (),
        }
    }

    pub(super) fn partial_reply(&mut self, ticket: &Arc<()>, command: PartialAction) {
        let Some((owner, preview)) = &mut self.paused_reply else {
            return;
        };
        let Some(reader) = &mut preview.partial else {
            return;
        };
        if self.pending.is_some() || !Arc::ptr_eq(ticket, owner) {
            return;
        }
        match command {
            PartialAction::Source(source) if preview.find.is_none() => reader.source = source,
            PartialAction::Source(_) => (),
            PartialAction::Copy => {
                reader.feedback = Some(match w11term::clipboard::write(&preview.text) {
                    Ok(()) => "Copied partial Markdown".into(),
                    Err(error) => format!("Copy failed · {error:#}"),
                });
            }
        }
    }

    pub(super) fn scroll_preview(&mut self, ticket: &Arc<()>, follow: bool) {
        if let Some(pending) = &mut self.pending
            && Arc::ptr_eq(ticket, &pending.ticket)
            && let Some(preview) = &mut pending.preview
        {
            preview.follow(follow);
        } else if follow
            && let Some((_, preview)) = self.paused_reply.take_if(|(id, _)| Arc::ptr_eq(id, ticket))
        {
            self.interrupted_reply = preview.into_interrupted_reply();
        }
    }

    // Opening another diagnostic can replace the page directly from the reader.
    // Honor the draft's choice there too, without carrying any old UI callbacks.
    pub(super) fn dismiss_reply_reader(&mut self) {
        if let Some((_, preview)) = self.paused_reply.take() {
            self.interrupted_reply = preview.into_interrupted_reply();
        }
        self.interrupted_reply = self.take_retained_reply();
    }

    pub(super) fn take_retained_reply(&mut self) -> Option<InterruptedReply> {
        let mut saved = self
            .interrupted_reply
            .take()
            .filter(|s| s.keep_with_draft)?;
        saved.ticket = Arc::new(());
        Some(saved)
    }

    fn may_recover(&self) -> bool {
        self.conversation_visible()
            || (self.opinion.is_some() && self.pending.is_none() && self.paused_reply.is_none())
    }

    pub(super) fn recover_reply(&mut self, ticket: &Arc<()>, action: Recovery) {
        if !self.may_recover() {
            return;
        }
        if let Recovery::KeepWithDraft(keep) = action {
            if self.opinion.is_none()
                && let Some(saved) = self.interrupted_reply.as_mut()
                && Arc::ptr_eq(&saved.ticket, ticket)
            {
                saved.keep_with_draft = keep;
            }
            return;
        }
        let Some(saved) = self
            .interrupted_reply
            .take_if(|s| Arc::ptr_eq(&s.ticket, ticket))
        else {
            return;
        };
        if matches!(action, Recovery::Reopen) {
            let preview = Preview {
                paused_at: Some(saved.text.len()),
                text: saved.text,
                partial: Some(Box::new(PartialReader {
                    reason: saved.reason,
                    source: saved.source,
                    keep_with_draft: saved.keep_with_draft,
                    ..Default::default()
                })),
                ..Default::default()
            };
            self.paused_reply = Some((Arc::new(()), preview));
        }
    }

    pub(super) fn recovery_controls(
        &self,
        id: TabId,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        let Some(saved) = &self.interrupted_reply else {
            return;
        };
        if !self.may_recover() {
            return;
        }
        let reopen = saved.ticket.clone();
        let discard = saved.ticket.clone();
        let keep = saved.ticket.clone();
        fields.push(KeyedView::new(
            "interrupted-reply",
            Grid::new()
                .column_spacing(8.0)
                .columns([GridLength::Auto, GridLength::STAR, GridLength::Auto])
                .children((
                    Button::new()
                        .on_click(ctx.callback(move |_| {
                            message(Action::RecoverReply(id, reopen.clone(), Recovery::Reopen))
                        }))
                        .content("Reopen incomplete reply"),
                    if self.opinion.is_none() {
                        CheckBox::new()
                            .grid_column(1)
                            .is_checked(saved.keep_with_draft)
                            .on_is_checked_changed(ctx.callback(move |checked| {
                                message(Action::RecoverReply(id, keep.clone(), Recovery::KeepWithDraft(checked)))
                            }))
                            .automation_name("Keep draft and reply in Recent analyses")
                            .content(TextBlock::new()
                                .text_wrapping(TextWrapping::Wrap)
                                .text("Keep draft and reply in Recent analyses")
                                .tooltip_with(title_tools::below(
                                    "When you switch analyses, keep the draft, its evidence and this incomplete reply in this tab’s memory. Recent analyses holds up to eight entries.",
                                )))
                    } else {
                        TextBlock::new()
                            .grid_column(1)
                            .vertical_alignment(VerticalAlignment::Center)
                            .text_wrapping(TextWrapping::Wrap)
                            .text("Kept in this tab only")
                            .into()
                    },
                    title_tools::button("Discard incomplete reply")
                        .grid_column(2)
                        .on_click(ctx.callback(move |_| {
                            message(Action::RecoverReply(id, discard.clone(), Recovery::Discard))
                        }))
                        .content(
                            FontIcon::new()
                                .glyph("\u{e74d}")
                                .tooltip_with(title_tools::below("Discard incomplete reply")),
                        ),
                )),
        ));
    }
}

impl Preview {
    fn into_interrupted_reply(self) -> Option<InterruptedReply> {
        let partial = self.partial?;
        Some(InterruptedReply {
            ticket: Arc::new(()),
            text: self.text,
            reason: partial.reason,
            source: partial.source,
            keep_with_draft: partial.keep_with_draft,
        })
    }

    // A completed stream releases its buffer. Only append a suffix of the
    // exact displayed prefix, from the destination that received this reply.
    fn final_tail<'a>(
        &self,
        turns: &'a [Turn],
        opinion: Option<&'a opinion::Panel>,
    ) -> Option<&'a str> {
        if !matches!(
            self.completion,
            Some(Completion::Ready | Completion::Limited)
        ) {
            return None;
        }
        let reply = match opinion {
            Some(panel) => panel.second.as_ref()?,
            None => &turns.last()?.reply,
        };
        reply
            .text
            .strip_prefix(self.visible())
            .filter(|tail| !tail.is_empty())
    }

    pub(super) fn flush(&mut self) {
        let delta = {
            let mut updates = self.updates.lock().unwrap();
            self.quiet_seconds = updates.quiet_seconds;
            updates.take()
        };
        if let Some(delta) = delta {
            self.append(&delta);
        }
    }

    pub(super) fn interrupted(&self) -> bool {
        self.partial.is_some()
    }

    pub(super) fn interrupt(mut self, reason: &str) -> Option<Self> {
        self.flush();
        if self.text.trim().is_empty() {
            return None;
        }
        self.include_buffered_text();
        self.formatted = None;
        self.partial = Some(Box::new(PartialReader {
            reason: reason.to_owned(),
            ..Default::default()
        }));
        Some(self)
    }

    pub(super) fn append(&mut self, delta: &str) {
        self.text.push_str(&display_safe(delta));
        if self.paused_at.is_none() {
            let _ = self.end.request_bring_into_view();
        }
    }

    pub(super) fn follow(&mut self, enabled: bool) {
        if enabled {
            self.find = None;
            self.formatted = None;
            self.paused_at = None;
            let _ = self.end.request_bring_into_view();
        } else {
            self.paused_at.get_or_insert(self.text.len());
        }
    }

    pub(super) fn has_buffered_text(&self) -> bool {
        self.paused_at.is_some_and(|end| end < self.text.len())
    }

    pub(super) fn search_snapshot(&self) -> String {
        self.visible().replace("\r\n", "\n").replace('\r', "\n")
    }

    pub(super) fn include_buffered_text(&mut self) {
        // Advance the pause point once. Further chunks must stay buffered.
        self.paused_at = Some(self.text.len());
        if let Some(formatted) = &mut self.formatted {
            formatted.take();
        }
        if let Some(mut panel) = self.find.take() {
            panel.extend_snapshot(self.search_snapshot());
            self.find = Some(panel);
        }
    }

    pub(super) fn visible(&self) -> &str {
        &self.text[..self.paused_at.unwrap_or(self.text.len())]
    }

    pub(super) fn finish(mut self, truncated: bool) -> Option<Self> {
        self.text.truncate(self.paused_at?);
        // The completed answer already owns the rest of the response.
        drop(self.updates.lock().unwrap().take());
        self.completion = Some(if truncated {
            Completion::Limited
        } else {
            Completion::Ready
        });
        Some(self)
    }

    fn format_button(&self, id: TabId, ticket: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let stream = ticket.clone();
        let paused_at = self.paused_at;
        let formatted = self.formatted.is_none();
        let (name, glyph) = if !formatted {
            ("Show preview source", "\u{e943}")
        } else if paused_at.is_some() {
            ("Format paused preview", "\u{e736}")
        } else {
            ("Pause and format preview", "\u{e736}")
        };
        title_tools::button(name)
            .grid_column(4)
            .is_enabled(!self.visible().is_empty() && self.find.is_none())
            .on_click(ctx.callback(move |_| {
                message(Action::ReadPreview(
                    id,
                    stream.clone(),
                    Read::Format {
                        paused_at,
                        formatted,
                    },
                ))
            }))
            .content(
                FontIcon::new()
                    .glyph(glyph)
                    .tooltip_with(title_tools::below(name)),
            )
    }

    // An interrupted answer never becomes a Turn. In particular, a code fence
    // ending at the disconnect must not offer to run a partial command.
    fn partial_view(
        &self,
        partial: &PartialReader,
        page: &PageState,
        id: TabId,
        ticket: &Arc<()>,
        ctx: &mut ViewContext<TerminalApp>,
        app: &TerminalApp,
    ) -> View {
        let back = ticket.clone();
        let toggle = ticket.clone();
        let copy = ticket.clone();
        let source = partial.source;
        let reason = partial.reason.as_str();
        let notice = match &partial.feedback {
            Some(feedback) => format!("{reason} · {feedback}"),
            None => reason.to_owned(),
        };
        let body = if let Some(find) = &self.find {
            find.view(page, id, ctx, app.keyboard.find_tag())
        } else {
            let content = if source {
                selectable_text(&self.text, "openrouter-preview")
            } else {
                partial
                    .formatted
                    .get_or_init(|| read_only_answer(&self.text))
                    .clone()
            };
            ScrollViewer::new()
                .automation_id("openrouter-partial-viewport")
                .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
                .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                .content(
                    Border::new()
                        .padding(14.0)
                        .background(Color::rgb(35, 37, 41))
                        .content(content),
                )
        };
        Grid::new()
            .margin(12.0)
            .row_spacing(8.0)
            .rows([
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::STAR,
            ])
            .children((
                TextBlock::new()
                    .text(format!("{} · Incomplete reply", page.assistance_title()))
                    .font_size(22.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .grid_row(1)
                    .text(format!(
                        "{notice}\nLocal preview only. Back to draft keeps this reply in the tab."
                    ))
                    .text_wrapping(TextWrapping::Wrap),
                Grid::new()
                    .grid_row(2)
                    .column_spacing(6.0)
                    .columns([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                    ])
                    .children((
                        Button::new()
                            .on_click(ctx.callback(move |_| {
                                message(Action::ScrollPreview(id, back.clone(), true))
                            }))
                            .content("Back to draft"),
                        Button::new()
                            .grid_column(1)
                            .is_enabled(self.find.is_none())
                            .on_click(ctx.callback(move |_| {
                                message(Action::PartialReply(
                                    id,
                                    toggle.clone(),
                                    PartialAction::Source(!source),
                                ))
                            }))
                            .content(if source {
                                "Formatted"
                            } else {
                                "Markdown source"
                            }),
                        StackPanel::new()
                            .grid_column(2)
                            .orientation(Orientation::Horizontal)
                            .children((
                                title_tools::button("Copy partial reply")
                                    .horizontal_alignment(HorizontalAlignment::Left)
                                    .on_click(ctx.callback(move |_| {
                                        message(Action::PartialReply(
                                            id,
                                            copy.clone(),
                                            PartialAction::Copy,
                                        ))
                                    }))
                                    .content(FontIcon::new().glyph("\u{e8c8}").tooltip_with(
                                        title_tools::below("Copy partial reply as Markdown"),
                                    )),
                                reply_export::Target::Partial(ticket.clone()).button(
                                    id,
                                    app.export.pending.is_none(),
                                    ctx,
                                ),
                            )),
                        find::stream_button(id, ticket, self.find.is_none(), ctx),
                    )),
                Grid::new().grid_row(3).children((body,)),
            ))
    }

    fn buffered_bytes(&self, page: &PageState) -> usize {
        self.final_tail(&page.turns, page.opinion.as_deref())
            .map_or_else(|| self.text.len() - self.visible().len(), str::len)
    }

    fn caption(&self, page: &PageState, buffered: usize) -> String {
        let quiet = self.quiet_seconds;
        let status = match self.completion {
            Some(Completion::Ready) => "Reply ready".into(),
            Some(Completion::Limited) => "Reply limit reached".into(),
            None if self.text.is_empty() => {
                let waiting = page.waiting_label();
                return if quiet == 0 {
                    waiting.to_owned()
                } else {
                    format!("{waiting} {quiet} s")
                };
            }
            None if quiet > 0 => format!("No new text for {quiet} s"),
            None => "Receiving reply".into(),
        };
        let detail = if buffered > 0 {
            format!("{} buffered", bytes(buffered as u64))
        } else if self.paused_at.is_some() {
            "scrolling paused".into()
        } else {
            bytes(self.text.len() as u64)
        };
        format!("{status} · {detail}")
    }

    fn stop_controls(&self, id: TabId, ticket: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        if self.completion.is_some() {
            return View::empty();
        }
        let discard = ticket.clone();
        let stop =
            ctx.callback(move |_| message(Action::StopReply(id, discard.clone(), Stop::Discard)));
        if self.text.trim().is_empty() {
            return Button::new().on_click(stop).content("Stop waiting");
        }
        let keep = ticket.clone();
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(4.0)
            .children((
                Button::new()
                    .automation_name("Stop and keep")
                    .on_click(ctx.callback(move |_| {
                        message(Action::StopReply(id, keep.clone(), Stop::Keep))
                    }))
                    .content(TextBlock::new().text("Stop and keep").tooltip_with(
                        title_tools::below("Stop waiting and read all received text in this tab, including buffered lines. The provider may still charge for this request."),
                    )),
                title_tools::button("Stop and discard")
                    .on_click(stop)
                    .content(FontIcon::new().glyph("\u{e74d}").tooltip_with(
                        title_tools::below("Stop waiting and discard this reply. Keep the draft."),
                    )),
            ))
    }

    pub(super) fn view(
        &self,
        page: &PageState,
        id: TabId,
        ticket: &Arc<()>,
        ctx: &mut ViewContext<TerminalApp>,
        app: &TerminalApp,
    ) -> View {
        if let Some(partial) = &self.partial {
            return self.partial_view(partial, page, id, ticket, ctx, app);
        }
        let paused = self.paused_at.is_some();
        let reader = self
            .find
            .as_ref()
            .map(|panel| panel.view(page, id, ctx, app.keyboard.find_tag()));
        let search = find::stream_button(
            id,
            ticket,
            !self.visible().is_empty() && reader.is_none(),
            ctx,
        );
        let continuation = page.full_reply_search();
        let continue_search = continuation.is_some();
        let viewport = ScrollViewer::new()
            .automation_id("openrouter-stream-viewport")
            .horizontal_scroll_bar_visibility(ScrollBarVisibility::Disabled)
            .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto);
        let viewport = if paused || self.text.is_empty() {
            viewport
        } else {
            let stream = ticket.clone();
            viewport.on_scroll_up(
                ctx.callback(move |_| message(Action::ScrollPreview(id, stream.clone(), false))),
            )
        };
        let buffered = self.buffered_bytes(page);
        let advance =
            if paused && reader.is_none() {
                let stream = ticket.clone();
                let previous_len = self.visible().len();
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name("Read new text")
                    .is_enabled(buffered > 0)
                    .on_click(ctx.callback(move |_| {
                        message(Action::ReadPreview(
                            id,
                            stream.clone(),
                            Read::More(previous_len),
                        ))
                    }))
                    .content(TextBlock::new().text("Read new text").tooltip_with(
                        title_tools::below("Show the latest text below without jumping to the end"),
                    ))
            } else {
                View::empty()
            };
        let format_button = self.format_button(id, ticket, ctx);
        let stop = self.stop_controls(id, ticket, ctx);
        let ticket = ticket.clone();
        let caption = self.caption(page, buffered);
        // Only the body scrolls. The tab defines both dimensions even when the
        // next chunk is a single word or a command wider than the viewport.
        Grid::new()
            .margin(12.0)
            .row_spacing(10.0)
            .rows([GridLength::Auto, GridLength::Auto, GridLength::STAR])
            .children((
                TextBlock::new()
                    .text(page.assistance_title())
                    .font_size(22.0)
                    .text_trimming(TextTrimming::CharacterEllipsis),
                Grid::new()
                    .grid_row(1)
                    .column_spacing(8.0)
                    .columns([
                        GridLength::Auto,
                        GridLength::Auto,
                        GridLength::STAR,
                        GridLength::Auto,
                        GridLength::Auto,
                    ])
                    .children((
                        stop,
                        Button::new()
                            .grid_column(1)
                            .is_enabled(!self.text.is_empty())
                            .on_click(ctx.callback(move |_| {
                                if let Some(selected) = &continuation {
                                    message(Action::Find(
                                        id,
                                        find::Action::FullReply(selected.clone()),
                                    ))
                                } else {
                                    message(Action::ScrollPreview(id, ticket.clone(), paused))
                                }
                            }))
                            .content(if continue_search {
                                "Find in full reply"
                            } else if self.completion.is_some() {
                                "Show formatted reply"
                            } else if paused {
                                "Resume scrolling"
                            } else {
                                "Pause scrolling"
                            }),
                        Grid::new()
                            .grid_column(2)
                            .columns([GridLength::Auto, GridLength::STAR])
                            .column_spacing(6.0)
                            .children((
                                advance,
                                TextBlock::new()
                                    .grid_column(1)
                                    .automation_id("openrouter-stream-status")
                                    .text(caption.clone())
                                    .text_trimming(TextTrimming::CharacterEllipsis)
                                    .vertical_alignment(VerticalAlignment::Center)
                                    .tooltip_with(title_tools::below(caption)),
                            )),
                        search,
                        format_button,
                    )),
                Grid::new()
                    .grid_row(2)
                    .rows(if reader.is_some() {
                        [GridLength::Pixel(0.0), GridLength::STAR]
                    } else {
                        [GridLength::STAR, GridLength::Pixel(0.0)]
                    })
                    .children((
                        Border::new().background(Color::rgb(35, 37, 41)).content(
                            viewport.content(
                                StackPanel::new()
                                    .margin(14.0)
                                    .horizontal_alignment(HorizontalAlignment::Stretch)
                                    .children((
                                        if let Some(formatted) = &self.formatted {
                                            formatted
                                                .get_or_init(|| read_only_answer(self.visible()))
                                                .clone()
                                        } else {
                                            selectable_text(self.visible(), "openrouter-preview")
                                        },
                                        Grid::new()
                                            .element_ref(&self.end)
                                            .height(1.0)
                                            .width(1.0)
                                            .horizontal_alignment(HorizontalAlignment::Left),
                                    )),
                            ),
                        ),
                        Grid::new()
                            .grid_row(1)
                            .children((reader.unwrap_or_else(View::empty),)),
                    )),
            ))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn pending_reply(page: &mut PageState, pause: bool) -> Arc<()> {
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = Preview::default();
        preview.append("first 雪");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.scroll_preview(&ticket, !pause);
        page.pending
            .as_mut()
            .unwrap()
            .preview
            .as_mut()
            .unwrap()
            .append(" buffered");
        ticket
    }

    fn reply(truncated: bool) -> Reply {
        Reply {
            text: "first 雪 buffered and final".into(),
            model: None,
            truncated,
            usage: None,
        }
    }

    #[test]
    fn only_the_current_request_sets_a_background_result_until_the_tab_is_seen() {
        let mut page = PageState::default();
        let status = |p: &PageState| p.background_activity().map(|a| (a.kind, a.label));
        use taskbar::ActivityKind::{Done, Error, Working};
        assert_eq!(status(&page), None);
        let ticket = pending_reply(&mut page, true);
        assert_eq!(status(&page), Some((Working, "Receiving reply".into())));
        page.finish(Arc::new(()), Err("stale details".into()));
        assert_eq!(status(&page), Some((Working, "Receiving reply".into())));
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        page.finish(ticket, Err("late failure".into()));
        assert_eq!(status(&page), Some((Done, "Reply ready".into())));
        page.acknowledge_analysis_activity();
        assert!(page.paused_reply.is_some());
        assert_eq!(status(&page), None);
        let limited = pending_reply(&mut page, false);
        page.finish(limited, Ok(Outcome::Unrecorded(reply(true))));
        assert_eq!(status(&page), Some((Error, "Reply limit reached".into())));
        let interrupted = pending_reply(&mut page, true);
        page.finish(interrupted, Err("private details".into()));
        assert_eq!(status(&page), Some((Error, "Reply interrupted".into())));
        page.acknowledge_analysis_activity();
        assert!(page.stream_preview().unwrap().1.interrupted());
        assert_eq!(status(&page), None);
        let (empty, _) = page.begin("Waiting", true);
        page.pending.as_mut().unwrap().preview = Some(Preview::default());
        assert_eq!(status(&page), Some((Working, "Waiting for reply".into())));
        page.finish(empty, Err("no answer".into()));
        assert_eq!(status(&page), Some((Error, "Request failed".into())));
        let (settings, _) = page.begin("Updating preferences", false);
        assert_eq!(status(&page), None);
        page.finish(settings, Err("settings".into()));
        assert_eq!(status(&page), None);
    }

    #[test]
    fn a_paused_reader_survives_completion_without_delaying_or_duplicating_the_answer() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        assert!(page.pending.is_none() && !page.conversation_visible());
        assert_eq!(page.turns[0].reply.text, "first 雪 buffered and final");
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        page.scroll_preview(&Arc::new(()), true);
        page.scroll_preview(&ticket, false);
        let (_, preview) = page.paused_reply.as_ref().unwrap();
        assert_eq!(preview.visible(), "first 雪");
        assert_eq!(preview.text, preview.visible());
        page.scroll_preview(&ticket, true);
        assert!(page.conversation_visible());
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn interrupted_reads_keep_the_draft_and_ignore_old_request_events() {
        let mut page = PageState::default();
        let first = pending_reply(&mut page, false);
        page.finish(first, Ok(Outcome::Reply(reply(false))));
        assert!(page.conversation_visible());
        page.question = "What next?".into();
        let second = pending_reply(&mut page, true);
        page.finish(second.clone(), Err("Disconnected".into()));
        page.scroll_preview(&second, true);
        page.finish(second, Ok(Outcome::Reply(reply(false))));
        let (reader, preview) = page.stream_preview().unwrap();
        assert!(preview.interrupted());
        assert_eq!(preview.visible(), "first 雪 buffered");
        let reader = reader.clone();
        page.scroll_preview(&reader, true);
        assert!(page.conversation_visible());
        assert_eq!(page.turns.len(), 1);
        assert_eq!(page.question, "What next?");
        assert_eq!(page.status.as_deref(), Some("Disconnected"));
    }

    pub(in crate::app::openrouter_assistance) fn interrupt_and_go_back(
        page: &mut PageState,
    ) -> Arc<()> {
        let live = pending_reply(page, true);
        page.finish(live, Err("Timed out".into()));
        let reader = page.stream_preview().unwrap().0.clone();
        page.partial_reply(&reader, PartialAction::Source(true));
        page.scroll_preview(&reader, true);
        assert!(page.stream_preview().is_none());
        page.interrupted_reply.as_ref().unwrap().ticket.clone()
    }

    #[test]
    fn reopening_restores_the_source_and_reason_separately_from_the_edited_draft() {
        let mut page = PageState::default();
        let saved = interrupt_and_go_back(&mut page);
        page.question = "edited".into();
        page.status = Some("New draft status".into());
        page.recover_reply(&saved, Recovery::Reopen);
        let (reader, preview) = page.stream_preview().unwrap();
        let reader = reader.clone();
        assert_eq!(preview.visible(), "first 雪 buffered");
        let partial = preview.partial.as_ref().unwrap();
        assert!(partial.source);
        assert_eq!(partial.reason, "Timed out");
        assert!(page.interrupted_reply.is_none());
        page.scroll_preview(&reader, true);
        page.recover_reply(&saved, Recovery::Discard);
        let second = page.interrupted_reply.as_ref().unwrap().ticket.clone();
        page.recover_reply(&second, Recovery::Reopen);
        page.scroll_preview(&reader, true);
        assert!(page.stream_preview().is_some());
        let current = page.stream_preview().unwrap().0.clone();
        page.scroll_preview(&current, true);
        let last = page.interrupted_reply.as_ref().unwrap().ticket.clone();
        page.recover_reply(&last, Recovery::Discard);
        page.recover_reply(&last, Recovery::Reopen);
        assert!(page.stream_preview().is_none() && page.interrupted_reply.is_none());
        assert_eq!(page.question, "edited");
        assert_eq!(page.status.as_deref(), Some("New draft status"));
        assert!(page.turns.is_empty());
    }

    #[test]
    fn a_retry_replaces_the_local_copy_only_when_it_receives_an_answer() {
        let mut page = PageState::default();
        let saved = interrupt_and_go_back(&mut page);
        let (ticket, _) = page.begin("Waiting", true);
        page.pending.as_mut().unwrap().preview = Some(Preview::default());
        page.recover_reply(&saved, Recovery::Discard);
        page.finish(ticket, Err("No connection".into()));
        assert!(Arc::ptr_eq(
            &page.interrupted_reply.as_ref().unwrap().ticket,
            &saved
        ));
        let newer = interrupt_and_go_back(&mut page);
        page.recover_reply(&saved, Recovery::Reopen);
        assert!(page.stream_preview().is_none());
        let live = pending_reply(&mut page, false);
        page.finish(live, Ok(Outcome::Reply(reply(false))));
        page.recover_reply(&newer, Recovery::Reopen);
        assert!(page.interrupted_reply.is_none() && page.stream_preview().is_none());
        assert_eq!(page.turns.len(), 1);
        interrupt_and_go_back(&mut page);
        page.dismiss_analysis_panels();
        assert!(page.interrupted_reply.is_none());
    }

    #[test]
    fn only_opted_in_interruptions_follow_their_own_draft_into_recent() {
        let mut page = PageState::default();
        page.evidence = "private report".into();
        interrupt_and_go_back(&mut page);
        page.switch_away();
        assert!(page.recent.is_empty() && page.interrupted_reply.is_none());

        let old = interrupt_and_go_back(&mut page);
        page.recover_reply(&old, Recovery::KeepWithDraft(true));
        page.switch_away();
        assert_eq!(page.recent.len(), 1);
        let first = page.sequence;
        assert!(page.interrupted_reply.is_none());
        assert!(page.recent[0].turns.is_empty());
        page.question = "different draft".into();
        page.evidence = "unrelated".into();
        page.resume(first);
        assert_eq!(page.evidence, "private report");
        assert!(page.question.is_empty() && page.completed().is_none());
        assert!(page.review.is_none() && page.pending.is_none());
        page.recover_reply(&old, Recovery::Discard);
        let current = page.interrupted_reply.as_ref().unwrap().ticket.clone();
        page.recover_reply(&current, Recovery::Reopen);
        let (_, preview) = page.stream_preview().unwrap();
        assert_eq!(preview.visible(), "first 雪 buffered");
        let reader = preview.partial.as_ref().unwrap();
        assert!(reader.source && reader.keep_with_draft);
        assert_eq!(reader.reason, "Timed out");

        // A diagnostic can reuse the tab while the local reader is open.
        page.dismiss_analysis_panels();
        page.switch_away();
        assert!(page.stream_preview().is_none() && page.interrupted_reply.is_none());
        page.resume(page.sequence);
        let current = page.interrupted_reply.as_ref().unwrap().ticket.clone();
        page.recover_reply(&current, Recovery::KeepWithDraft(false));
        page.question = "keep only edits".into();
        page.switch_away();
        page.resume(page.sequence);
        assert_eq!(page.question, "keep only edits");
        assert!(page.interrupted_reply.is_none());
    }

    #[test]
    fn keeping_one_interruption_never_opts_in_the_next_answer() {
        let mut page = PageState::default();
        let first = interrupt_and_go_back(&mut page);
        page.recover_reply(&first, Recovery::KeepWithDraft(true));
        interrupt_and_go_back(&mut page);
        page.recover_reply(&first, Recovery::KeepWithDraft(true));
        page.switch_away();
        assert!(page.recent.is_empty());
    }

    #[test]
    fn a_resumed_interruption_formats_all_received_text_without_reusing_the_live_ticket() {
        let mut page = PageState::default();
        let live = pending_reply(&mut page, true);
        page.scroll_preview(&live, true);
        let preview = page.pending.as_mut().unwrap().preview.as_mut().unwrap();
        preview.append("\n\n## Results\n\n**Unfinished");
        page.finish(live.clone(), Err("HTTPS request timed out".into()));
        let ticket = page.stream_preview().unwrap().0.clone();
        page.partial_reply(&live, PartialAction::Source(true));
        let partial = &page.stream_preview().unwrap().1;
        assert!(!partial.partial.as_ref().unwrap().source);
        assert_eq!(
            partial.visible(),
            "first 雪 buffered\n\n## Results\n\n**Unfinished"
        );
        page.partial_reply(&ticket, PartialAction::Source(true));
        assert!(
            page.stream_preview()
                .unwrap()
                .1
                .partial
                .as_ref()
                .unwrap()
                .source
        );
        page.scroll_preview(&ticket, true);
        assert!(page.turns.is_empty());
        assert_eq!(page.status.as_deref(), Some("HTTPS request timed out"));
    }

    #[test]
    fn paused_unrecorded_replies_keep_the_limit_notice() {
        let mut page = PageState::default();
        let third = pending_reply(&mut page, true);
        page.finish(third, Ok(Outcome::Unrecorded(reply(true))));
        let (_, preview) = page.paused_reply.as_ref().unwrap();
        assert_eq!(preview.completion, Some(Completion::Limited));
        assert!(page.status.as_deref().unwrap().contains("usage"));
        page.dismiss_analysis_panels();
        assert!(page.paused_reply.is_none());
    }

    #[test]
    fn connection_loss_drains_queued_and_unpublished_text_without_an_extra_tick() {
        for queue in [false, true] {
            let mut page = PageState::default();
            let (ticket, _) = page.begin("Waiting", true);
            let preview = Preview::default();
            let updates = preview.updates.clone();
            page.pending.as_mut().unwrap().preview = Some(preview);
            {
                let mut received = updates.lock().unwrap();
                assert!(!received.queue_tick());
                received.receive("first");
                if queue {
                    assert!(received.queue_tick());
                    assert!(!received.queue_tick());
                }
                received.receive("first 雪\u{202e}");
            }
            page.finish(ticket, Err("Disconnected".into()));
            let (_, partial) = page.stream_preview().unwrap();
            assert_eq!(partial.visible(), display_safe("first 雪\u{202e}"));
            assert!(page.turns.is_empty());
            assert!(updates.lock().unwrap().take().is_none());
            page.dismiss_analysis_panels();
            assert!(page.stream_preview().is_none());
        }
    }

    #[test]
    fn stopping_keeps_paused_and_unpublished_text_but_ignores_late_completions() {
        let mut page = PageState::default();
        page.question = "still a draft".into();
        let ticket = pending_reply(&mut page, true);
        let pending = page.pending.as_ref().unwrap();
        let cancel = pending.cancel.clone().unwrap();
        let updates = pending.preview.as_ref().unwrap().updates.clone();
        updates.lock().unwrap().receive(" and queued 雪");
        page.stop_waiting(None);
        page.stop_waiting(Some((&Arc::new(()), Stop::Keep)));
        assert!(!cancel.load(Ordering::Acquire));
        page.stop_waiting(Some((&ticket, Stop::Keep)));
        assert!(cancel.load(Ordering::Acquire));
        assert!(page.pending.is_none() && page.reply_notice.is_none());
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        page.scroll_preview(&ticket, true);
        let (current, partial) = page.stream_preview().unwrap();
        assert!(!Arc::ptr_eq(current, &ticket));
        assert_eq!(partial.visible(), "first 雪 buffered and queued 雪");
        assert!(partial.interrupted());
        assert!(page.completed().is_none() && page.review.is_none());
        assert_eq!(page.question, "still a draft");
        let current = current.clone();
        page.scroll_preview(&current, true);
        let retry = pending_reply(&mut page, false);
        page.stop_waiting(Some((&ticket, Stop::Discard)));
        assert!(page.pending.is_some());
        page.stop_waiting(Some((&retry, Stop::Discard)));
        assert!(page.pending.is_none() && page.paused_reply.is_none());
        assert_eq!(
            page.interrupted_reply.as_ref().unwrap().text,
            "first 雪 buffered and queued 雪"
        );
    }

    #[test]
    fn failed_empty_stream_goes_straight_back_to_the_request() {
        let mut page = PageState::default();
        let (ticket, _) = page.begin("Waiting", true);
        let mut preview = Preview::default();
        preview.append(" \n");
        page.pending.as_mut().unwrap().preview = Some(preview);
        page.finish(ticket, Err("No reply".into()));
        assert!(page.conversation_visible());
        assert_eq!(page.status.as_deref(), Some("No reply"));
    }

    #[test]
    fn coalesced_updates_preserve_the_entire_answer_without_repetition() {
        let mut updates = Updates::default();
        assert_eq!(updates.take(), None);
        let mut answer = "first\n".to_owned();
        updates.receive(&answer);
        answer.push_str(&"雪\n".repeat(2_000));
        updates.receive(&answer);
        assert_eq!(updates.take().as_deref(), Some(answer.as_str()));
        assert_eq!(updates.take(), None);
        answer.push_str("final 🎯");
        updates.receive(&answer);
        assert_eq!(updates.take().as_deref(), Some("final 🎯"));
    }

    #[test]
    fn quiet_notices_are_coalesced_and_only_answer_text_resets_the_clock() {
        use std::time::Duration;
        let page = PageState::default();
        let mut preview = Preview::default();
        let updates = preview.updates.clone();
        let start = updates.lock().unwrap().last_text;
        let at = |t, s| updates.lock().unwrap().queue_at(t + Duration::from_secs(s));
        assert!(!at(start, 9));
        assert!(at(start, 10));
        assert!(!at(start, 11));
        preview.flush();
        assert_eq!(
            preview.caption(&page, 0),
            format!("{} 10 s", page.waiting_label())
        );
        assert!(preview.visible().is_empty());
        assert!(!at(start, 19));
        let last = {
            let mut u = updates.lock().unwrap();
            u.receive("雪");
            u.last_text
        };
        assert!(at(last, 0));
        preview.flush();
        assert_eq!(preview.caption(&page, 0), "Receiving reply · 3 B");
        preview.follow(false);
        assert!(at(last, 10));
        updates.lock().unwrap().receive("雪");
        preview.flush();
        assert_eq!(
            preview.caption(&page, 0),
            "No new text for 10 s · scrolling paused"
        );
        assert!(!at(last, 19));
        assert!(at(last, 20));
        // The next delta can race an already queued quiet notice.
        updates.lock().unwrap().receive("雪fall");
        preview.flush();
        assert_eq!(
            preview.caption(&page, preview.buffered_bytes(&page)),
            "Receiving reply · 4 B buffered"
        );
        assert_eq!(preview.visible(), "雪");
        let last = updates.lock().unwrap().last_text;
        assert!(at(last, 60));
        preview.flush();
        assert_eq!(
            preview.caption(&page, preview.buffered_bytes(&page)),
            "No new text for 60 s · 4 B buffered"
        );
        preview.follow(true);
        assert_eq!(preview.visible(), "雪fall");
        assert_eq!(preview.caption(&page, 0), "No new text for 60 s · 7 B");
    }

    #[test]
    fn completed_reader_counts_only_the_available_tail_and_stops_reporting_wait_time() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        page.pending
            .as_mut()
            .unwrap()
            .preview
            .as_mut()
            .unwrap()
            .quiet_seconds = 10;
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(true))));
        let (_, preview) = page.stream_preview().unwrap();
        assert_eq!(
            preview.caption(&page, preview.buffered_bytes(&page)),
            "Reply limit reached · 19 B buffered"
        );
        page.read_preview(&ticket, Read::More("first 雪".len()));
        let (_, preview) = page.stream_preview().unwrap();
        assert_eq!(
            preview.caption(&page, preview.buffered_bytes(&page)),
            "Reply limit reached · scrolling paused"
        );
    }

    #[test]
    fn formatting_freezes_text_until_advanced_and_discards_stale_switches() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, false);
        let format = |paused_at, formatted| Read::Format {
            paused_at,
            formatted,
        };
        page.read_preview(&Arc::new(()), format(None, true));
        assert!(page.stream_preview().unwrap().1.formatted.is_none());
        page.read_preview(&ticket, format(None, true));
        let preview = page.pending.as_mut().unwrap().preview.as_mut().unwrap();
        assert!(preview.formatted.is_some());
        let first = preview.visible().len();
        preview.append("\n## Next");
        assert_eq!(preview.visible(), "first 雪 buffered");
        page.read_preview(&ticket, Read::More(first));
        page.read_preview(&ticket, format(Some(first), false));
        let (_, preview) = page.stream_preview().unwrap();
        assert!(preview.formatted.is_some());
        assert_eq!(preview.visible(), "first 雪 buffered\n## Next");
        let end = preview.paused_at;
        page.read_preview(&ticket, format(end, false));
        let (_, preview) = page.stream_preview().unwrap();
        assert!(preview.formatted.is_none());
        assert_eq!(preview.paused_at, end);
        page.read_preview(&ticket, format(end, true));
        page.scroll_preview(&ticket, true);
        page.read_preview(&ticket, format(end, true));
        let (_, preview) = page.stream_preview().unwrap();
        assert!(preview.formatted.is_none() && preview.paused_at.is_none());
        assert!(page.turns.is_empty());
    }

    #[test]
    fn formatting_a_paused_reply_does_not_reveal_new_text_until_requested() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        let first = "first 雪".len();
        page.read_preview(
            &ticket,
            Read::Format {
                paused_at: Some(first),
                formatted: true,
            },
        );
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(false))));
        assert_eq!(page.stream_preview().unwrap().1.visible(), "first 雪");
        page.read_preview(&ticket, Read::More(first));
        let (_, preview) = page.stream_preview().unwrap();
        assert_eq!(preview.visible(), "first 雪 buffered and final");
        assert!(preview.formatted.is_some());
        page.scroll_preview(&ticket, true);
        assert!(page.stream_preview().is_none());
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn advance_shows_one_batch_and_keeps_a_stable_position_through_completion() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        let first = "first 雪".len();
        page.read_preview(&Arc::new(()), Read::More(first));
        assert_eq!(page.stream_preview().unwrap().1.visible(), "first 雪");
        page.read_preview(&ticket, Read::More(first));
        let preview = page.pending.as_mut().unwrap().preview.as_mut().unwrap();
        assert_eq!(preview.visible(), "first 雪 buffered");
        let shown = preview.visible().len();
        preview.append(" and");
        page.read_preview(&ticket, Read::More(first));
        assert_eq!(page.stream_preview().unwrap().1.visible().len(), shown);
        page.finish(ticket.clone(), Ok(Outcome::Reply(reply(true))));
        page.read_preview(&ticket, Read::More(shown));
        let (_, preview) = page.stream_preview().unwrap();
        assert_eq!(preview.visible(), "first 雪 buffered and final");
        assert_eq!(preview.paused_at, Some(preview.text.len()));
        assert_eq!(preview.completion, Some(Completion::Limited));
        assert!(preview.final_tail(&page.turns, None).is_none());
        assert_eq!(page.turns.len(), 1);
    }

    #[test]
    fn advancing_a_second_opinion_only_uses_its_own_answer() {
        let mut page = PageState::default();
        page.saved_key = true;
        let first = pending_reply(&mut page, false);
        page.finish(first, Ok(Outcome::Reply(reply(false))));
        page.opinion_action(opinion::Action::Open(page.sequence, 1));
        assert!(page.opinion.is_some());
        let second = pending_reply(&mut page, true);
        let mut answer = reply(false);
        answer.text = "first 雪 from the other model".into();
        page.finish(second.clone(), Ok(Outcome::Reply(answer)));
        page.read_preview(&second, Read::More("first 雪".len()));
        assert_eq!(
            page.stream_preview().unwrap().1.visible(),
            "first 雪 from the other model"
        );
        assert_eq!(page.turns[0].reply.text, "first 雪 buffered and final");
    }

    #[test]
    fn a_different_final_prefix_never_gets_spliced_into_the_reader() {
        let mut page = PageState::default();
        let ticket = pending_reply(&mut page, true);
        let mut changed = reply(false);
        changed.text = "different final answer".into();
        page.finish(ticket.clone(), Ok(Outcome::Reply(changed)));
        page.read_preview(&ticket, Read::More("first 雪".len()));
        assert_eq!(page.stream_preview().unwrap().1.visible(), "first 雪");
        page.scroll_preview(&ticket, true);
        assert_eq!(page.turns[0].reply.text, "different final answer");
    }

    #[test]
    fn pausing_keeps_a_stable_prefix_and_resuming_includes_escaped_updates() {
        let mut preview = Preview::default();
        preview.append("first 雪\n");
        preview.follow(false);
        preview.append("second\u{202e}\n");
        preview.follow(false);
        preview.append("third");
        assert_eq!(preview.visible(), "first 雪\n");
        preview.follow(true);
        assert_eq!(
            preview.visible(),
            display_safe("first 雪\nsecond\u{202e}\nthird")
        );
        assert!(!preview.visible().contains('\u{202e}'));
    }
}
