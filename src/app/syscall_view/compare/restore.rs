use super::*;
use anyhow::{Context, Result};
use trace::ComparisonOptions;

pub(super) const LOAD_LABEL: &str = "Load comparison settings…";

pub enum Action {
    Open(TabId),
    Ready(TabId, Arc<()>, Result<Option<Box<Loaded>>, String>),
}

pub struct Loaded {
    comparison: Arc<Comparison>,
    scope: ComparisonScope,
    query: String,
    applied: Option<AppliedFilter>,
    anchor: Option<ComparisonTimingAnchor>,
}

impl Loaded {
    fn prepare(comparison: Arc<Comparison>, options: ComparisonOptions) -> Result<Self> {
        let ComparisonOptions {
            filter: query,
            scope,
            timing,
            anchor,
        } = options;
        comparison.validate_pids(scope.pids())?;
        let comparison = if comparison.timing_thresholds() == timing {
            comparison
        } else {
            let [working, failing] = comparison.traces().clone();
            Arc::new(Comparison::build_with_timing(working, failing, timing))
        };
        let anchor = anchor
            .map(|sources| {
                comparison.timing_anchor_for_sources(sources).context(
                    "The report's timing reference must identify a reliably aligned call with a usable time in each trace",
                )
            })
            .transpose()?;
        let filter = FilterSpec {
            query: query.clone(),
            window: scope.time_window(),
        };
        let applied = (!filter.is_empty()).then(|| filter.search(&comparison, anchor));
        Ok(Self {
            comparison,
            scope,
            query,
            applied,
            anchor,
        })
    }

    fn apply(self, state: &mut ViewState) {
        if state
            .compare
            .as_ref()
            .is_some_and(|current| !Arc::ptr_eq(current, &self.comparison))
        {
            state.timing_picker = Default::default();
        }
        state
            .timing_input
            .restore(self.comparison.timing_thresholds());
        state.compare = Some(self.comparison);
        state.timing = self.scope.include_timing();
        state.change_kind = self.scope.kind();
        state.alignment = self.scope.alignment();
        state.process_filter.restore(self.scope.pids());
        state.time_window_input.restore(self.scope.time_window());
        state.query = self.query;
        state.applied = self.applied;
        state.anchor = self.anchor;
        state.select(None);
        state.filter(true);
    }
}

fn event(action: Action) -> Message {
    message(super::Action::Restore(action))
}

impl TerminalApp {
    pub(super) fn syscall_restore_settings_action(
        &mut self,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        match action {
            Action::Open(tab) => self.load_syscall_comparison_settings(tab, ctx),
            Action::Ready(tab, ticket, result) => {
                if let Some(page) = self.syscall_page(tab)
                    && page.finish(&ticket)
                {
                    match result {
                        Ok(Some(loaded)) => {
                            loaded.apply(&mut page.comparison);
                            page.status = Some("Loaded comparison settings".into());
                        }
                        Ok(None) => (),
                        Err(error) => page.status = Some(error),
                    }
                }
            }
        }
    }

    fn load_syscall_comparison_settings(&mut self, tab: TabId, ctx: &ComponentContext<Self>) {
        if self.tabs.active_id() != Some(tab) {
            return;
        }
        let Some(owner) = self.keyboard.hwnd().map(|window| window.0 as usize) else {
            return;
        };
        let Some(page) = self.comparison_page(tab) else {
            return;
        };
        let Some(comparison) = page.comparison.compare.clone() else {
            return;
        };
        let purpose = file_picker::Purpose::OpenSyscallComparisonSettings(
            comparison.traces()[0].first_path().to_owned(),
        );
        let ticket = page.begin("Loading syscall comparison settings…");
        let rejected = event(Action::Ready(
            tab,
            ticket.clone(),
            Err("Syscall comparison settings worker unavailable".into()),
        ));
        ctx.spawn_background_with_rejection(
            move |scope| {
                let result = (|| -> Result<_> {
                    let Some(file) = file_picker::pick(owner, purpose)? else {
                        return Ok(None);
                    };
                    if scope.is_cancelled() {
                        return Ok(None);
                    }
                    let options = ComparisonOptions::open_report(&file.path)?;
                    Ok(Some(Box::new(Loaded::prepare(comparison, options)?)))
                })()
                .map_err(|error| format!("Could not load comparison settings · {error:#}"));
                event(Action::Ready(tab, ticket, result))
            },
            rejected,
        );
    }
}
