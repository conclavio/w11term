use super::*;
use w11term::events::CommandLink;
use w11term::search::{LineRequest, LineTarget, MatchText, ValueSet};
use w11term::terminal::Snapshot;

#[derive(Clone, Copy, PartialEq)]
pub struct Offer {
    origin: clipboard_paste::Origin,
    epoch: u64,
    target: LineTarget,
    follow_up: Option<openrouter_assistance::ConversationTarget>,
    reference: Option<pane_text::ReferenceTarget>,
}

pub enum Delivery {
    Clipboard(&'static str),
    Review {
        with_context: bool,
    },
    Excerpt {
        operation: pane_text::ExcerptAction,
        with_context: bool,
    },
}

pub enum Action {
    Inspect(Offer),
    Located(Offer, u64, CommandLink, Option<std::ops::Range<usize>>),
    Browse(Offer, usize),
    Counts(
        Offer,
        usize,
        u64,
        Result<Vec<w11term::search::ValueCount>, &'static str>,
    ),
    Request(Offer, LineRequest, bool),
    Ready(Offer, Delivery, u64, Result<String, &'static str>),
}

#[derive(Clone)]
struct MenuInput {
    offer: Option<Offer>,
    capture_names: Arc<[Option<String>]>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.offer == other.offer && self.capture_names == other.capture_names
    }
}

// Keep the native flyout mounted when unrelated panes repaint.
struct LineMenu;

impl Component for LineMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        const LINE: &str = "Copy current line";
        const SELECT: &str = "Select match in copy mode";
        const INSPECT: &str = "Open command for match";
        const ALL: &str = "Copy all matching lines";
        const SAVE: &str = "Save all matching lines…";
        const EACH: &str = "Copy each match";
        const UNIQUE: &str = "Copy unique matches";
        const COUNTS: &str = "Copy match counts";
        const TABLE: &str = "Copy capture table";
        const SAVE_TABLE: &str = "Save capture table…";
        const SAVE_EACH: &str = "Save each match…";
        const SAVE_UNIQUE: &str = "Save unique matches…";
        const SAVE_COUNTS: &str = "Save match counts…";
        const LINE_CONTEXT: &str = "Copy current line with context";
        const ALL_CONTEXT: &str = "Copy all matches with context";
        const SAVE_CONTEXT: &str = "Save all matches with context…";
        const PIN_CONTEXT: &str = "Use matches and context as reference";
        const COMPARE_CONTEXT: &str = "Compare matches and context";
        const REVIEW: &str = "Explain current line with OpenRouter…";
        const REVIEW_ALL: &str = "Explain all matching lines with OpenRouter…";
        const REVIEW_CONTEXT: &str = "Explain current line with context…";
        const REVIEW_ALL_CONTEXT: &str = "Explain all matches with context…";
        const ATTACH: &str = "Current line";
        const ATTACH_ALL: &str = "All matching lines";
        const ATTACH_CONTEXT: &str = "Current line with context";
        const ATTACH_ALL_CONTEXT: &str = "All matches with context";
        let offer = input.offer;
        let reference = offer.and_then(|o| o.reference);
        let [pin_context, compare_context] =
            pane_text::named_excerpt_items(reference, PIN_CONTEXT, COMPARE_CONTEXT);
        let mut browse = vec![("Browse match counts…".to_owned(), 0)];
        let mut values = vec![
            MenuItem::item("browse-counts", browse[0].0.clone()),
            MenuItem::separator("exports"),
            MenuItem::item("copy-each", EACH),
            MenuItem::item("copy-unique", UNIQUE),
            MenuItem::item("copy-counts", COUNTS),
            MenuItem::item("save-each", SAVE_EACH),
            MenuItem::item("save-unique", SAVE_UNIQUE),
            MenuItem::item("save-counts", SAVE_COUNTS),
        ];
        let mut captures = Vec::new();
        if !input.capture_names.is_empty() {
            values.extend([
                MenuItem::separator("groups"),
                MenuItem::item("copy-capture-table", TABLE),
                MenuItem::item("save-capture-table", SAVE_TABLE),
            ]);
        }
        for (index, name) in input.capture_names.iter().enumerate() {
            let group = index + 1;
            let mut title = format!("Group {group}");
            if let Some(name) = name {
                title.push_str(" · ");
                let mut chars = name.chars();
                title.extend(chars.by_ref().take(32));
                if chars.next().is_some() {
                    title.push('…');
                }
            }
            let all = ValueSet::All(group);
            let unique = ValueSet::Unique(group);
            let counts = ValueSet::Counts(group);
            let actions = [
                (format!("Copy group {group}"), LineRequest::CopyValues(all)),
                (
                    format!("Copy unique values from group {group}"),
                    LineRequest::CopyValues(unique),
                ),
                (
                    format!("Copy counts for group {group}"),
                    LineRequest::CopyValues(counts),
                ),
                (format!("Save group {group}…"), LineRequest::SaveValues(all)),
                (
                    format!("Save unique values from group {group}…"),
                    LineRequest::SaveValues(unique),
                ),
                (
                    format!("Save counts for group {group}…"),
                    LineRequest::SaveValues(counts),
                ),
            ];
            let label = format!("Browse counts for group {group}…");
            let mut entries = vec![
                MenuItem::item(format!("browse-group-{group}"), label.clone()),
                MenuItem::separator(format!("exports-{group}")),
            ];
            browse.push((label, group));
            entries.extend(actions.iter().enumerate().map(|(i, (label, _))| {
                MenuItem::item(format!("group-{group}-{i}"), label.clone())
            }));
            values.push(MenuItem::submenu(format!("group-{group}"), title, entries));
            captures.extend(actions);
        }
        let mut items = vec![
            MenuItem::item("select", SELECT),
            MenuItem::item("inspect", INSPECT),
            MenuItem::item("line", LINE),
            MenuItem::item("all", ALL),
            MenuItem::item("save", SAVE),
            MenuItem::submenu("values", "Only matching text", values),
            MenuItem::submenu(
                "comparison",
                "Compare matching lines",
                pane_text::excerpt_items(reference),
            ),
            MenuItem::submenu(
                "context",
                "With context (2 lines each side)",
                [
                    MenuItem::item("line-context", LINE_CONTEXT),
                    MenuItem::item("all-context", ALL_CONTEXT),
                    MenuItem::item("save-context", SAVE_CONTEXT),
                    MenuItem::separator("compare-separator"),
                    pin_context,
                    compare_context,
                    MenuItem::separator("review-separator"),
                    MenuItem::item("review-context", REVIEW_CONTEXT),
                    MenuItem::item("review-all-context", REVIEW_ALL_CONTEXT),
                ],
            ),
            MenuItem::separator("analysis"),
            MenuItem::item("review", REVIEW),
            MenuItem::item("review-all", REVIEW_ALL),
        ];
        if offer.is_some_and(|o| o.follow_up.is_some()) {
            items.push(MenuItem::submenu(
                "attach",
                "Attach to follow-up",
                [
                    MenuItem::item("attach-current", ATTACH),
                    MenuItem::item("attach-all", ATTACH_ALL),
                    MenuItem::item("attach-context", ATTACH_CONTEXT),
                    MenuItem::item("attach-all-context", ATTACH_ALL_CONTEXT),
                ],
            ));
        }
        title_tools::button("Find copy options")
            .width(20.0)
            .height(32.0)
            .is_enabled(offer.is_some())
            .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                "Select, inspect, copy, save, compare or analyze matches",
            )))
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    let Some(mut offer) = offer else {
                        return Message::ControlIdle;
                    };
                    if let Some((_, group)) = browse.iter().find(|(name, _)| *name == label) {
                        offer.follow_up = None;
                        return Message::CopyFindLines(Action::Browse(offer, *group));
                    }
                    let (request, with_context) = match label.as_str() {
                        SELECT => return Message::SelectFindMatch(offer),
                        INSPECT => {
                            offer.follow_up = None;
                            return Message::CopyFindLines(Action::Inspect(offer));
                        }
                        LINE => (LineRequest::CopyCurrent, false),
                        ALL => (LineRequest::CopyAll, false),
                        SAVE => (LineRequest::SaveAll, false),
                        EACH => (LineRequest::CopyValues(ValueSet::All(0)), false),
                        UNIQUE => (LineRequest::CopyValues(ValueSet::Unique(0)), false),
                        COUNTS => (LineRequest::CopyValues(ValueSet::Counts(0)), false),
                        SAVE_EACH => (LineRequest::SaveValues(ValueSet::All(0)), false),
                        SAVE_UNIQUE => (LineRequest::SaveValues(ValueSet::Unique(0)), false),
                        SAVE_COUNTS => (LineRequest::SaveValues(ValueSet::Counts(0)), false),
                        TABLE => (LineRequest::CopyValues(ValueSet::Table), false),
                        SAVE_TABLE => (LineRequest::SaveValues(ValueSet::Table), false),
                        LINE_CONTEXT => (LineRequest::CopyCurrent, true),
                        ALL_CONTEXT => (LineRequest::CopyAll, true),
                        SAVE_CONTEXT => (LineRequest::SaveAll, true),
                        pane_text::PIN_EXCERPT => (LineRequest::PinAll, false),
                        pane_text::COMPARE_EXCERPT => (LineRequest::CompareAll, false),
                        PIN_CONTEXT => (LineRequest::PinAll, true),
                        COMPARE_CONTEXT => (LineRequest::CompareAll, true),
                        REVIEW | ATTACH => (LineRequest::ReviewCurrent, false),
                        REVIEW_ALL | ATTACH_ALL => (LineRequest::ReviewAll, false),
                        REVIEW_CONTEXT | ATTACH_CONTEXT => (LineRequest::ReviewCurrent, true),
                        REVIEW_ALL_CONTEXT | ATTACH_ALL_CONTEXT => (LineRequest::ReviewAll, true),
                        _ => {
                            let Some((_, request)) =
                                captures.iter().find(|(name, _)| *name == label)
                            else {
                                return Message::ControlIdle;
                            };
                            (*request, false)
                        }
                    };
                    if matches!(
                        label.as_str(),
                        ATTACH | ATTACH_ALL | ATTACH_CONTEXT | ATTACH_ALL_CONTEXT
                    ) {
                        if offer.follow_up.is_none() {
                            return Message::ControlIdle;
                        }
                    } else {
                        offer.follow_up = None;
                    }
                    Message::CopyFindLines(Action::Request(offer, request, with_context))
                }),
            ))
    }
}

