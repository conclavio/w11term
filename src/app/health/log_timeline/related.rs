use super::*;

const OPEN: &str = "Open another source at this time…";

pub(super) fn button(browser: &Browser, entry: usize, ctx: &ViewContext<TerminalApp>) -> View {
    let hit = &browser.report.timeline[entry];
    if entry_instant(hit).is_none() {
        return View::empty();
    }
    let sources: Vec<_> = browser
        .report
        .files
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != hit.file_index && browser.report.can_relink(*index))
        .map(|(index, source)| {
            let name = source.path.file_name().unwrap_or(source.path.as_os_str());
            let endpoint = source.endpoint.as_deref().unwrap_or_default();
            let label = format!(
                "{} · {} · Source {}",
                visible(&name.to_string_lossy(), 120),
                visible(endpoint, 100),
                index + 1
            );
            (index, label)
        })
        .collect();
    if sources.is_empty() {
        return View::empty();
    }
    View::component::<RelatedMenu>(Input {
        visit: browser.visit.clone(),
        entry,
        sources,
        enabled: !browser.sources.busy(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    entry: usize,
    sources: Vec<(usize, String)>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit)
            && self.entry == other.entry
            && self.sources == other.sources
            && self.enabled == other.enabled
    }
}

struct RelatedMenu;

impl Component for RelatedMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let entry = input.entry;
        let sources = input.sources.clone();
        let items = sources
            .iter()
            .map(|(index, label)| MenuItem::item(format!("source-{index}"), label))
            .collect::<Vec<_>>();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(OPEN)
            .is_enabled(input.enabled)
            .content(OPEN)
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    sources.iter().find(|(_, name)| *name == label).map_or(
                        Message::ControlIdle,
                        |(source, _)| {
                            message(Action::OpenSourceAtTime(visit.clone(), entry, *source))
                        },
                    )
                }),
            ))
    }
}
