//! A snapshot of saved divider geometry. No launch recipes enter the picker.
use super::*;
use crate::app::command_palette::{CommandId, Row};
use w11term::{
    diagnostic_text::approval_text,
    pane_layout::Layout,
    tabs::{PaneTemplate, TemplateMeasurements},
    workspace::{Workspace, WorkspaceStore},
};

const MODE: Mode = Mode::Commands(Search::PaneLayouts);

#[derive(Clone, Debug, PartialEq)]
pub struct PaneLayoutChoice {
    label: String,
    folded: String,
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
                folded: label.to_lowercase(),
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
    fits: RefCell<FitCache>,
}

/// The catalog is immutable for one picker launch. Only the measurements
/// can invalidate its fit results. The final edit always measures afresh.
#[derive(Default)]
struct FitCache {
    samples: Option<TemplateMeasurements>,
    results: Vec<Option<bool>>,
}

impl FitCache {
    fn rows(
        &mut self,
        choices: &[Arc<PaneLayoutChoice>],
        query: &str,
        blocked: Option<&'static str>,
        samples: Option<TemplateMeasurements>,
    ) -> Vec<Row> {
        if self.samples != samples || self.results.len() != choices.len() {
            self.samples = samples;
            self.results = vec![None; choices.len()];
        }
        let pattern = command_palette::query::Query::new(query);
        let prefix = query.trim().to_lowercase();
        let mut matching = Vec::new();
        for (index, choice) in choices.iter().enumerate() {
            // Search the geometry even when a status occupies its column.
            let Some(rank) = pattern.rank(&choice.label, &choice.folded, &choice.summary) else {
                continue;
            };
            let reason = blocked.or_else(|| {
                if choice.template.unchanged() {
                    return Some("Already applied");
                }
                let Some(samples) = &self.samples else {
                    return Some("Waiting for panes");
                };
                let fits =
                    self.results[index].get_or_insert_with(|| samples.fits(&choice.template));
                (!*fits).then_some("Needs more space")
            });
            // Keep a disabled literal match ahead of a fuzzier alternative.
            // Ties retain the saved tab order, including double-digit tab numbers.
            let key = (
                rank.0 != 0,
                reason.is_some(),
                choice.folded != prefix,
                !choice.folded.starts_with(&prefix),
                rank,
                if rank.0 == 0 {
                    0
                } else {
                    choice.label.chars().count()
                },
            );
            matching.push((
                key,
                Row {
                    id: CommandId::UsePaneLayout(choice.clone()),
                    label: choice.label.clone(),
                    chord: reason.unwrap_or(&choice.summary).to_owned(),
                    enabled: reason.is_none(),
                },
            ));
        }
        matching.sort_by_key(|(key, _)| *key);
        matching.into_iter().map(|(_, row)| row).collect()
    }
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
        picker.saved_layouts.fits = RefCell::default();
        match loaded.result {
            Ok(entries) => picker.saved_layouts.choices = Some(entries),
            Err(error) => picker.saved_layouts.error = Some(error),
        }
        self.refresh_open_commands();
    }

    pub(super) fn saved_layout_rows(&self, query: &str) -> Vec<Row> {
        let Some(picker) = self.picker.as_ref().filter(|p| p.mode == MODE) else {
            return Vec::new();
        };
        let state = &picker.saved_layouts;
        let (Some(choices), Some(target)) = (&state.choices, &state.target) else {
            return Vec::new();
        };
        let blocked = if self.tabs.pane_balance().as_ref() != Some(target) {
            Some("Split changed · reopen")
        } else if self.incoming.is_some() || self.outgoing.is_some() {
            Some("Move in progress")
        } else {
            None
        };
        let samples = if blocked.is_none() {
            self.template_measurements(target)
        } else {
            None
        };
        state
            .fits
            .borrow_mut()
            .rows(choices, query, blocked, samples)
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
    fn large_catalog_checks_only_matches_and_invalidates_on_resize() {
        let mut tabs = Tabs::default();
        let left = tabs.insert(());
        tabs.split(left, (), Axis::Rows).unwrap();
        let current = tabs.pane_balance().unwrap();
        let mut tree = Layout::Leaf(1);
        tree.split(1, 2, Axis::Columns);
        tree.set_ratio(&[], 0.375);
        let workspace = Workspace::capture([(&tree, 1)], 0, |_| {
            Ok(w11term::workspace::SavedSource::Demo)
        })
        .unwrap();
        let catalog = (0..1024)
            .map(|n| (format!("Desk{n:04}"), workspace.clone()))
            .collect();
        let choices = choices(&current, catalog);
        let mut cache = FitCache::default();
        let samples = |extent| current.template_measurements(9.0, |_, _| Some((extent, 40.0)));
        let query = "^desk0173 left";
        let rows = cache.rows(&choices, query, None, samples(400.0));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].enabled);
        assert_eq!(cache.results.iter().flatten().count(), 1);
        // A second filter computes just one new result and keeps the first.
        let rows = cache.rows(&choices, "^desk0174", None, samples(400.0));
        assert_eq!(rows.len(), 1);
        assert_eq!(cache.results.iter().flatten().count(), 2);
        let rows = cache.rows(&choices, query, None, samples(80.0));
        assert_eq!(cache.results.iter().flatten().count(), 1);
        assert!(!rows[0].enabled);
        assert_eq!(rows[0].chord, "Needs more space");
        assert_eq!(
            cache.rows(&choices, query, None, None)[0].chord,
            "Waiting for panes"
        );
        assert!(cache.rows(&choices, query, None, samples(400.0))[0].enabled);
        assert!(
            cache
                .rows(&choices, "^missing", None, samples(400.0))
                .is_empty()
        );
    }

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