impl TerminalApp {
    pub(super) fn select_find_match(&mut self, clicked: Option<Offer>) {
        let (Some(origin), Some(id)) = (self.paste_origin(), self.tabs.active_id()) else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
        else {
            return;
        };
        if !tab.find.open
            || tab.find.pending
            || !tab.find_available()
            || self.picker.is_some()
            || self.switcher.is_some()
            || tab.files.entry_dialog_open()
            || tab.files.filter_editing()
            || self.title_editor.is_some()
            || self.clipboard.is_open()
        {
            return;
        }
        let frame = tab.session.frames.load();
        let Some(result) = frame.search.as_ref().filter(|s| tab.find.matches(s)) else {
            return;
        };
        // A flyout can outlive its scan. Never select another occurrence,
        // even if the new match has the same text.
        if frame.connection_generation != origin.connection
            || clicked.is_some_and(|offer| {
                offer.origin != origin
                    || offer.epoch != tab.find.epoch
                    || result.line_target != Some(offer.target)
            })
        {
            return;
        }
        let Some(state) = w11term::copy_mode::CopyMode::from_find_match(&frame) else {
            return;
        };
        // Capture keyboard input before releasing Find, so focus-reporting
        // applications don't see a spurious return to the terminal.
        self.start_copy_mode(id, tab, state);
        drop(frame);
        if let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        {
            tab.close_find(false);
        }
        self.keyboard.set_search(false);
        self.invalidator.invalidate();
    }

