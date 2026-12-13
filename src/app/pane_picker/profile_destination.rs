use super::*;
use command_palette::{CommandId, ProfileDestination as Destination};

impl Search {
    fn launch_destination(self) -> Option<Destination> {
        match self {
            Self::Profiles(
                d @ (Destination::Tab | Destination::Window | Destination::Split { .. }),
            ) => Some(d),
            _ => None,
        }
    }

    pub(in crate::app) fn stacks_profile_destination(self, width: f64) -> bool {
        width < 540.0 && self.launch_destination().is_some()
    }
}

fn options(origin: Option<TabId>) -> Vec<(Destination, &'static str)> {
    let mut choices = vec![
        (Destination::Tab, "New tab"),
        (Destination::Window, "New window"),
    ];
    if let Some(origin) = origin {
        choices.push((
            Destination::Split {
                axis: Axis::Columns,
                origin,
            },
            "Split right",
        ));
        choices.push((
            Destination::Split {
                axis: Axis::Rows,
                origin,
            },
            "Split below",
        ));
    }
    choices
}

impl Picker {
    pub(in crate::app) fn with_profile_destination(
        &self,
        search: View,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Mode::Commands(mode) = self.mode else {
            return search;
        };
        let Some(current) = mode.launch_destination() else {
            return search;
        };
        let choices = options(app.move_source());
        let Some(index) = choices.iter().position(|&(d, _)| d == current) else {
            return search;
        };
        let stacked = mode.stacks_profile_destination(app.width);
        let launch = self.launch.clone();
        let destination = ComboBox::new()
            .grid_column(i32::from(!stacked))
            .grid_row(i32::from(stacked))
            .width(138.0)
            .automation_name("Open profile in")
            .items_source(choices.iter().map(|&(_, label)| label))
            .selected_index(Some(index))
            .on_selection_changed(ctx.callback(move |selected: Option<usize>| {
                selected
                    .and_then(|i| choices.get(i))
                    .filter(|(d, _)| *d != current)
                    .map_or(Message::ControlIdle, |&(to, _)| {
                        Message::PickerDestination(launch.clone(), current, to)
                    })
            }))
            .tooltip_with(title_tools::below(
                "Change where Enter opens this profile · F7",
            ));
        Grid::new()
            .rows([GridLength::Auto, GridLength::Auto])
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(if stacked { 0.0 } else { 6.0 })
            .row_spacing(if stacked { 6.0 } else { 0.0 })
            .children((search, destination))
    }
}

impl TerminalApp {
    pub(in crate::app) fn change_profile_destination(
        &mut self,
        offer: Option<(&Arc<()>, Destination, Destination)>,
        ctx: &ComponentContext<Self>,
    ) {
        let origin = self.move_source();
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let Mode::Commands(mode) = picker.mode else {
            return;
        };
        let Some(current) = mode.launch_destination() else {
            return;
        };
        let choices = options(origin);
        let Some(index) = choices.iter().position(|&(d, _)| d == current) else {
            return;
        };
        let next = if let Some((launch, from, to)) = offer {
            if !Arc::ptr_eq(launch, &picker.launch)
                || from != current
                || !choices.iter().any(|&(d, _)| d == to)
            {
                return;
            }
            to
        } else {
            choices[(index + 1) % choices.len()].0
        };

        // All launch destinations have identical results. Retarget their IDs
        // in place so selection, paging, login scope and live counts survive.
        picker.mode = Mode::Commands(Search::Profiles(next));
        for row in &mut picker.commands.rows {
            if let CommandId::LaunchProfile(destination, ..) = &mut row.id {
                *destination = next;
            }
        }
        self.focus_picker_input(0, ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_launch_pickers_change_destination_and_splits_stay_bound_to_the_pane() {
        assert_eq!(
            options(None),
            [
                (Destination::Tab, "New tab"),
                (Destination::Window, "New window")
            ]
        );
        let choices = options(Some(42));
        assert_eq!(
            choices[2].0,
            Destination::Split {
                axis: Axis::Columns,
                origin: 42
            }
        );
        assert_eq!(
            choices[3].0,
            Destination::Split {
                axis: Axis::Rows,
                origin: 42
            }
        );
        for (destination, _) in choices {
            let mode = Search::Profiles(destination);
            assert_eq!(mode.launch_destination(), Some(destination));
            assert!(mode.stacks_profile_destination(480.0));
            assert!(!mode.stacks_profile_destination(660.0));
        }
        for mode in [
            Search::Profiles(Destination::Jump { origin: 42 }),
            Search::Profiles(Destination::WindowsShortcut),
            Search::RecentAddresses,
        ] {
            assert_eq!(mode.launch_destination(), None);
            assert!(!mode.stacks_profile_destination(480.0));
        }
    }
}
