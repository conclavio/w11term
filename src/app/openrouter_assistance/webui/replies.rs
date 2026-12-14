//! Local read position for an exported snapshot. Only an explicit action
//! advances it. Older text lives only in the open reader, for instant reveal.
use super::*;

pub(in crate::app::openrouter_assistance) struct Snapshot {
    pub(in crate::app::openrouter_assistance) link: Arc<api::CreatedChat>,
    read: Option<api::ReadPosition>,
}

impl Snapshot {
    pub(in crate::app::openrouter_assistance) fn new(link: Arc<api::CreatedChat>) -> Self {
        Self { link, read: None }
    }
}

pub(super) struct Batch {
    ticket: Arc<()>,
    latest: api::ReadPosition,
    earlier: Vec<api::Message>,
    omitted: bool,
    marked: bool,
}

impl Batch {
    fn can_change(&self, reader: Option<&Reader>) -> bool {
        reader.is_none_or(|r| r.review_page.is_none() && !r.find.active())
    }

    pub(super) fn controls(
        &self,
        id: TabId,
        reader: Option<&Reader>,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let count = reader.map_or(0, |r| r.messages.len());
        let button = |label: String, read| {
            let ticket = self.ticket.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(self.can_change(reader))
                .on_click(ctx.callback(move |_| event(id, Action::MarkRead(ticket.clone(), read))))
                .content(label)
        };
        let mut fields = Vec::new();
        if !self.marked && count > 0 {
            let unit = if count == 1 { "message" } else { "messages" };
            fields.push(KeyedView::new(
                "mark",
                button(format!("Mark {count} {unit} as read"), true),
            ));
        }
        if !self.earlier.is_empty() || self.marked {
            let label = if self.earlier.is_empty() {
                "Clear read mark"
            } else {
                "Show all since export"
            };
            fields.push(KeyedView::new("reset", button(label.into(), false)));
        }
        KeyedView::new(
            "read-position",
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(6.)
                .keyed_children(fields),
        )
    }

    fn reveal(&mut self, current: &mut Option<Reader>) {
        if self.earlier.is_empty() {
            return;
        }
        let mut all = Reader::new(
            "Messages since export".into(),
            Chat {
                messages: std::mem::take(&mut self.earlier),
                omitted: self.omitted,
            },
        );
        // Default checking applies to new text only. Revealing older replies
        // must never add them to a quote or overwrite a reviewed excerpt.
        for message in &mut all.messages {
            message.quote = Quote::Omit;
        }
        if let Some(recent) = current {
            all.messages.append(&mut recent.messages);
            all.page = recent.page;
        }
        *current = Some(all);
    }
}

impl PageState {
    pub(super) fn receive_replies(&mut self, result: api::Updates) {
        let (Some(web), Some(snapshot)) = (self.web.as_deref_mut(), self.created_chat.as_mut())
        else {
            return;
        };
        if !web
            .exported
            .as_ref()
            .is_some_and(|link| Arc::ptr_eq(link, &snapshot.link))
        {
            return;
        }
        match result {
            api::Updates::Generating => {
                self.status = Some(
                    "Open WebUI is still generating a reply. Check again when it finishes.".into(),
                )
            }
            api::Updates::Unchanged => {
                snapshot.read = None;
                self.status = Some("No new user or assistant messages since export.".into());
            }
            api::Updates::Added(mut chat, latest) => {
                let count = snapshot
                    .read
                    .as_ref()
                    .and_then(|read| latest.matching_prefix(read));
                if snapshot.read.is_some() && count.is_none() {
                    snapshot.read = None;
                    self.status =
                        Some("Earlier messages changed. Showing all replies since export.".into());
                }
                let newer = chat.messages.split_off(count.unwrap_or(0));
                let earlier = std::mem::replace(&mut chat.messages, newer);
                let marked = chat.messages.is_empty();
                let omitted = chat.omitted;
                if marked {
                    self.status = Some("No new messages since your read mark.".into());
                } else {
                    let title = if earlier.is_empty() {
                        "Messages since export"
                    } else {
                        "New messages since your read mark"
                    };
                    web.reader = Some(Reader::new(title.into(), chat));
                }
                web.replies = Some(Batch {
                    ticket: Arc::new(()),
                    earlier,
                    latest,
                    marked,
                    omitted,
                });
            }
        }
    }

    pub(super) fn mark_replies(&mut self, ticket: Arc<()>, read: bool) {
        let (Some(web), Some(snapshot)) = (self.web.as_deref_mut(), self.created_chat.as_mut())
        else {
            return;
        };
        let Some(batch) = &mut web.replies else {
            return;
        };
        if !web
            .exported
            .as_ref()
            .is_some_and(|link| Arc::ptr_eq(link, &snapshot.link))
            || !Arc::ptr_eq(&ticket, &batch.ticket)
            || !batch.can_change(web.reader.as_ref())
        {
            return;
        }
        if read && !batch.marked && web.reader.is_some() {
            snapshot.read = Some(batch.latest.clone());
            self.status =
                Some("Marked as read in this tab. The next check will show newer messages.".into());
        } else if !read && snapshot.read.is_some() {
            snapshot.read = None;
            batch.reveal(&mut web.reader);
            self.status = Some("Read mark cleared. Showing all messages since export.".into());
        } else {
            return;
        }
        batch.marked = read;
        batch.ticket = Arc::new(());
    }
}
