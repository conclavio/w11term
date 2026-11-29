use super::*;

#[derive(Default)]
pub(super) struct Draft {
    values: [String; 2],
}

impl Draft {
    pub(super) fn restore(&mut self, thresholds: TimingThresholds) {
        self.values = if thresholds == TimingThresholds::default() {
            Default::default()
        } else {
            [
                thresholds.minimum_delta_ms(),
                thresholds.minimum_slower_percent().to_string(),
            ]
        };
    }

    pub(super) fn update(&mut self, index: usize, text: String) {
        if let Some(value) = self.values.get_mut(index) {
            *value = text.chars().take(32).collect();
        }
    }

    pub(super) fn parse(&self) -> anyhow::Result<TimingThresholds> {
        let [milliseconds, percent] = self.values.each_ref().map(|value| value.trim());
        TimingThresholds::parse(
            (!milliseconds.is_empty()).then_some(milliseconds),
            (!percent.is_empty()).then_some(percent),
        )
    }

    pub(super) fn fields(
        &self,
        tab: TabId,
        active: TimingThresholds,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> KeyedView {
        let input = |index: usize, name: &str, default: &str| {
            StackPanel::new()
                .grid_column(index as i32)
                .spacing(2.0)
                .children((
                    TextBlock::new().text(name),
                    TextBox::new()
                        .automation_name(name)
                        .is_enabled(idle)
                        .text(&self.values[index])
                        .placeholder_text(default)
                        .on_text_changed(ctx.callback(move |text| {
                            message(Action::TimingThreshold(tab, index, text))
                        })),
                ))
        };
        KeyedView::new(
            "timing-thresholds",
            StackPanel::new().spacing(4.0).children((
                Grid::new()
                    .columns([
                        GridLength::Star(1.0),
                        GridLength::Star(1.0),
                        GridLength::Auto,
                    ])
                    .column_spacing(8.0)
                    .children((
                        input(0, "Minimum timing change (ms)", "1"),
                        input(1, "Minimum share of slower call (%)", "25"),
                        Button::new()
                            .grid_column(2)
                            .vertical_alignment(VerticalAlignment::Bottom)
                            .is_enabled(idle && !self.parse().is_ok_and(|value| value == active))
                            .on_click(
                                ctx.callback(move |_| message(Action::ApplyTimingThresholds(tab))),
                            )
                            .content("Apply timing thresholds"),
                    )),
                TextBlock::new().text(format!("Applied timing thresholds · {active}")),
            )),
        )
    }
}
