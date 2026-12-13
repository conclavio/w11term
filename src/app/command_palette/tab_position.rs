use super::*;

pub(in crate::app) fn rows<T>(
    tabs: &Tabs<T>,
    source: TabId,
    query: &str,
    title: impl Fn(TabId) -> String,
) -> Vec<Row> {
    let moves = tabs.tab_positions(source);
    if moves.len() < 2 {
        return Vec::new();
    }
    let query = query.trim();
    let lower = query.to_ascii_lowercase();
    let number = lower.strip_prefix("tab ").unwrap_or(&lower).trim();
    let exact = match lower.as_str() {
        "first" => Some(moves[0].to),
        "last" => Some(moves[moves.len() - 1].to),
        _ if !number.is_empty() && number.bytes().all(|c| c.is_ascii_digit()) => {
            let Some(index) = number.parse::<usize>().ok().and_then(|n| n.checked_sub(1)) else {
                return Vec::new();
            };
            Some(index)
        }
        _ => None,
    };
    let headers = tabs.headers();
    let choices = moves
        .into_iter()
        .filter(|choice| exact.is_none_or(|index| choice.to == index))
        .map(|choice| {
            let placement = match choice.to.cmp(&choice.from) {
                std::cmp::Ordering::Less => "Before ",
                std::cmp::Ordering::Greater => "After ",
                std::cmp::Ordering::Equal => "",
            };
            let name = title(headers[choice.to].id);
            Row {
                id: CommandId::PlaceTab(choice),
                label: format!("Tab {} · {placement}{name}", choice.to + 1),
                chord: if choice.from == choice.to {
                    "Current".into()
                } else {
                    String::new()
                },
                enabled: true,
            }
        })
        .collect();
    if exact.is_some() || query.is_empty() {
        choices
    } else {
        filter_commands(choices, query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_destinations_keep_the_real_strip_numbers_within_each_section() {
        let mut tabs = Tabs::default();
        let ids: Vec<_> = (1..=12).map(|n| tabs.insert(format!("Host {n}"))).collect();
        tabs.set_group_pinned(ids[0], true);
        tabs.set_group_pinned(ids[1], true);
        let query =
            |source, input: &str| rows(&tabs, source, input, |id| tabs.get(id).unwrap().clone());
        let all = query(ids[4], "");
        assert_eq!(all.len(), 10);
        assert_eq!(all[2].chord, "Current");
        assert_eq!(all[2].label, "Tab 5 · Host 5");
        for (input, label) in [
            ("first", "Tab 3 · Before Host 3"),
            ("tab 3", "Tab 3 · Before Host 3"),
            ("LAST", "Tab 12 · After Host 12"),
            ("10", "Tab 10 · After Host 10"),
            ("host 12$", "Tab 12 · After Host 12"),
        ] {
            let filtered = query(ids[4], input);
            assert_eq!(filtered.len(), 1, "{input}");
            assert_eq!(filtered[0].label, label);
        }
        for bad in ["1", "tab 2", "0", "13", "18446744073709551616"] {
            assert!(query(ids[4], bad).is_empty(), "{bad}");
        }
        assert_eq!(query(ids[0], "last")[0].label, "Tab 2 · After Host 2");
        assert!(query(ids[0], "10").is_empty());
    }
}
