use super::*;
use anyhow::{Context, Result};
use std::num::NonZeroU32;

const LABELS: [&str; 2] = ["Working PID", "Failing PID"];

#[derive(Default)]
pub(super) struct Draft {
    values: [String; 2],
    applied: [Option<NonZeroU32>; 2],
    pub(super) expanded: bool,
}

impl Draft {
    pub(super) fn restore(&mut self, pids: [Option<NonZeroU32>; 2]) {
        self.applied = pids;
        self.values = pids.map(|pid| pid.map(|pid| pid.to_string()).unwrap_or_default());
    }

    pub(super) fn update(&mut self, side: usize, text: String) {
        if let Some(value) = self.values.get_mut(side) {
            *value = text.chars().take(32).collect();
        }
    }

    pub(super) fn swap(&mut self) {
        self.values.swap(0, 1);
        self.applied.swap(0, 1);
    }

    pub(super) fn applied(&self) -> [Option<NonZeroU32>; 2] {
        self.applied
    }

    fn parse(&self) -> Result<[Option<NonZeroU32>; 2]> {
        let input = |side: usize| {
            let text = self.values[side].trim();
            if text.is_empty() {
                return Ok(None);
            }
            text.parse::<NonZeroU32>()
                .map(Some)
                .with_context(|| format!("Enter a positive {} or leave it blank.", LABELS[side]))
        };
        Ok([input(0)?, input(1)?])
    }

    pub(super) fn apply(&mut self, compare: &Comparison) -> Result<()> {
        let pids = self.parse()?;
        compare.validate_pids(pids)?;
        self.applied = pids;
        Ok(())
    }

    pub(super) fn view(&self, tab: TabId, idle: bool, ctx: &ViewContext<TerminalApp>) -> View {
        let field = |side: usize| {
            let name = LABELS[side];
            StackPanel::new()
                .grid_column(side as i32)
                .spacing(2.0)
                .children((
                    TextBlock::new().text(name),
                    TextBox::new()
                        .automation_name(format!("{name} filter"))
                        .placeholder_text("Any PID")
                        .is_enabled(idle)
                        .text(&self.values[side])
                        .on_text_changed(ctx.callback(move |input| {
                            message(Action::ProcessFilterInput(tab, side, input))
                        })),
                ))
        };
        let header = label(self.applied).map_or_else(
            || "Filter by process".to_owned(),
            |scope| format!("Filter by process · {scope}"),
        );
        Expander::new()
            .automation_name("Syscall comparison process filter")
            .is_expanded(self.expanded)
            .on_is_expanded_changed(
                ctx.callback(move |expanded| message(Action::ProcessFilterExpanded(tab, expanded))),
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
                    StackPanel::new().spacing(4.0).children((
                        Grid::new()
                            .columns([GridLength::Star(1.0), GridLength::Star(1.0)])
                            .column_spacing(8.0)
                            .children((field(0), field(1))),
                        Button::new()
                            .is_enabled(
                                idle && !self.parse().is_ok_and(|pids| pids == self.applied),
                            )
                            .on_click(
                                ctx.callback(move |_| message(Action::ApplyProcessFilter(tab))),
                            )
                            .content("Apply process filter"),
                    )),
                ),
            ])
    }
}

pub(super) fn label(pids: [Option<NonZeroU32>; 2]) -> Option<String> {
    match pids {
        [Some(working), Some(failing)] => {
            Some(format!("Working PID {working} · Failing PID {failing}"))
        }
        [Some(working), None] => Some(format!("Working PID {working}")),
        [None, Some(failing)] => Some(format!("Failing PID {failing}")),
        [None, None] => None,
    }
}
