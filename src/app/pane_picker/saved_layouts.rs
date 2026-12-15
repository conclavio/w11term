//! A snapshot of open and saved divider geometry. No launch recipes enter the picker.
use super::*;
use crate::app::command_palette::{CommandId, Row};
use w11term::{
    diagnostic_text::approval_text,
    pane_layout::Layout,
    tabs::{PaneTemplate, SavedDividers, TemplateMeasurements},
    workspace::{Workspace, WorkspaceStore},
};

const MODE: Mode = Mode::Commands(Search::PaneLayouts);

#[derive(Clone, Debug, PartialEq)]
pub struct PaneLayoutChoice {
    label: String,
    folded: String,
    summary: String,
    template: PaneTemplate,
    source: Option<OpenTab>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct OpenTab {
    index: usize,
    group: TabId,
    revision: u64,
}

impl PaneLayoutChoice {
    fn new(
        label: String,
        count: usize,
        template: PaneTemplate,
        source: Option<OpenTab>,
    ) -> Option<Arc<Self>> {
        let Layout::Split { axis, ratio, .. } = template.layout() else {
            return None;
        };
        let side = if *axis == Axis::Columns {
            "left"
        } else {
            "top"
        };
        Some(Arc::new(Self {
            folded: label.to_lowercase(),
            label,
            summary: format!("{count} panes · {:.1}% {side}", ratio * 100.0),
            template,
            source,
        }))
    }

    fn current<T>(&self, tabs: &Tabs<T>) -> bool {
        self.source.is_none_or(|tab| {
            tabs.group_at(tab.index) == Some(tab.group)
                && tabs.layout_revision(tab.group) == Some(tab.revision)
        })
    }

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

fn open_choices<T>(
    target: &PaneBalance,
    tabs: &Tabs<T>,
    title: impl Fn(TabId) -> String,
) -> Choices {
    let count = target.layout().leaves().len();
    tabs.headers()
        .into_iter()
        .enumerate()
        .filter_map(|(index, header)| {
            let group = header.group_id();
            if Some(group) == tabs.active_group_id() {
                return None;
            }
            let dividers = SavedDividers::from_live(tabs.group_layout(group)?)?;
            let template = target.bind_dividers(&dividers)?;
            let source = OpenTab {
                index,
                group,
                revision: tabs.layout_revision(group)?,
            };
            let label = format!(
                "Open · Tab {} · {}",
                index + 1,
                approval_text(&title(header.id))
            );
            PaneLayoutChoice::new(label, count, template, Some(source))
        })
        .collect()
}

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
            let mut label = format!("{name} · Tab {}", index + 1);
            if let Some(title) = tab.title {
                label.push_str(" · ");
                label.push_str(&approval_text(title.as_str()));
            }
            entries.extend(PaneLayoutChoice::new(label, count, template, None));
        }
    }
    entries
}

#[derive(Default)]
pub(super) struct State {
    target: Option<(PaneBalance, u64)>,
    choices: Choices,
    loading: bool,
    error: Option<String>,
    fits: RefCell<FitCache>,
}

/// The reader only appends saved tabs. Live tab identity and revision are
/// checked outside this cache. The final edit always measures afresh.
#[derive(Default)]
struct FitCache {
    samples: Option<TemplateMeasurements>,
    results: Vec<Option<bool>>,
}

