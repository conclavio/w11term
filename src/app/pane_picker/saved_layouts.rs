//! A snapshot of saved divider geometry. No launch recipes enter the picker.
use super::*;
use crate::app::command_palette::{CommandId, Row};
use w11term::{
    diagnostic_text::approval_text,
    pane_layout::Layout,
    tabs::PaneTemplate,
    workspace::{Workspace, WorkspaceStore},
};

const MODE: Mode = Mode::Commands(Search::PaneLayouts);

#[derive(Clone, Debug, PartialEq)]
pub struct PaneLayoutChoice {
    label: String,
    summary: String,
    template: PaneTemplate,
}

impl PaneLayoutChoice {
    pub(in crate::app) fn preview(&self) -> View {
        let mut path = String::new();
        diagram(self.template.layout(), [0, 0, 96, 48], &mut path);
        if path.is_empty() {
            return View::empty();
        }
        PathIcon::new().data(path).width(44.0).height(22.0).into()
    }
}

// Draw the split in device-independent coordinates. Skip rectangles narrower
// than a stroke at this size instead of letting them cross an adjacent pane.
fn diagram(tree: &Layout, [x, y, right, bottom]: [i32; 4], path: &mut String) {
    use std::fmt::Write as _;
    if right - x < 4 || bottom - y < 4 {
        return;
    }
    match tree {
        Layout::Leaf(_) => {
            let _ = write!(path, "M{x},{y} H{} V{} H{x} Z ", right - 3, bottom - 3);
        }
        Layout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let split = |start, end| start + (f64::from(end - start) * ratio).round() as i32;
            match axis {
                Axis::Columns => {
                    let mid = split(x, right);
                    diagram(first, [x, y, mid, bottom], path);
                    diagram(second, [mid, y, right, bottom], path);
                }
                Axis::Rows => {
                    let mid = split(y, bottom);
                    diagram(first, [x, y, right, mid], path);
                    diagram(second, [x, mid, right, bottom], path);
                }
            }
        }
    }
}

type Choices = Vec<Arc<PaneLayoutChoice>>;

fn choices(target: &PaneBalance, workspaces: BTreeMap<String, Workspace>) -> Choices {
    let count = target.layout().leaves().len();
    let mut entries = Vec::new();
    for (name, workspace) in workspaces {
        let name = approval_text(&name);
        for (index, tab) in workspace.tabs.into_iter().enumerate() {
            if tab.layout.pane_count() != count {
                continue;
            }
            let Some(template) = target.saved_template(&tab.layout) else {
                continue;
            };
            let Layout::Split { axis, ratio, .. } = template.layout() else {
                continue;
            };
            let side = if *axis == Axis::Columns {
                "left"
            } else {
                "top"
            };
            let mut label = format!("{name} · Tab {}", index + 1);
            if let Some(title) = tab.title {
                label.push_str(" · ");
                label.push_str(&approval_text(title.as_str()));
            }
            entries.push(Arc::new(PaneLayoutChoice {
                label,
                summary: format!("{count} panes · {:.1}% {side}", ratio * 100.0),
                template,
            }));
        }
    }
    entries
}

#[derive(Default)]
pub(super) struct State {
    target: Option<PaneBalance>,
    choices: Option<Choices>,
    error: Option<String>,
}

pub struct LoadedLayouts {
    launch: Arc<()>,
    result: Result<Choices, String>,
}

