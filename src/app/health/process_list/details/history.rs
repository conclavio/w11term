//! Jump within a bounded path of local process inspections. The label is
//! presentation only. A retained visit identifies the exact snapshot.
use super::*;

#[derive(Clone)]
pub enum Destination {
    Previous,
    Saved(Arc<()>),
    Origin,
}

impl Destination {
    pub(super) fn prepare(self, path: &mut Vec<Inspection>) -> bool {
        match self {
            Self::Previous => {}
            Self::Saved(visit) => {
                let Some(index) = path
                    .iter()
                    .position(|item| Arc::ptr_eq(&item.visit, &visit))
                else {
                    return false;
                };
                // Keep the requested entry at the top for the ordinary Back
                // handler to restore with a fresh callback identity.
                path.truncate(index + 1);
            }
            Self::Origin => path.clear(),
        }
        true
    }
}

pub(super) fn back_row(
    current: &Inspection,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let browser = app.health.processes.as_ref();
    let origin = if browser
        .and_then(|list| list.triage_origin(&app.triage))
        .is_some()
    {
        "Back to Linux triage"
    } else if current.from_overview {
        "Back to Health"
    } else {
        "Back to processes"
    };
    let path = browser
        .map(|list| list.inspection_path.as_slice())
        .unwrap_or_default();
    let visit = current.visit.clone();
    let button = Button::new().style(ButtonStyle::Subtle).on_click(
        ctx.callback(move |_| dispatch(Action::Back(visit.clone(), Destination::Previous))),
    );
    let Some(last) = path.last() else {
        return button.content(origin);
    };
    let entries = path
        .iter()
        .rev()
        .map(|item| {
            let name = w11term::diagnostic_text::approval_text_preview(&item.target.name, 40);
            let mut title = format!("PID {}", item.target.pid);
            if !name.is_empty() {
                title.push_str(" · ");
                title.push_str(&name);
            }
            (title, item.visit.clone())
        })
        .collect();
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .children((
            button.content(format!("Back to PID {}", last.target.pid)),
            View::component::<JumpMenu>(Input {
                visit: current.visit.clone(),
                entries,
                origin,
                sender: ctx.sender(),
            }),
        ))
}

struct JumpMenu;

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    entries: Vec<(String, Arc<()>)>,
    origin: &'static str,
    sender: LocalSender<Message>,
}

// Each push, pop or pane transfer gives the visible inspector a fresh visit.
// Keep an open menu mounted during unrelated updates on that visit.
impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.origin == other.origin
    }
}

impl Component for JumpMenu {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let mut items = vec![
            MenuItem::item("origin", input.origin),
            MenuItem::separator("visits"),
        ];
        items.extend(input.entries.iter().enumerate().map(|(index, (title, _))| {
            MenuItem::item(format!("inspection-{index}"), title.clone())
        }));
        let entries = input.entries.clone();
        let visit = input.visit.clone();
        let origin = input.origin;
        let label = "Jump back to process";
        title_tools::button(label)
            .width(30.)
            .height(30.)
            .content(
                FontIcon::new()
                    .glyph("\u{e70d}")
                    .tooltip_with(title_tools::below(label)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |choice: String| {
                    let destination = if choice == origin {
                        Destination::Origin
                    } else if let Some((_, saved)) =
                        entries.iter().find(|(title, _)| title == &choice)
                    {
                        Destination::Saved(saved.clone())
                    } else {
                        return Message::ControlIdle;
                    };
                    dispatch(Action::Back(visit.clone(), destination))
                }),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::loading_details;
    use super::*;

    #[test]
    fn jump_rejects_stale_visits_and_pops_to_the_exact_snapshot() {
        let mut path: Vec<_> = (0..4).map(|_| loading_details(false)).collect();
        let wanted = path[1].visit.clone();
        let discarded = path[2].visit.clone();
        assert!(!Destination::Saved(Arc::new(())).prepare(&mut path));
        assert!(Destination::Previous.prepare(&mut path));
        assert_eq!(path.len(), 4);
        assert!(Destination::Saved(wanted.clone()).prepare(&mut path));
        assert_eq!(path.len(), 2);
        assert!(Arc::ptr_eq(&path.pop().unwrap().visit, &wanted));
        assert!(!Destination::Saved(discarded).prepare(&mut path));
        assert_eq!(path.len(), 1);
        assert!(Destination::Origin.prepare(&mut path));
        assert!(path.is_empty());
    }
}
