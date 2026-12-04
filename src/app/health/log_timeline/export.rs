use super::*;

const EXPORT: &str = "Export SSH log timeline";
const MARKDOWN: &str = "Save as Markdown…";
const MATCHING_MARKDOWN: &str = "Save matching entries as Markdown…";
const BUNDLE: &str = "Save portable bundle…";

pub(super) fn button(
    visit: &Arc<()>,
    enabled: bool,
    save_label: Option<String>,
    can_bundle: bool,
    can_export_matches: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<ExportMenu>(MenuInput {
        visit: visit.clone(),
        enabled,
        save_label,
        can_bundle,
        can_export_matches,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    visit: Arc<()>,
    enabled: bool,
    save_label: Option<String>,
    can_bundle: bool,
    can_export_matches: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.enabled == other.enabled
            && self.save_label == other.save_label
            && self.can_bundle == other.can_bundle
            && self.can_export_matches == other.can_export_matches
    }
}

struct ExportMenu;

impl Component for ExportMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let save_label = input.save_label.clone();
        let mut items = Vec::new();
        if let Some(label) = &save_label {
            items.push(MenuItem::item("report", label));
        }
        items.push(MenuItem::item("markdown", MARKDOWN));
        if input.can_export_matches {
            items.push(MenuItem::item("matching-markdown", MATCHING_MARKDOWN));
        }
        items.push(if input.can_bundle {
            MenuItem::item("bundle", BUNDLE)
        } else {
            MenuItem::disabled("bundle", BUNDLE)
        });
        title_tools::button(EXPORT)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e72d}")
                    .tooltip_with(title_tools::below(EXPORT)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    let action = match label.as_str() {
                        MARKDOWN => Action::SaveMarkdown(visit.clone()),
                        MATCHING_MARKDOWN => Action::SaveMatchingMarkdown(visit.clone()),
                        BUNDLE => Action::SaveBundle(visit.clone()),
                        label if save_label.as_deref() == Some(label) => {
                            Action::Save(visit.clone())
                        }
                        _ => return Message::ControlIdle,
                    };
                    message(action)
                }),
            ))
    }
}