impl FitCache {
    fn rows<T>(
        &mut self,
        tabs: &Tabs<T>,
        choices: &[Arc<PaneLayoutChoice>],
        query: &str,
        blocked: Option<&'static str>,
        samples: Option<TemplateMeasurements>,
    ) -> Vec<Row> {
        if self.samples != samples || self.results.len() != choices.len() {
            self.samples = samples;
            self.results = vec![None; choices.len()];
        }
        let first = query.split_whitespace().next().unwrap_or_default();
        let open = if first.eq_ignore_ascii_case("is:open") {
            Some(true)
        } else if first.eq_ignore_ascii_case("is:saved") {
            Some(false)
        } else {
            None
        };
        let query = if open.is_some() {
            query.trim_start()[first.len()..].trim_start()
        } else {
            query
        };
        let pattern = command_palette::query::Query::new(query);
        let prefix = query.trim().to_lowercase();
        let mut matching = Vec::new();
        for (index, choice) in choices.iter().enumerate() {
            if open.is_some_and(|wanted| wanted != choice.source.is_some()) {
                continue;
            }
            // Search the geometry even when a status occupies its column.
            let Some(rank) = pattern.rank(&choice.label, &choice.folded, &choice.summary) else {
                continue;
            };
            let reason = blocked.or_else(|| {
                if !choice.current(tabs) {
                    return Some("Source changed · reopen");
                }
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
            // Ties retain strip order, then saved tab order, including double-digit numbers.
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
                .loading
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
        let Some(revision) = self
            .tabs
            .active_group_id()
            .and_then(|id| self.tabs.layout_revision(id))
        else {
            return;
        };
        let titles = self
            .appearance
            .read()
            .unwrap()
            .interaction
            .application_tab_titles;
        let open = open_choices(&target, &self.tabs, |id| {
            self.tab_label(id, titles).into_owned()
        });
        self.start_picker(MODE, ctx);
        let Some(picker) = self.picker.as_mut().filter(|p| p.mode == MODE) else {
            return;
        };
        picker.saved_layouts.target = Some((target.clone(), revision));
        picker.saved_layouts.choices = open;
        picker.saved_layouts.loading = true;
        let launch = picker.launch.clone();
        self.refresh_open_commands();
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
        picker.saved_layouts.loading = false;
        match loaded.result {
            Ok(entries) => picker.saved_layouts.choices.extend(entries),
            Err(error) => picker.saved_layouts.error = Some(error),
        }
        self.refresh_open_commands();
    }

    pub(super) fn saved_layout_rows(&self, query: &str) -> Vec<Row> {
        let Some(picker) = self.picker.as_ref().filter(|p| p.mode == MODE) else {
            return Vec::new();
        };
        let state = &picker.saved_layouts;
        let Some((target, revision)) = &state.target else {
            return Vec::new();
        };
        let blocked = if !self.layout_target_current(target, *revision) {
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
            .rows(&self.tabs, &state.choices, query, blocked, samples)
    }

    fn layout_target_current(&self, target: &PaneBalance, revision: u64) -> bool {
        self.tabs
            .active_group_id()
            .and_then(|id| self.tabs.layout_revision(id))
            == Some(revision)
            && self.tabs.pane_balance().as_ref() == Some(target)
    }

    pub(in crate::app) fn use_saved_layout(
        &mut self,
        choice: Arc<PaneLayoutChoice>,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(state) = self
            .picker
            .as_ref()
            .filter(|p| p.mode == MODE)
            .map(|p| &p.saved_layouts)
            .filter(|state| state.choices.iter().any(|item| Arc::ptr_eq(item, &choice)))
        else {
            return;
        };
        if self.incoming.is_none()
            && self.outgoing.is_none()
            && choice.current(&self.tabs)
            && state
                .target
                .as_ref()
                .is_some_and(|(target, revision)| self.layout_target_current(target, *revision))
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
        let rows = cache.rows(&tabs, &choices, query, None, samples(400.0));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].enabled);
        assert_eq!(cache.results.iter().flatten().count(), 1);
        // A second filter computes just one new result and keeps the first.
        let rows = cache.rows(&tabs, &choices, "^desk0174", None, samples(400.0));
        assert_eq!(rows.len(), 1);
        assert_eq!(cache.results.iter().flatten().count(), 2);
        let rows = cache.rows(&tabs, &choices, query, None, samples(80.0));
        assert_eq!(cache.results.iter().flatten().count(), 1);
        assert!(!rows[0].enabled);
        assert_eq!(rows[0].chord, "Needs more space");
        assert_eq!(
            cache.rows(&tabs, &choices, query, None, None)[0].chord,
            "Waiting for panes"
        );
        assert!(cache.rows(&tabs, &choices, query, None, samples(400.0))[0].enabled);
        assert!(
            cache
                .rows(&tabs, &choices, "^missing", None, samples(400.0))
                .is_empty()
        );
    }

    #[test]
    fn open_tabs_follow_strip_order_and_recheck_sources_even_after_restoring_the_same_ratio() {
        let mut tabs = Tabs::default();
        let first = tabs.insert(());
        tabs.split(first, (), Axis::Rows).unwrap();
        tabs.insert(());
        let third = tabs.insert(());
        tabs.split(third, (), Axis::Columns).unwrap();
        let last = tabs.insert(());
        tabs.split(last, (), Axis::Columns).unwrap();
        tabs.select(first);
        let target = tabs.pane_balance().unwrap();
        let mut choices = open_choices(&target, &tabs, |_| "Ops\u{202e}".to_owned());
        assert_eq!(choices.len(), 2);
        assert!(choices[0].label.starts_with("Open · Tab 3 · Ops"));
        assert!(!choices[0].label.contains('\u{202e}'));
        assert!(choices[1].label.starts_with("Open · Tab 4 · Ops"));
        let mut saved = choices[0].clone();
        Arc::make_mut(&mut saved).source = None;
        choices.push(saved);
        let mut cache = FitCache::default();
        let mut rows = |tabs: &Tabs<()>, query| {
            cache.rows(
                tabs,
                &choices,
                query,
                None,
                target.template_measurements(9.0, |_, _| Some((300.0, 20.0))),
            )
        };
        assert_eq!(rows(&tabs, " is:OPEN   Ops left").len(), 2);
        assert_eq!(rows(&tabs, "is:saved Ops").len(), 1);
        assert_eq!(rows(&tabs, "Ops").len(), 3);
        assert!(rows(&tabs, "is:open").iter().all(|row| row.enabled));
        tabs.select(third);
        tabs.set_ratio(&[], 0.37);
        tabs.set_ratio(&[], 0.5);
        tabs.select(first);
        let result = rows(&tabs, "is:open");
        assert!(result[0].label.starts_with("Open · Tab 4"));
        assert!(result[0].enabled);
        assert!(!result[1].enabled);
        assert_eq!(result[1].chord, "Source changed · reopen");
        assert!(rows(&tabs, "is:saved")[0].enabled);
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
