//! Common process conditions share the editable filter and its parser.
use super::*;

const CONDITIONS: &[(&str, &str)] = &[
    ("Running", "state:running"),
    ("Blocked", "state:blocked"),
    ("Zombie", "state:zombie"),
    ("Started in the last minute", "age:<1m"),
    ("New or replaced since baseline", "change:new"),
    ("CPU at least 100%", "cpu:>=100%"),
    ("32 or more threads", "threads:>=32"),
    ("RSS at least 1 GiB", "rss:>=1GiB"),
    ("RSS grew by at least 64 MiB", "rss-change:>=64MiB"),
    ("Storage I/O at least 1 MiB/s", "io:>=1MiB/s"),
];
const CLEAR: &str = "Clear process filter";

fn selected(query: &str, term: &str) -> bool {
    query.split_whitespace().any(|word| {
        word.eq_ignore_ascii_case(term)
            || word.split_once(':').is_some_and(|(key, value)| {
                key.eq_ignore_ascii_case("state")
                    && term
                        .strip_prefix("state:")
                        .is_some_and(|label| state_code(value) == state_code(label))
            })
    })
}

fn toggle(query: &str, term: &str) -> String {
    let query = query.trim();
    // A number on its own means an exact PID. In a compound expression a
    // bare number would instead match the process name.
    if let Ok(pid) = query.parse::<u32>() {
        return format!("pid:{pid} {term}");
    }
    let (field, _) = term.split_once(':').unwrap();
    let mut terms: Vec<_> = query
        .split_whitespace()
        .filter(|word| {
            !word
                .split_once(':')
                .is_some_and(|(key, _)| key.eq_ignore_ascii_case(field))
        })
        .collect();
    if !selected(query, term) {
        terms.push(term);
    }
    terms.join(" ")
}

// Polling updates the rows, but must not retire an open menu.
struct QuickFilters;

#[derive(Clone)]
struct Input {
    visit: Arc<()>,
    query: String,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.visit, &other.visit) && self.query == other.query
    }
}

impl Browser {
    pub(super) fn quick_filters(&self, ctx: &ViewContext<TerminalApp>) -> View {
        View::component::<QuickFilters>(Input {
            visit: self.visit.clone(),
            query: self.query.clone(),
            sender: ctx.sender(),
        })
    }
}

impl Component for QuickFilters {
    type Input = Input;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let visit = input.visit.clone();
        let query = input.query.clone();
        let mut items = Vec::new();
        let can_combine = query.trim().parse::<u32>() != Ok(0);
        for (i, &(label, term)) in CONDITIONS.iter().enumerate() {
            if i == 3 {
                items.push(MenuItem::separator("resources"));
            }
            let label = if selected(&query, term) {
                format!("✓ {label}")
            } else {
                label.to_owned()
            };
            items.push(command_menu_item(
                &format!("condition-{i}"),
                label,
                can_combine,
            ));
        }
        items.push(MenuItem::separator("reset"));
        items.push(command_menu_item("clear", CLEAR, !query.is_empty()));
        title_tools::button("Quick process filters")
            .width(32.0)
            .height(32.0)
            .grid_column(1)
            .content(FontIcon::new().glyph("\u{e71c}").tooltip_with(title_tools::below(
                "Quick process filters · Toggle a condition or edit its threshold in the search box"
            )))
            .menu(Menu::new(items, input.sender.callback(move |choice: String| {
                let next = if choice == CLEAR {
                    String::new()
                } else if let Some((_, term)) = CONDITIONS.iter().find(|(label, _)| *label == choice.trim_start_matches("✓ ")) {
                    toggle(&query, term)
                } else {
                    return Message::ControlIdle;
                };
                message(Action::QuickFilter(visit.clone(), query.clone(), next))
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_conditions_retain_user_terms_and_replace_only_the_same_field() {
        for &(_, term) in CONDITIONS {
            let combined = toggle("42", term);
            assert!(ProcessFilter::parse(&combined).is_ok(), "{combined}");
            assert!(selected(&combined, term));
            assert_eq!(toggle(&combined, term), "pid:42");
        }
        assert_eq!(
            toggle("worker ppid:42 state:D", "state:blocked"),
            "worker ppid:42"
        );
        assert_eq!(
            toggle("state:R worker ppid:42", "state:zombie"),
            "worker ppid:42 state:zombie"
        );
        assert_eq!(
            toggle("db rss-change:>2MiB RSS:>8MB", "rss:>=1GiB"),
            "db rss-change:>2MiB rss:>=1GiB"
        );
        assert_eq!(
            toggle("backup write:>1KiB/s", "io:>=1MiB/s"),
            "backup write:>1KiB/s io:>=1MiB/s"
        );
    }

    #[test]
    fn menu_edits_follow_normal_filter_rules_and_ignore_old_queries_and_visits() {
        let mut list = Browser::default();
        let mut prefs = Preferences::default();
        list.filter("worker".into());
        list.watch_match("worker", true);
        list.edit(
            Action::QuickFilter(Arc::new(()), "worker".into(), String::new()),
            &mut prefs,
        );
        list.edit(
            Action::QuickFilter(list.visit.clone(), "other".into(), String::new()),
            &mut prefs,
        );
        assert_eq!(list.query, "worker");
        assert!(list.watch.note().is_some());
        list.edit(
            Action::QuickFilter(
                list.visit.clone(),
                "worker".into(),
                toggle("worker", "io:>=1MiB/s"),
            ),
            &mut prefs,
        );
        assert_eq!(prefs.query, "worker io:>=1MiB/s");
        assert!(list.wants_storage() && list.watch.note().is_none());
    }
}
