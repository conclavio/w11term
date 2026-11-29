use super::*;

#[derive(Default)]
pub(super) struct Draft {
    values: [String; 2],
    pub(super) expanded: bool,
}

impl Draft {
    pub(super) fn restore(&mut self, window: Option<ComparisonTimeWindow>) {
        self.values = window
            .map(ComparisonTimeWindow::bounds_ms)
            .unwrap_or_default();
    }

    pub(super) fn update(&mut self, index: usize, text: String) {
        if let Some(value) = self.values.get_mut(index) {
            *value = text.chars().take(32).collect();
        }
    }

    pub(super) fn parse(&self) -> anyhow::Result<Option<ComparisonTimeWindow>> {
        let [from, through] = self.values.each_ref().map(|value| value.trim());
        ComparisonTimeWindow::parse(
            (!from.is_empty()).then_some(from),
            (!through.is_empty()).then_some(through),
        )
    }

    pub(super) fn view(
        &self,
        tab: TabId,
        active: Option<ComparisonTimeWindow>,
        anchor: Option<ComparisonTimingAnchor>,
        unplaced: usize,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let input = |index: usize, name: &'static str| {
            StackPanel::new()
                .grid_column(index as i32)
                .spacing(2.0)
                .children((
                    TextBlock::new().text(name),
                    TextBox::new()
                        .automation_name(name)
                        .is_enabled(idle)
                        .text(&self.values[index])
                        .placeholder_text("Unbounded")
                        .on_text_changed(ctx.callback(move |text| {
                            message(Action::TimeWindowBound(tab, index, text))
                        })),
                ))
        };
        let mut header = active.map_or_else(
            || "Time window".to_owned(),
            |window| format!("Time window · {}", label(window, anchor)),
        );
        if !self.expanded && unplaced != 0 {
            header.push_str(&format!(" · {unplaced} with unknown time"));
        }
        let mut controls = vec![KeyedView::new(
            "bounds",
            Grid::new()
                .columns([
                    GridLength::Star(1.0),
                    GridLength::Star(1.0),
                    GridLength::Auto,
                ])
                .column_spacing(8.0)
                .children((
                    input(0, "Time from (ms)"),
                    input(1, "Time through (ms)"),
                    Button::new()
                        .grid_column(2)
                        .vertical_alignment(VerticalAlignment::Bottom)
                        .is_enabled(idle && !self.parse().is_ok_and(|window| window == active))
                        .on_click(ctx.callback(move |_| message(Action::ApplyTimeWindow(tab))))
                        .content("Apply time window"),
                )),
        )];
        if active.is_none() {
            controls.push(KeyedView::new(
                "reference",
                TextBlock::new().text(format!(
                    "Inclusive bounds in milliseconds {}.",
                    reference(anchor),
                )),
            ));
        }
        if unplaced != 0 {
            controls.push(KeyedView::new(
                "unplaced",
                TextBlock::new()
                    .text(unplaced_notice(unplaced))
                    .text_wrapping(TextWrapping::Wrap),
            ));
        }
        KeyedView::new(
            "comparison-time-window",
            Expander::new()
                .automation_name("Syscall comparison time window")
                .is_expanded(self.expanded)
                .on_is_expanded_changed(
                    ctx.callback(move |expanded| {
                        message(Action::TimeWindowExpanded(tab, expanded))
                    }),
                )
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        TextBlock::new()
                            .text(header)
                            .text_wrapping(TextWrapping::Wrap),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.0).keyed_children(controls),
                    ),
                ]),
        )
    }
}

fn reference(anchor: Option<ComparisonTimingAnchor>) -> &'static str {
    if anchor.is_some() {
        "from the timing reference"
    } else {
        "from each run’s start"
    }
}

pub(super) fn label(
    window: ComparisonTimeWindow,
    anchor: Option<ComparisonTimingAnchor>,
) -> String {
    format!("{window} {}", reference(anchor))
}

pub(super) fn unplaced_notice(count: usize) -> String {
    let noun = if count == 1 {
        "change has"
    } else {
        "changes have"
    };
    format!("{count} {noun} no confirmed placement in this time window.")
}
