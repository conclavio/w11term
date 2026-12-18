//! Jump within a bounded path of local process inspections. The label is
//! presentation only. A retained visit identifies the exact snapshot.
use super::*;

#[derive(Clone)]
pub enum Destination {
    Previous,
    Saved(Arc<()>),
    Origin,
}

pub(super) enum Back {
    Stale,
    Restored,
    Origin,
}

impl Browser {
    // Move the snapshots rather than copying argv or repeating /proc reads.
    // New lookups drop the forward branch, so the combined path stays bounded.
    pub(super) fn back_in_history(&mut self, destination: Destination) -> Back {
        let path = &mut self.inspection_path;
        let index = match destination {
            Destination::Previous => path.len().checked_sub(1),
            Destination::Saved(visit) => {
                let Some(index) = path
                    .iter()
                    .position(|item| Arc::ptr_eq(&item.visit, &visit))
                else {
                    return Back::Stale;
                };
                Some(index)
            }
            Destination::Origin => None,
        };
        let Some(index) = index else {
            path.clear();
            self.inspection_forward.clear();
            return Back::Origin;
        };
        if let Some(current) = self.inspection.take()
            && !current.loading()
        {
            self.inspection_forward.push(current);
        }
        self.inspection_forward
            .extend(path.drain(index + 1..).rev());
        let mut previous = path.pop().expect("resolved history entry");
        previous.visit = Arc::new(());
        self.inspection = Some(previous);
        Back::Restored
    }

    pub(super) fn go_forward(&mut self, visit: &Arc<()>) {
        if let Some(current) = self.inspection.as_mut()
            && Arc::ptr_eq(&current.visit, visit)
            && !current.loading()
            && let Some(mut next) = self.inspection_forward.pop()
        {
            next.visit = Arc::new(());
            self.inspection_path.push(std::mem::replace(current, next));
        }
    }
}

impl Panel {
    pub(in crate::app) fn process_forward(&self) -> Option<Message> {
        let browser = self.processes.as_ref()?;
        browser.inspection_forward.last()?;
        let visit = &browser.inspection()?.visit;
        self.active_details(visit)?;
        Some(dispatch(Action::Forward(visit.clone())))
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
    let forward = browser
        .and_then(|list| list.inspection_forward.last())
        .map_or_else(View::empty, |next| {
            let visit = current.visit.clone();
            process_tools::button(
                &format!("Forward to PID {}", next.target.pid),
                "\u{e72a}",
                !current.loading(),
                ctx.callback(move |_| dispatch(Action::Forward(visit.clone()))),
            )
        });
    let Some(last) = path.last() else {
        return StackPanel::new()
            .orientation(Orientation::Horizontal)
            .children((button.content(origin), forward));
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
            forward,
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

    fn finished(pid: u32) -> Inspection {
        let mut item = loading_details(false);
        item.target.pid = NonZeroU32::new(pid).unwrap();
        item.state = State::Error("access denied".into());
        item
    }

    #[test]
    fn jump_keeps_forward_order_and_retires_stale_visits() {
        let mut browser = Browser {
            inspection_path: (1..4).map(finished).collect(),
            inspection: Some(finished(4)),
            ..Default::default()
        };
        let wanted = browser.inspection_path[0].visit.clone();
        assert!(matches!(
            browser.back_in_history(Destination::Saved(Arc::new(()))),
            Back::Stale
        ));
        assert_eq!(browser.inspection_path.len(), 3);
        assert!(matches!(
            browser.back_in_history(Destination::Saved(wanted.clone())),
            Back::Restored
        ));
        browser.go_forward(&wanted);
        assert_eq!(browser.inspection().unwrap().target.pid.get(), 1);
        for expected in 2..=4 {
            let visit = browser.inspection().unwrap().visit.clone();
            browser.go_forward(&visit);
            browser.go_forward(&visit);
            assert_eq!(browser.inspection().unwrap().target.pid.get(), expected);
            assert_eq!(
                browser.inspection_path.len() + browser.inspection_forward.len(),
                3
            );
        }
        assert!(browser.inspection_forward.is_empty());
        assert!(matches!(
            browser.back_in_history(Destination::Previous),
            Back::Restored
        ));
        assert!(matches!(
            browser.back_in_history(Destination::Origin),
            Back::Origin
        ));
        assert!(browser.inspection_path.is_empty() && browser.inspection_forward.is_empty());
    }

    #[test]
    fn backing_out_of_a_pending_read_never_retains_an_unfinishable_snapshot() {
        let mut browser = Browser {
            inspection_path: vec![finished(10)],
            inspection: Some(loading_details(false)),
            ..Default::default()
        };
        assert!(matches!(
            browser.back_in_history(Destination::Previous),
            Back::Restored
        ));
        assert!(browser.inspection_forward.is_empty());
        assert!(matches!(
            browser.back_in_history(Destination::Previous),
            Back::Origin
        ));
    }
}
