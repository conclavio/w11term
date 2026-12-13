//! Numeric drop-down picker. Exact input is intentional: "5" must not pick 50%.
use super::*;
use w11term::options::DropDownHeight;

pub(super) const LABEL: &str = "Set drop-down height…";

pub(in crate::app) fn rows(query: &str, selected: DropDownHeight, docked: bool) -> Vec<Row> {
    let row = |height: DropDownHeight| {
        let detail = if height == selected && docked {
            "Current height"
        } else if height == DropDownHeight::default() {
            "Default"
        } else {
            ""
        };
        Row {
            id: CommandId::Shortcut(Shortcut::SetDropDownHeight(height)),
            label: format!("{}% of work area", height.percent()),
            chord: detail.into(),
            enabled: true,
        }
    };
    let query = query.trim();
    if !query.is_empty() {
        let text = query.strip_suffix('%').unwrap_or(query).trim_end();
        return text.parse().into_iter().map(row).collect();
    }
    std::iter::once(selected)
        .chain(
            ["25", "33", "40", "50", "60", "67", "75", "90"]
                .into_iter()
                .map(|s| s.parse().expect("valid drop-down preset"))
                .filter(|height| *height != selected),
        )
        .map(row)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_percentages_and_presets_never_turn_partial_input_into_a_change() {
        let selected: DropDownHeight = "37".parse().unwrap();
        let choices = rows("", selected, true);
        assert_eq!(choices[0].label, "37% of work area");
        assert_eq!(choices[0].chord, "Current height");
        assert_eq!(rows("", DropDownHeight::default(), false).len(), 8);
        for input in ["37", " 37 % ", "37%"] {
            let result = rows(input, selected, true);
            assert_eq!(result.len(), 1);
            assert_eq!(
                result[0].id,
                CommandId::Shortcut(Shortcut::SetDropDownHeight(selected))
            );
        }
        for input in ["5", "99", "-40", "25%%", "90.1", " % ", "25 90"] {
            assert!(rows(input, selected, true).is_empty(), "{input}");
        }
    }
}
