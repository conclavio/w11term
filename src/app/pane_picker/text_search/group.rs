//! Open a temporary roster from a completed cross-pane search. The line
//! alert scope includes misses and excludes armed panes, so never reuse it.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(PartialEq, Eq)]
struct Login {
    tab: TabId,
    generation: u64,
    endpoint: (String, String, u16),
}

impl Login {
    fn capture(tab: TabId, live: &LiveTab) -> Option<Self> {
        let Source::Ssh(ssh) = &live.source else {
            return None;
        };
        let generation = live.session.ssh_connection_generation()?;
        // A new connection can start before the pane publishes its first frame.
        if live.device_busy
            || live.browsing_sessions()
            || live.session.prompts.current().is_some()
            || !live.session.is_direct_ssh_shell()
            || live.session.events.shell_generation() != Some(generation)
            || live.session.frames.load().connection_generation != generation
        {
            return None;
        }
        Some(Self {
            tab,
            generation,
            endpoint: (ssh.user.clone(), ssh.host.to_ascii_lowercase(), ssh.port),
        })
    }
}

#[derive(Default)]
pub(super) struct Plan {
    logins: BTreeMap<u64, Login>,
    addresses: usize,
}

impl Plan {
    pub(super) fn capture(app: &TerminalApp) -> Self {
        let mut plan = Self::default();
        for entry in app.tabs.entries() {
            if let Page::Terminal(live) = &entry.value.page
                && let Some(login) = Login::capture(entry.group_id(), live)
            {
                plan.logins.insert(live.session.pane_id, login);
            }
        }
        plan
    }

    pub(super) fn keep_matches(&mut self, rows: impl Iterator<Item = u64>) {
        let panes = rows.collect::<BTreeSet<_>>();
        self.logins.retain(|pane, _| panes.contains(pane));
        self.addresses = self
            .logins
            .values()
            .map(|login| &login.endpoint)
            .collect::<BTreeSet<_>>()
            .len();
    }

    // Recheck every member or leave the picker intact. Never silently
    // substitute a new shell or a subset of the results the user approved.
    fn checked(&self, mut current: impl FnMut(u64) -> Option<Login>) -> Option<BTreeSet<u64>> {
        if self.logins.is_empty() {
            return None;
        }
        self.logins
            .iter()
            .map(|(&pane, login)| (&current(pane)? == login).then_some(pane))
            .collect()
    }
}

#[derive(Clone)]
struct Input {
    epoch: u64,
    panes: usize,
    addresses: usize,
    skipped: usize,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        (self.epoch, self.panes, self.addresses, self.skipped)
            == (other.epoch, other.panes, other.addresses, other.skipped)
    }
}

struct GroupMenu;
impl Component for GroupMenu {
    type Input = Input;
    type Message = ();
    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        const OPEN: &str = "Open temporary SSH group";
        let epoch = input.epoch;
        let panes = input.panes;
        let addresses = input.addresses;
        let mut items = vec![MenuItem::disabled(
            "members",
            match (panes, addresses) {
                (1, _) => "1 matching SSH pane in this window".to_owned(),
                (_, 1) => format!("{panes} SSH panes at the same address"),
                _ => format!("{panes} SSH panes at {addresses} addresses"),
            },
        )];
        if panes > addresses && addresses > 1 {
            items.push(MenuItem::disabled(
                "duplicates",
                "Includes multiple shells at one address",
            ));
        }
        if input.skipped > 0 {
            items.push(MenuItem::disabled(
                "others",
                format!("Other matching panes excluded · {}", input.skipped),
            ));
        }
        items.push(MenuItem::item("open", OPEN));
        let tip =
            "Group matching SSH panes in this window. Uses existing logins and sends no commands.";
        title_tools::button("Group matching SSH panes")
            .width(32.0)
            .height(32.0)
            .content(
                FontIcon::new()
                    .glyph("\u{e902}")
                    .tooltip_with(title_tools::below(tip)),
            )
            .menu(Menu::new(
                items,
                input.sender.callback(move |label: String| {
                    if label == OPEN {
                        Message::PaneText(Action::Group(epoch))
                    } else {
                        Message::ControlIdle
                    }
                }),
            ))
    }
}

impl Results {
    fn group_available(&self) -> bool {
        self.task.is_none()
            && !self.revealing
            && self.list.is_none()
            && self.context_from.is_none()
            && self.group.addresses > 0
    }

    pub(super) fn group_menu(&self, ctx: &ViewContext<TerminalApp>) -> View {
        if !self.group_available() {
            return View::empty();
        }
        let panes = self.group.logins.len();
        View::component::<GroupMenu>(Input {
            epoch: self.epoch,
            panes,
            addresses: self.group.addresses,
            skipped: self.rows.len().saturating_sub(panes),
            sender: ctx.sender(),
        })
    }
}

impl TerminalApp {
    pub(super) fn group_search_results(&mut self, ctx: &ComponentContext<Self>) {
        let Some(picker) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == Mode::Text && p.text.group_available())
        else {
            return;
        };
        let Some(range) = picker.text.range.as_ref() else {
            return;
        };
        let members = picker.text.group.checked(|pane| {
            let (id, live) = self.scoped_text_target(pane, range, true)?;
            Login::capture(self.tabs.group_id(id)?, live)
        });
        if let Some(panes) = members {
            self.open_temporary_group("Search results", panes, ctx);
        } else {
            let text = &mut self.picker.as_mut().unwrap().text;
            text.group = Plan::default();
            text.result_notice = Some("SSH panes changed. Press F5 before grouping.".into());
            self.announce_text_selection();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(generation: u64, tab: TabId) -> Login {
        Login {
            tab,
            generation,
            endpoint: ("user".into(), "host".into(), 22),
        }
    }

    #[test]
    fn search_group_uses_all_matching_shells_once_and_excludes_unrelated_panes() {
        let mut plan = Plan::default();
        for pane in 1..=14 {
            plan.logins.insert(pane, login(9, pane));
        }
        plan.keep_matches([2, 4, 8, 8, 14, 21].into_iter());
        assert_eq!(plan.addresses, 1);
        assert_eq!(
            plan.checked(|pane| Some(login(9, pane))),
            Some(BTreeSet::from([2, 4, 8, 14]))
        );
        plan.keep_matches([21].into_iter());
        assert!(plan.checked(|_| unreachable!()).is_none());
    }

    #[test]
    fn search_group_refuses_a_partial_roster_on_reconnect_removal_or_move() {
        let mut plan = Plan::default();
        plan.logins.insert(1, login(2, 3));
        plan.logins.insert(2, login(2, 3));
        for replacement in [
            None,
            Some(login(3, 3)),
            Some(login(2, 4)),
            Some(Login {
                endpoint: ("another".into(), "host".into(), 22),
                ..login(2, 3)
            }),
        ] {
            let mut replacement = replacement;
            assert!(
                plan.checked(|pane| if pane == 1 {
                    Some(login(2, 3))
                } else {
                    replacement.take()
                })
                .is_none()
            );
        }
    }
}
