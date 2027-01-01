use super::*;
use std::ops::Range;

type Offer = (Selection, Option<Range<usize>>);

#[derive(Clone)]
struct Input {
    launch: Arc<()>,
    offer: Option<Offer>,
    can_copy_markdown: bool,
    can_save: bool,
    sender: LocalSender<Message>,
}

// Incoming terminal frames must not tear down a menu while it is open.
impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.launch, &other.launch)
            && self.offer == other.offer
            && self.can_copy_markdown == other.can_copy_markdown
            && self.can_save == other.can_save
    }
}

pub(super) fn view(
    launch: Arc<()>,
    offer: Option<Offer>,
    can_copy_markdown: bool,
    can_save: bool,
    sender: LocalSender<Message>,
) -> View {
    View::component::<CopyMenu>(Input {
        launch,
        offer,
        can_copy_markdown,
        can_save,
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
        const MARKDOWN: &str = "Copy command and output as Markdown";
        const LINE: &str = "Copy matching output line";
        const SAVE: &str = text_export::COMMAND_OUTPUT_LABEL;
        const READ: &str = command_history::OPEN_READER;
        let Input {
            launch,
            offer,
            can_copy_markdown,
            can_save,
            sender,
        } = input.clone();
        let line = if matches!(offer, Some((_, Some(_)))) {
            MenuItem::item("line", LINE)
        } else {
            MenuItem::disabled("line", LINE)
        };
        let markdown = if can_copy_markdown {
            MenuItem::item("markdown", MARKDOWN)
        } else {
            MenuItem::disabled("markdown", MARKDOWN)
        };
        let save = if can_save {
            MenuItem::item("save", SAVE)
        } else {
            MenuItem::disabled("save", SAVE)
        };
        title_tools::button("Command output options")
            .width(20.0)
            .height(32.0)
            .is_enabled(offer.is_some())
            .content(
                TextBlock::new()
                    .text("▾")
                    .tooltip_with(title_tools::below("Copy, read or save command output")),
            )
            .menu(Menu::new(
                [
                    MenuItem::item("output", OUTPUT),
                    line,
                    markdown,
                    MenuItem::item("reader", READ),
                    save,
                ],
                sender.callback(move |choice: String| {
                    let Some((target, hit)) = &offer else {
                        return Message::ControlIdle;
                    };
                    if choice == READ {
                        return Message::WindowHistory(Action::ReadOutput(launch.clone(), *target));
                    }
                    if choice == SAVE && can_save {
                        return Message::WindowHistory(Action::SaveOutput(launch.clone(), *target));
                    }
                    let part = match (choice.as_str(), hit) {
                        (OUTPUT, _) => CopyPart::Output,
                        (MARKDOWN, _) if can_copy_markdown => CopyPart::Markdown,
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
