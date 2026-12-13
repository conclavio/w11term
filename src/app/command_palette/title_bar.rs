//! Use the same choices and selection indices as Settings → Interaction.
use super::*;
use w11term::interaction::Interaction;

pub(in crate::app) fn rows(query: &str, settings: &Interaction) -> Vec<Row> {
    let mut rows = Vec::new();
    append(
        &mut rows,
        "Tab width",
        &title_tools::TAB_WIDTHS,
        settings.tab_width,
        CommandId::SetTabWidth,
    );
    append(
        &mut rows,
        "Title bar tools",
        &title_tools::TOOLBAR_MODES,
        settings.toolbar_mode,
        CommandId::SetToolbarMode,
    );
    append(
        &mut rows,
        "Tab numbers",
        &title_tools::TAB_NUMBERS,
        settings.tab_numbers,
        CommandId::SetTabNumbers,
    );
    append(
        &mut rows,
        "Tab placement",
        &title_tools::TAB_PLACEMENTS,
        settings.tab_placement(),
        CommandId::SetTabPlacement,
    );
    if query.trim().is_empty() {
        rows
    } else {
        filter_commands(rows, query)
    }
}

fn append<T: PartialEq>(
    rows: &mut Vec<Row>,
    group: &str,
    options: &[(T, &str)],
    selected: T,
    action: fn(usize) -> CommandId,
) {
    let start = rows.len();
    for (index, (value, name)) in options.iter().enumerate() {
        rows.push(Row {
            id: action(index),
            label: format!("{group} · {name}"),
            chord: if *value == selected {
                "Current".into()
            } else {
                String::new()
            },
            enabled: true,
        });
    }
    // Enter on opening should leave the current preference unchanged.
    rows[start..].sort_by_key(|row| row.chord.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_leads_each_group_with_the_current_preference() {
        for settings in [
            Interaction::default(),
            Interaction {
                tab_width: TabWidth::Wide,
                toolbar_mode: ToolbarMode::Minimal,
                tab_numbers: TabNumbers::Always,
                ..Interaction::default()
            },
        ] {
            let choices = rows("  ", &settings);
            assert_eq!(choices.len(), 12);
            for group in choices.as_chunks::<3>().0 {
                assert_eq!(group[0].chord, "Current");
                assert!(group[1..].iter().all(|row| row.chord.is_empty()));
            }
            let CommandId::SetTabWidth(width) = choices[0].id else {
                panic!()
            };
            let CommandId::SetToolbarMode(tools) = choices[3].id else {
                panic!()
            };
            let CommandId::SetTabNumbers(numbers) = choices[6].id else {
                panic!()
            };
            assert_eq!(title_tools::TAB_WIDTHS[width].0, settings.tab_width);
            assert_eq!(title_tools::TOOLBAR_MODES[tools].0, settings.toolbar_mode);
            assert_eq!(title_tools::TAB_NUMBERS[numbers].0, settings.tab_numbers);
            let CommandId::SetTabPlacement(placement) = choices[9].id else {
                panic!()
            };
            assert_eq!(
                title_tools::TAB_PLACEMENTS[placement].0,
                settings.tab_placement()
            );
        }
    }

    #[test]
    fn filtering_keeps_the_action_and_index_when_compact_is_ambiguous() {
        let settings = Interaction::default();
        assert_eq!(rows("compact", &settings).len(), 2);
        for (query, id) in [
            ("wdth compact", CommandId::SetTabWidth(0)),
            ("wide", CommandId::SetTabWidth(2)),
            ("tools compact", CommandId::SetToolbarMode(1)),
            ("numbers never", CommandId::SetTabNumbers(2)),
            ("placement left !top", CommandId::SetTabPlacement(1)),
        ] {
            let matches = rows(query, &settings);
            assert_eq!(matches.len(), 1, "{query}");
            assert_eq!(matches[0].id, id);
        }
        assert!(rows("compact !tools !width", &settings).is_empty());
    }
}
