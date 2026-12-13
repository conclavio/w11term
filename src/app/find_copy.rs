use super::*;
use w11term::search::MatchText;
use w11term::terminal::Snapshot;

impl TerminalApp {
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
        let text = frame
            .search
            .as_ref()
            .filter(|s| tab.find.matches(s))
            .and_then(|s| s.matched_text.as_ref());
        let offered = match text {
            Some(MatchText::Complete(text)) => Some(text.clone()),
            _ => None,
        };
        title_tools::button("Copy current match")
            .height(32.0)
            .is_enabled(offered.is_some())
            .on_click(ctx.callback(move |_| {
                offered.as_ref().map_or(Message::ControlIdle, |text| {
                    Message::CopyFind(origin, epoch, text.clone())
                })
            }))
            .content(FontIcon::new().glyph("\u{e8c8}"))
            .tooltip_with(title_tools::below("Copy current match · Ctrl+Shift+C"))
    }
}
