use super::*;

pub struct BookmarkCopy {
    launch: Arc<()>,
    target: Target,
    key: BookmarkKey,
    observed: w11term::terminal::BookmarkRevision,
}

impl Picker {
    fn selected_bookmark(
        &self,
    ) -> Option<(Target, BookmarkKey, w11term::terminal::BookmarkRevision)> {
        if !self.bookmark_search_ready() {
            return None;
        }
        let row = self
            .commands
            .rows
            .get(self.selected)
            .filter(|r| r.enabled)?;
        let CommandId::OpenScrollbackBookmark(origin, screen, key) = row.id else {
            return None;
        };
        let target = Target { origin, screen };
        let entry = self.bookmarks.report.as_ref()?.entry(target, key)?;
        Some((target, key, entry.observed))
    }

    pub(in crate::app) fn bookmark_copy(&self) -> Option<Arc<BookmarkCopy>> {
        let (target, key, observed) = self.selected_bookmark()?;
        Some(Arc::new(BookmarkCopy {
            launch: self.launch.clone(),
            target,
            key,
            observed,
        }))
    }

    pub(super) fn matches_copy(&self, request: &BookmarkCopy) -> bool {
        Arc::ptr_eq(&self.launch, &request.launch)
            && self.selected_bookmark() == Some((request.target, request.key, request.observed))
    }
}

impl TerminalApp {
    pub(in crate::app) fn copy_bookmark_line(
        &mut self,
        request: Arc<BookmarkCopy>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| p.matches_copy(&request)) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let Some((_, live, _)) = self.bookmark_frame(scope, request.target) else {
            return;
        };
        let (reply, receiver) = oneshot::channel();
        let _ = live.session.input.send(Command::ReadBookmarkLine {
            screen: request.target.screen,
            key: request.key,
            observed: request.observed,
            reply,
        });
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.copy = Some(request.clone());
        state.copied = None;
        let unavailable = Err("Cannot read this bookmark. Press F5 to refresh.");
        let rejected = Message::BookmarkCopied(request.clone(), unavailable.clone());
        ctx.spawn_background_with_rejection(
            move |_| {
                let text = text_search::wait_for_query(
                    async move { tokio::time::timeout(TIMEOUT, receiver).await.ok()?.ok() },
                    None,
                )
                .flatten()
                .unwrap_or(unavailable);
                Message::BookmarkCopied(request, text)
            },
            rejected,
        );
        self.focus_picker_input(0, ctx);
    }

    pub(in crate::app) fn bookmark_copied(
        &mut self,
        request: Arc<BookmarkCopy>,
        result: Result<String, &'static str>,
    ) {
        let Some(picker) = self.picker.as_ref().filter(|p| {
            p.bookmarks
                .copy
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(pending, &request))
                && p.matches_copy(&request)
        }) else {
            return;
        };
        let Mode::Commands(Search::Bookmarks(scope)) = picker.mode else {
            return;
        };
        let Some((_, _, frame)) = self.bookmark_frame(scope, request.target) else {
            return;
        };
        if frame
            .scrollback_bookmarks
            .binary_search(&request.key.row)
            .is_err()
        {
            return;
        }
        let status = match result {
            Err(error) => error,
            Ok(text) if w11term::clipboard::write(&text).is_ok() => "Bookmarked line copied",
            Ok(_) => "Could not copy bookmarked line.",
        };
        let state = &mut self.picker.as_mut().unwrap().bookmarks;
        state.copy = None;
        state.copied = Some((request, status));
    }
}
