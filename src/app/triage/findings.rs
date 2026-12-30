use super::*;
use w11term::ssh::TriageFinding;

fn source(id: &str, line: Option<usize>, pairs: &[[usize; 2]]) -> String {
    match pairs {
        [] => match line {
            Some(n) => format!("{id} · line {n}"),
            None => id.to_owned(),
        },
        [[first, second]] => format!("{id} · lines {first} + {second}"),
        _ => format!("{id} · {} pairs", pairs.len()),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Heading,
    Normal,
    Selected,
}

fn row(label: &str, value: &str, source: &str, style: Style) -> View {
    let cell = |column, text: &str| {
        let cell = TextBlock::new()
            .grid_column(column)
            .text(text)
            .font_size(if style == Style::Heading { 12.0 } else { 13.0 })
            .text_wrapping(TextWrapping::Wrap);
        match style {
            Style::Heading => cell
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(Color::rgb(181, 201, 222)),
            Style::Selected if column == 0 => cell
                .font_weight(FontWeight::SEMI_BOLD)
                .automation_name(format!("Selected finding · {text}")),
            _ => cell,
        }
    };
    Border::new()
        .background(match style {
            Style::Heading => Color::rgb(42, 47, 54),
            Style::Normal => Color::rgb(35, 37, 41),
            Style::Selected => Color::rgb(36, 66, 89),
        })
        .padding(Thickness::xy(8.0, 5.0))
        .content(
            Grid::new()
                .columns([
                    GridLength::Star(4.0),
                    GridLength::Star(5.0),
                    GridLength::Star(3.0),
                ])
                .column_spacing(10.0)
                .children((cell(0, label), cell(1, value), cell(2, source))),
        )
}

pub(super) fn table<'a>(
    findings: impl Iterator<Item = (usize, &'a TriageFinding)>,
    focus: Option<Focus>,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let mut rows = vec![KeyedView::new(
        "heading",
        row("Finding", "Value", "Source", Style::Heading),
    )];
    for (index, finding) in findings {
        // Two different peaks can share a sample and even a line.
        let selected =
            matches!(focus, Some(Focus::Finding { index: active, .. }) if active == index);
        let cells = row(
            &display_output(&finding.label),
            &display_output(&finding.value),
            &display_output(&source(
                &finding.sample_id,
                finding.stdout_line,
                finding.evidence_pairs(),
            )),
            if selected {
                Style::Selected
            } else {
                Style::Normal
            },
        );
        rows.push(KeyedView::new(
            format!("finding-{index}"),
            health::process_button(
                cells,
                format!("Show evidence for {}", finding.label),
                true,
                ctx.callback(move |_| message(Action::Finding(index))),
            ),
        ));
    }
    if rows.len() == 1 {
        return detail(
            "no-findings",
            "No recognized measurements for this resource.",
        );
    }
    KeyedView::new(
        "findings-table",
        StackPanel::new().spacing(1.0).keyed_children(rows),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_sources_distinguish_status_rows_from_single_and_paired_evidence() {
        assert_eq!(source("free", None, &[]), "free");
        assert_eq!(source("vmstat", Some(4), &[]), "vmstat · line 4");
        assert_eq!(source("sar-dev", None, &[[3, 9]]), "sar-dev · lines 3 + 9");
        assert_eq!(
            source("mpstat", None, &[[1, 3], [2, 4]]),
            "mpstat · 2 pairs"
        );
    }
}
