//! The bell watches the current query once. Its arrow offers rate-limited repeats.
use super::*;
use w11term::events::{MatchInterval, MatchWatch};
use w11term::search::saved::Query;

#[derive(Clone, PartialEq)]
pub struct Offer {
    origin: clipboard_paste::Origin,
    epoch: u64,
    query: Query,
    watch: MatchWatch,
}

#[derive(Clone)]
struct Input {
    offer: Option<Offer>,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        self.offer == other.offer
    }
}

pub(super) const INTERVALS: [(&str, MatchInterval); 3] = [
    ("At most once every 10 seconds", MatchInterval::TenSeconds),
    ("At most once a minute", MatchInterval::Minute),
    ("At most once every 5 minutes", MatchInterval::FiveMinutes),
];

pub(super) fn short(interval: MatchInterval) -> &'static str {
    match interval {
        MatchInterval::TenSeconds => "10s",
        MatchInterval::Minute => "1m",
        MatchInterval::FiveMinutes => "5m",
    }
}

// A frame from the terminal must not dismiss the open flyout.
struct Bell;
impl Component for Bell {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let offer = input.offer.clone();
        let armed = offer.as_ref().is_some_and(|o| o.watch.armed());
        let label = if armed {
            attention::output::CANCEL_MATCH_LABEL
        } else {
            "Notify on next matching line"
        };
        let interval = offer.as_ref().and_then(|o| o.watch.repeat());
        let tip = interval.map_or_else(
            || label.to_owned(),
            |i| format!("{label} · Repeats at most once every {}", short(i)),
        );
        let bell = title_tools::button(label)
            .height(32.0)
            .is_enabled(offer.is_some())
            .on_click(input.sender.callback(move |_| {
                offer
                    .clone()
                    .map_or(Message::ControlIdle, |o| Message::WatchFind(o, None))
            }))
            .content(FontIcon::new().glyph(if armed { "\u{e7ed}" } else { "\u{e7e7}" }))
            .tooltip_with(title_tools::below(tip));
        let offer = input.offer.clone();
        let options = if armed {
            interval.map_or_else(View::empty, |i| {
                TextBlock::new()
                    .vertical_alignment(VerticalAlignment::Center)
                    .font_size(12.0)
                    .text(short(i))
                    .tooltip_with(title_tools::below(
                        "Minimum interval between matching line alerts",
                    ))
            })
        } else {
            let items = INTERVALS.map(|(name, i)| MenuItem::item(short(i), name));
            title_tools::button("Repeat matching line notifications")
                .width(20.0)
                .height(32.0)
                .is_enabled(offer.is_some())
                .content(
                    TextBlock::new()
                        .text("▾")
                        .tooltip_with(title_tools::below("Repeat matching line notifications")),
                )
                .menu(Menu::new(
                    items,
                    input.sender.callback(move |label: String| {
                        let Some((_, interval)) =
                            INTERVALS.into_iter().find(|(name, _)| *name == label)
                        else {
                            return Message::ControlIdle;
                        };
                        offer.clone().map_or(Message::ControlIdle, |o| {
                            Message::WatchFind(o, Some(interval))
                        })
                    }),
                ))
        };
        StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((bell, options))
    }
}

impl TerminalApp {
    pub(super) fn find_bell(
        &self,
        tab: &LiveTab,
        frame: &w11term::terminal::Snapshot,
        ctx: &ViewContext<Self>,
    ) -> View {
        let offer = tab
            .session
            .events
            .match_watch()
            .filter(|watch| {
                watch.armed()
                    || frame.search.as_ref().is_some_and(|result| {
                        tab.find.matches(result)
                            && !result.query.is_empty()
                            && result.error.is_none()
                    })
            })
            .zip(self.paste_origin())
            .map(|(watch, origin)| Offer {
                origin,
                epoch: tab.find.epoch,
                query: tab.find.entry(),
                watch,
            });
        View::component::<Bell>(Input {
            offer,
            sender: ctx.sender(),
        })
    }

    pub(super) fn watch_find(&self, offer: Offer, repeat: Option<MatchInterval>) {
        if self.paste_origin() == Some(offer.origin)
            && let Some(AppTab {
                page: Page::Terminal(tab),
                ..
            }) = self.tabs.active()
            && tab.find.open
            && tab.find_available()
            && tab.find.epoch == offer.epoch
            && (offer.watch.armed() || tab.find.entry() == offer.query)
        {
            let _ = tab
                .session
                .input
                .send(Command::WatchFind(offer.watch, repeat));
        }
    }
}