    pub(super) fn inspect_find_match(
        &mut self,
        target: Option<LineTarget>,
        ctx: &ComponentContext<Self>,
    ) {
        let (
            Some(target),
            Some(origin),
            Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }),
        ) = (target, self.paste_origin(), self.tabs.active())
        else {
            return;
        };
        let offer = Offer {
            origin,
            epoch: tab.find.epoch,
            target,
            follow_up: None,
            reference: None,
        };
        self.copy_find_lines(Action::Inspect(offer), ctx);
    }

    pub(super) fn copy_find_lines(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let offer = match &action {
            Action::Inspect(offer)
            | Action::Located(offer, ..)
            | Action::Request(offer, ..)
            | Action::Ready(offer, ..)
            | Action::Browse(offer, ..)
            | Action::Counts(offer, ..) => *offer,
        };
        if self.picker.is_some() || self.paste_origin() != Some(offer.origin) {
            return;
        }
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        // Check again after the worker returns. A dialog or a previous analysis
        // may have become active while collecting a large set of matches.
        let review_blocked = matches!(
            action,
            Action::Request(_, LineRequest::ReviewCurrent | LineRequest::ReviewAll, _)
                | Action::Ready(_, Delivery::Review { .. }, ..)
        ) && !self.can_start_analysis();
        let follow_up_changed =
            offer.follow_up.is_some() && self.terminal_text_follow_up() != offer.follow_up;
        let inspecting = matches!(action, Action::Inspect(_) | Action::Located(..));
        let unsaved = inspecting && self.has_pending_history_save(offer.origin.pane);
        let dialog_blocked = (inspecting
            || matches!(
                action,
                Action::Request(_, LineRequest::PinAll | LineRequest::CompareAll, _)
                    | Action::Ready(_, Delivery::Excerpt { .. }, ..)
                    | Action::Browse(..)
                    | Action::Counts(..)
            ))
            && (!self.can_open_window_dialog()
                || self.export.pending.is_some()
                || self.switcher.is_some());
        let Some(active) = self.tabs.get_mut(id) else {
            return;
        };
        let Page::Terminal(tab) = &mut active.page else {
            return;
        };
        if !tab.find.open
            || tab.find.pending
            || tab.find.epoch != offer.epoch
            || !tab.find_available()
        {
            return;
        }
        let frame = tab.session.frames.load();
        let Some(result) = frame.search.as_ref().filter(|s| tab.find.matches(s)) else {
            return;
        };
        let changed = "Results changed. Try again.";
        let missing = "No retained command covers this match.";
        let notice = match action {
            Action::Ready(_, _, serial, _)
            | Action::Counts(_, _, serial, _)
            | Action::Located(_, serial, ..)
                if serial != tab.find.copy_serial =>
            {
                return;
            }
            _ if frame.connection_generation != offer.origin.connection
                || result.line_target != Some(offer.target) =>
            {
                changed
            }
            _ if follow_up_changed => "Conversation changed. Choose the lines again.",
            _ if review_blocked || dialog_blocked => "Finish the active review or dialog first.",
            _ if unsaved => "Finish the pending command save first.",
            Action::Inspect(_) => {
                tab.find.copy_serial += 1;
                let serial = tab.find.copy_serial;
                if let Some(link) = frame.command_for_find_match() {
                    let (reply, rx) = tokio::sync::oneshot::channel();
                    if tab
                        .session
                        .input
                        .send(Command::SearchCommand {
                            target: offer.target,
                            link,
                            reply,
                        })
                        .is_err()
                    {
                        "Pane closed"
                    } else {
                        ctx.spawn_background(move |_| {
                            let range = rx.blocking_recv().ok().flatten();
                            Message::CopyFindLines(Action::Located(offer, serial, link, range))
                        });
                        return;
                    }
                } else {
                    missing
                }
            }
            Action::Located(_, _, link, Some(range))
                if frame.command_for_find_match() == Some(link) =>
            {
                tab.find.copy_notice = None;
                drop(frame);
                let hit = command_history::OutputHit {
                    range,
                    position: None,
                };
                self.open_command_history_preview(
                    offer.origin.pane,
                    Some(link),
                    Some(Box::new(hit)),
                    None,
                    ctx,
                );
                return;
            }
            Action::Located(..) => missing,
            Action::Browse(_, group) => {
                tab.find.copy_serial += 1;
                let serial = tab.find.copy_serial;
                let (reply, rx) = tokio::sync::oneshot::channel();
                if tab
                    .session
                    .input
                    .send(Command::SearchReadCounts {
                        target: offer.target,
                        group,
                        reply,
                    })
                    .is_err()
                {
                    "Pane closed"
                } else {
                    ctx.spawn_background(move |_| {
                        let rows = rx.blocking_recv().unwrap_or(Err("Pane closed"));
                        Message::CopyFindLines(Action::Counts(offer, group, serial, rows))
                    });
                    return;
                }
            }
            Action::Counts(_, _, _, Err(reason)) => reason,
            Action::Counts(_, group, _, Ok(rows)) => {
                tab.find.copy_notice = None;
                let query = tab.find.query.clone();
                drop(frame);
                self.open_value_counts(offer.origin, offer.epoch, group, query, rows, ctx);
                return;
            }
            Action::Request(_, LineRequest::SaveAll | LineRequest::SaveValues(_), _)
                if self.export.pending.is_some() =>
            {
                "Another export is in progress"
            }
            Action::Request(_, request, with_context) => {
                tab.find.copy_serial += 1;
                let serial = tab.find.copy_serial;
                let (reply, rx) = tokio::sync::oneshot::channel();
                if tab
                    .session
                    .input
                    .send(Command::SearchReadLines {
                        target: offer.target,
                        request,
                        with_context,
                        reply,
                    })
                    .is_ok()
                {
                    let delivery = match request {
                        LineRequest::CopyCurrent if with_context => {
                            Delivery::Clipboard("Line and context copied")
                        }
                        LineRequest::CopyAll if with_context => {
                            Delivery::Clipboard("Matches and context copied")
                        }
                        LineRequest::CopyCurrent => Delivery::Clipboard("Line copied"),
                        LineRequest::CopyAll => Delivery::Clipboard("Matching lines copied"),
                        LineRequest::CopyValues(ValueSet::All(0)) => {
                            Delivery::Clipboard("Matches copied")
                        }
                        LineRequest::CopyValues(ValueSet::Unique(0)) => {
                            Delivery::Clipboard("Unique matches copied")
                        }
                        LineRequest::CopyValues(ValueSet::All(_)) => {
                            Delivery::Clipboard("Captures copied")
                        }
                        LineRequest::CopyValues(ValueSet::Unique(_)) => {
                            Delivery::Clipboard("Unique captures copied")
                        }
                        LineRequest::CopyValues(ValueSet::Counts(_)) => {
                            Delivery::Clipboard("Counts copied")
                        }
                        LineRequest::CopyValues(ValueSet::Table) => {
                            Delivery::Clipboard("Capture table copied")
                        }
                        LineRequest::PinAll => Delivery::Excerpt {
                            operation: pane_text::ExcerptAction::Pin,
                            with_context,
                        },
                        LineRequest::CompareAll => Delivery::Excerpt {
                            operation: pane_text::ExcerptAction::Compare,
                            with_context,
                        },
                        LineRequest::ReviewCurrent | LineRequest::ReviewAll => {
                            Delivery::Review { with_context }
                        }
                        LineRequest::SaveAll | LineRequest::SaveValues(_) => {
                            drop(frame);
                            let subject = if let LineRequest::SaveValues(set) = request {
                                text_export::Subject::FindValues(offer.origin, offer.epoch, set)
                            } else {
                                text_export::Subject::MatchingLines(offer.origin, offer.epoch)
                            };
                            self.capture_text_export(
                                subject,
                                move || {
                                    rx.blocking_recv()
                                        .unwrap_or(Err("Pane closed"))
                                        .map_err(str::to_owned)
                                },
                                ctx,
                            );
                            return;
                        }
                    };
                    ctx.spawn_background(move |_| {
                        let text = rx.blocking_recv().unwrap_or(Err("Pane closed"));
                        Message::CopyFindLines(Action::Ready(offer, delivery, serial, text))
                    });
                    return;
                }
                "Pane closed"
            }
            Action::Ready(_, _, _, Err(reason)) => reason,
            Action::Ready(
                _,
                Delivery::Excerpt {
                    operation,
                    with_context,
                },
                _,
                Ok(text),
            ) => {
                let (scope, notice) = if with_context {
                    ("Matches and context", "Matches and context pinned")
                } else {
                    ("Matching lines", "Matching lines pinned")
                };
                let pane = pane_text::pane_label(offer.origin.pane, &active.label);
                let label = format!("{scope} · {pane}");
                match self
                    .pane_text
                    .apply_excerpt(offer.reference, operation, label, text)
                {
                    Err(reason) => reason,
                    Ok(pane_text::ExcerptResult::Pinned(status)) => {
                        self.export.status = Some(status);
                        notice
                    }
                    Ok(pane_text::ExcerptResult::Compare(read)) => {
                        tab.find.copy_notice = None;
                        drop(frame);
                        self.inspect_pane_text(None, read, ctx);
                        return;
                    }
                }
            }
            Action::Ready(_, Delivery::Review { with_context }, _, Ok(text)) => {
                tab.find.copy_notice = None;
                drop(frame);
                if let Some(target) = offer.follow_up {
                    self.attach_scrollback(target, text, with_context, ctx);
                } else {
                    self.review_scrollback(offer.origin, text, with_context, ctx);
                }
                return;
            }
            Action::Ready(_, Delivery::Clipboard(notice), _, Ok(text)) => {
                if w11term::clipboard::write(&text).is_err() {
                    "Could not copy lines"
                } else {
                    notice
                }
            }
        };
        tab.find.copy_notice = Some((tab.find.epoch, result.selected, notice));
        ctx.sender().send(Message::FindFocus(id, tab.find.epoch, 0));
    }

    pub(super) fn copy_find_match(
        &mut self,
        clicked: Option<(u64, Arc<str>)>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.get_mut(id)
        else {
            return;
        };
        if !tab.find.open || !tab.find_available() || self.picker.is_some() {
            return;
        }
        let frame = tab.session.frames.load();
        let Some(result) = frame.search.as_ref().filter(|s| tab.find.matches(s)) else {
            return;
        };
        let Some(MatchText::Complete(text)) = &result.matched_text else {
            return;
        };
        // A button can be queued just before a query change, navigation or
        // new output. Never substitute different text for the offered value.
        if let Some((epoch, offered)) = &clicked
            && (*epoch != tab.find.epoch || offered != text)
        {
            return;
        }
        tab.find.copy_serial += 1;
        let notice = if w11term::clipboard::write(text).is_ok() {
            "Match copied"
        } else {
            "Could not copy match"
        };
        tab.find.copy_notice = Some((tab.find.epoch, result.selected, notice));
        if clicked.is_some() {
            ctx.sender().send(Message::FindFocus(id, tab.find.epoch, 0));
        }
    }

    pub(super) fn find_copy_button(
        &self,
        tab: &LiveTab,
        frame: &Snapshot,
        ctx: &ViewContext<Self>,
    ) -> View {
        let epoch = tab.find.epoch;
        let origin = self.paste_origin();
        let result = frame.search.as_ref().filter(|s| tab.find.matches(s));
        let text = result.and_then(|s| s.matched_text.as_ref());
        let offered = match text {
            Some(MatchText::Complete(text)) => Some(text.clone()),
            _ => None,
        };
        let offer = origin.and_then(|origin| {
            Some(Offer {
                origin,
                epoch,
                target: result?.line_target?,
                follow_up: self.terminal_text_follow_up(),
                reference: self.pane_text.excerpt_target(),
            })
        });
        let primary = title_tools::button("Copy current match")
            .width(28.0)
            .height(32.0)
            .is_enabled(offered.is_some())
            .on_click(ctx.callback(move |_| {
                offered.as_ref().map_or(Message::ControlIdle, |text| {
                    Message::CopyFind(origin, epoch, text.clone())
                })
            }))
            .content(FontIcon::new().glyph("\u{e8c8}"))
            .tooltip_with(title_tools::below("Copy current match · Ctrl+Shift+C"));
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((
                primary,
                View::component::<LineMenu>(MenuInput {
                    offer,
                    capture_names: result.map(|s| s.capture_names.clone()).unwrap_or_default(),
                    sender: ctx.sender(),
                }),
            ))
    }
}