impl Picker {
    pub(in crate::app) fn pane_layout_status(&self) -> Option<&str> {
        if self.mode != MODE {
            return None;
        }
        self.saved_layouts.error.as_deref().or_else(|| {
            self.saved_layouts
                .choices
                .is_none()
                .then_some("Loading saved pane layouts…")
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn choose_pane_layout(
        &mut self,
        target: PaneBalance,
        ctx: &ComponentContext<Self>,
    ) {
        if self.picker.is_some()
            || self.incoming.is_some()
            || self.outgoing.is_some()
            || self.tabs.pane_balance().as_ref() != Some(&target)
        {
            return;
        }
        self.start_picker(MODE, ctx);
        let Some(picker) = self.picker.as_mut().filter(|p| p.mode == MODE) else {
            return;
        };
        picker.saved_layouts.target = Some(target.clone());
        let launch = picker.launch.clone();
        let rejected = Message::PaneLayoutsLoaded(LoadedLayouts {
            launch: launch.clone(),
            result: Err("Could not start the saved layout reader".into()),
        });
        ctx.spawn_background_with_rejection(
            move |_| {
                let result = WorkspaceStore::open()
                    .and_then(|store| store.load())
                    .map(|catalog| choices(&target, catalog))
                    .map_err(|error| format!("Could not read saved layouts. {error:#}"));
                Message::PaneLayoutsLoaded(LoadedLayouts { launch, result })
            },
            rejected,
        );
    }

    pub(in crate::app) fn pane_layouts_loaded(&mut self, loaded: LoadedLayouts) {
        let Some(picker) = self
            .picker
            .as_mut()
            .filter(|picker| picker.mode == MODE && Arc::ptr_eq(&picker.launch, &loaded.launch))
        else {
            return;
        };
        match loaded.result {
            Ok(entries) => picker.saved_layouts.choices = Some(entries),
            Err(error) => picker.saved_layouts.error = Some(error),
        }
        self.refresh_open_commands();
    }

    pub(super) fn saved_layout_rows(&self, query: &str) -> Vec<Row> {
        let Some((choices, target)) =
            self.picker
                .as_ref()
                .filter(|p| p.mode == MODE)
                .and_then(|p| {
                    p.saved_layouts
                        .choices
                        .as_ref()
                        .zip(p.saved_layouts.target.as_ref())
                })
        else {
            return Vec::new();
        };
        let stale = self.tabs.pane_balance().as_ref() != Some(target);
        let rows = choices
            .iter()
            .map(|choice| {
                let disabled = if stale {
                    Some("Split changed · reopen")
                } else if choice.template.unchanged() {
                    Some("Already applied")
                } else if self.incoming.is_some() || self.outgoing.is_some() {
                    Some("Move in progress")
                } else if !self.template_fits(&choice.template) {
                    Some("Needs more space")
                } else {
                    None
                };
                Row {
                    id: CommandId::UsePaneLayout(choice.clone()),
                    label: choice.label.clone(),
                    chord: disabled
                        .map(str::to_owned)
                        .unwrap_or_else(|| choice.summary.clone()),
                    enabled: disabled.is_none(),
                }
            })
            .collect();
        command_palette::filter_commands(rows, query)
    }

    pub(in crate::app) fn use_saved_layout(
        &mut self,
        choice: Arc<PaneLayoutChoice>,
        ctx: &ComponentContext<Self>,
    ) {
        if !self
            .picker
            .as_ref()
            .filter(|p| p.mode == MODE)
            .and_then(|p| p.saved_layouts.choices.as_ref())
            .is_some_and(|choices| choices.iter().any(|item| Arc::ptr_eq(item, &choice)))
        {
            return;
        }
        if self.incoming.is_none()
            && self.outgoing.is_none()
            && let Some(plan) = self.measure_template(&choice.template)
            && self.apply_pane_plan(plan)
        {
            self.close_picker(ctx);
        } else if let Some(picker) = self.picker.as_mut() {
            picker.saved_layouts.error =
                Some("The split changed or no longer fits. Reopen the layout picker.".into());
            self.refresh_open_commands();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_only_same_count_tabs_and_draws_the_saved_split_without_launch_details() {
        let workspace: Workspace = serde_json::from_value(serde_json::json!({
            "active_tab": 0, "tabs": [
                {"title":"Other","focused":1,"layout":{"type":"leaf","slot":1,"source":{"kind":"demo"}}},
                {"title":"Build","focused":5,"layout":{"type":"split","axis":"columns","ratio":0.375,
                    "first":{"type":"leaf","slot":8,"source":{"kind":"saved_profile","value":"private-profile"}},
                    "second":{"type":"leaf","slot":5,"source":{"kind":"demo"}}}}
            ]
        })).unwrap();
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        tabs.split(first, (), Axis::Rows).unwrap();
        let results = choices(
            &tabs.pane_balance().unwrap(),
            BTreeMap::from([("Desk".into(), workspace)]),
        );
        let [choice] = results.as_slice() else {
            panic!("one compatible split")
        };
        assert_eq!(choice.label, "Desk · Tab 2 · Build");
        assert_eq!(choice.summary, "2 panes · 37.5% left");
        assert!(!format!("{choice:?}").contains("private-profile"));
        let mut path = String::new();
        diagram(choice.template.layout(), [0, 0, 96, 48], &mut path);
        assert_eq!(path, "M0,0 H33 V45 H0 Z M36,0 H93 V45 H36 Z ");
    }
}
