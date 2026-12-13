use super::*;
use w11term::search::{LineRequest, LineTarget, MatchText};
use w11term::terminal::Snapshot;

#[derive(Clone, Copy, PartialEq)]
pub struct Offer {
    origin: clipboard_paste::Origin,
    epoch: u64,
    target: LineTarget,
}

pub enum Action {
    Request(Offer, LineRequest),
    Ready(Offer, &'static str, u64, Result<String, &'static str>),
}

#[derive(Clone)]
struct MenuInput {
    offer: Option<Offer>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.offer == other.offer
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
        const ALL: &str = "Copy all matching lines";
        const SAVE: &str = "Save all matching lines…";
        let offer = input.offer;
        title_tools::button("Find copy options")
            .width(20.0)
            .height(32.0)
            .is_enabled(offer.is_some())
            .content(
                TextBlock::new()
                    .text("▾")
                    .tooltip_with(title_tools::below("Copy or save matching lines")),
            )
            .menu(Menu::new(
                [
                    MenuItem::item("line", LINE),
                    MenuItem::item("all", ALL),
                    MenuItem::item("save", SAVE),
                ],
                input.sender.callback(move |label: String| {
                    let Some(offer) = offer else {
                        return Message::ControlIdle;
                    };
                    let request = match label.as_str() {
                        LINE => LineRequest::CopyCurrent,
                        ALL => LineRequest::CopyAll,
                        SAVE => LineRequest::SaveAll,
                        _ => return Message::ControlIdle,
                    };
                    Message::CopyFindLines(Action::Request(offer, request))
                }),
            ))
    }
}

impl TerminalApp {
    pub(super) fn copy_find_lines(&mut self, action: Action, ctx: &ComponentContext<Self>) {
        let offer = match &action {
            Action::Request(offer, _) | Action::Ready(offer, ..) => *offer,
        };
        if self.picker.is_some() || self.paste_origin() != Some(offer.origin) {
            return;
        }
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
        let notice = match action {
            Action::Ready(_, _, serial, _) if serial != tab.find.copy_serial => return,
            _ if result.line_target != Some(offer.target) => changed,
            Action::Request(_, LineRequest::SaveAll) if self.export.pending.is_some() => {
                "Another export is in progress"
            }
            Action::Request(_, request) => {
                tab.find.copy_serial += 1;
                let serial = tab.find.copy_serial;
                let (reply, rx) = tokio::sync::oneshot::channel();
                if tab
                    .session
                    .input
                    .send(Command::SearchReadLines {
                        target: offer.target,
                        request,
                        reply,
                    })
                    .is_ok()
                {
                    let notice = match request {
                        LineRequest::CopyCurrent => "Line copied",
                        LineRequest::CopyAll => "Matching lines copied",
                        LineRequest::SaveAll => {
                            drop(frame);
                            self.capture_text_export(
                                text_export::Subject::MatchingLines(offer.origin, offer.epoch),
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
                        Message::CopyFindLines(Action::Ready(offer, notice, serial, text))
                    });
                    return;
                }
                "Pane closed"
            }
            Action::Ready(_, _, _, Err(reason)) => reason,
            Action::Ready(_, notice, _, Ok(text)) => {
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
                    sender: ctx.sender(),
                }),
            ))
    }
}
