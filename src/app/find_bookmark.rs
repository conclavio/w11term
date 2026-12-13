use super::*;
use w11term::search::{MatchBookmark, SearchOptions};
use w11term::terminal::Snapshot;

impl TerminalApp {
    pub(super) fn bookmark_find(
        &self,
        clicked: Option<(u64, MatchBookmark)>,
        context: &ComponentContext<Self>,
    ) {
        let Some(id) = self.tabs.active_id() else {
            return;
        };
        let Some(AppTab {
            page: Page::Terminal(tab),
            ..
        }) = self.tabs.active()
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
        let Some(target) = result.bookmark else {
            return;
        };
        if clicked.is_some_and(|expected| expected != (tab.find.epoch, target)) {
            return;
        }
        let _ = tab.session.input.send(Command::ToggleMatchBookmark {
            target,
            query: result.query.clone(),
            options: SearchOptions {
                sensitive: result.sensitive,
                regex: result.regex,
                whole_word: result.whole_word,
            },
        });
        if clicked.is_some() {
            context
                .sender()
                .send(Message::FindFocus(id, tab.find.epoch, 0));
        }
    }

    pub(super) fn find_bookmark_button(
        &self,
        tab: &LiveTab,
        frame: &Snapshot,
        context: &ViewContext<Self>,
    ) -> View {
        let epoch = tab.find.epoch;
        let origin = self.paste_origin();
        let target = frame
            .search
            .as_ref()
            .filter(|s| tab.find.matches(s))
            .and_then(|s| s.bookmark);
        let marked = target.is_some_and(|t| t.marked());
        let name = if marked {
            "Remove bookmark from match"
        } else {
            "Bookmark current match"
        };
        let hint = self
            .appearance
            .read()
            .unwrap()
            .shortcuts
            .get(KeyAction::ToggleBookmark.binding())
            .map_or_else(|| name.to_owned(), |key| format!("{name} · {key}"));
        title_tools::button(name)
            .height(32.0)
            .is_enabled(target.is_some())
            .on_click(context.callback(move |_| {
                target.map_or(Message::ControlIdle, |target| {
                    Message::BookmarkFind(origin, epoch, target)
                })
            }))
            .content(FontIcon::new().glyph(if marked { "\u{e735}" } else { "\u{e734}" }))
            .tooltip_with(title_tools::below(hint))
    }
}
