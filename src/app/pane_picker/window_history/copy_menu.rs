use super::*;
use std::ops::Range;

type Offer = (Selection, Option<Range<usize>>);

#[derive(Clone)]
struct Input {
    launch: Arc<()>,
    offer: Option<Offer>,
    sender: LocalSender<Message>,
}

// Incoming terminal frames must not tear down a menu while it is open.
impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.launch, &other.launch) && self.offer == other.offer
    }
}

pub(super) fn view(launch: Arc<()>, offer: Option<Offer>, sender: LocalSender<Message>) -> View {
    View::component::<CopyMenu>(Input {
        launch,
        offer,
        sender,
    })
}

struct CopyMenu;

impl Component for CopyMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        const OUTPUT: &str = "Copy command output";
        const LINE: &str = "Copy matching output line";
        let Input {
            launch,
            offer,
            sender,
        } = input.clone();
        let line = if matches!(offer, Some((_, Some(_)))) {
            MenuItem::item("line", LINE)
        } else {
            MenuItem::disabled("line", LINE)
        };
        title_tools::button("Copy output options")
            .width(20.0)
            .height(32.0)
            .is_enabled(offer.is_some())
            .content(TextBlock::new().text("▾").tooltip_with(title_tools::below(
                "Copy the captured output or the matching line",
            )))
            .menu(Menu::new(
                [MenuItem::item("output", OUTPUT), line],
                sender.callback(move |choice: String| {
                    let Some((target, hit)) = &offer else {
                        return Message::ControlIdle;
                    };
                    let part = match (choice.as_str(), hit) {
                        (OUTPUT, _) => CopyPart::Output,
                        (LINE, Some(range)) => CopyPart::MatchingLine {
                            start: range.start,
                            end: range.end,
                        },
                        _ => return Message::ControlIdle,
                    };
                    Message::WindowHistory(Action::Copy(launch.clone(), *target, part))
                }),
            ))
    }
}
