use super::*;
use crate::app::command_palette::{CommandId, Row, query::Query};

pub(in crate::app) const WINDOW_RUN_SEARCH_LABEL: &str = "Find group runs across tabs…";
pub(in crate::app) const WINDOW_OUTPUT_ALERT_SEARCH_LABEL: &str = "Find armed SSH output alerts…";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowRunScope {
    All,
    ArmedOutputAlerts,
}

impl HostGroup {
    pub(super) fn can_view_run(&self) -> bool {
        !self.saved.is_editing()
            && !self.alerted_send.is_open()
            && self.live_output.is_none()
            && !self.comparison.is_open()
            && !self.import.is_open()
            && !self.host_list_export.is_open()
            && !self.close_ended.is_reviewing()
            && !self.disconnect.is_reviewing()
            && !self.edit_membership_open()
            && !self.saved.reuse.is_open()
            && !self.prompt_setup.is_open()
            && !self.transfer.is_open()
            && !self.deployment.is_open()
            && !self.health_check.is_open()
            && !self.environment.is_open()
    }

    pub(super) fn can_open_window_run(&self, scope: WindowRunScope, run: u64) -> bool {
        self.can_view_run()
            || (scope == WindowRunScope::ArmedOutputAlerts
                && !self.health_check.is_open()
                && self
                    .live_output
                    .as_ref()
                    .is_some_and(|output| output.submission == run))
    }
}

fn matches(terms: &[&str], run: u64, fields: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let fields: Vec<_> = fields.iter().map(|field| field.to_lowercase()).collect();
    terms.iter().all(|term| {
        term.strip_prefix('#')
            .and_then(|number| number.parse::<u64>().ok())
            .map_or_else(
                || fields.iter().any(|field| field.contains(term)),
                |id| run == id,
            )
    })
}

impl TerminalApp {
    pub(in crate::app) fn group_run_rows(
        &self,
        group: TabId,
        query: &str,
        fuzzy: bool,
    ) -> Vec<Row> {
        let pattern = fuzzy.then(|| Query::group_runs(query));
        let literal = if fuzzy { "" } else { query };
        let mut rows: Vec<_> = self
            .group_run_choices(group, literal)
            .filter_map(|(run, label)| {
                let rank = match &pattern {
                    Some(pattern) => pattern.rank_group_run(run, [(label, true)])?,
                    None => Default::default(),
                };
                Some((
                    rank,
                    Row {
                        id: CommandId::GroupRun(group, run),
                        label: format!("Run {run} · {}", approval_multiline_text(label)),
                        chord: String::new(),
                        enabled: true,
                    },
                ))
            })
            .collect();
        rows.sort_by_key(|(rank, _)| *rank);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    pub(in crate::app) fn has_window_group_runs(&self) -> bool {
        self.tabs.entries().iter().any(|entry| {
            matches!(&entry.value.page, Page::HostGroup(page) if !page.submissions.is_empty())
        })
    }

    pub(in crate::app) fn window_group_run_rows(
        &self,
        scope: WindowRunScope,
        query: &str,
        fuzzy: bool,
    ) -> Vec<Row> {
        let pattern = fuzzy.then(|| Query::group_runs(query));
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut rows = Vec::new();
        for entry in self.tabs.headers() {
            let Page::HostGroup(page) = &entry.value.page else {
                continue;
            };
            let group = entry.id;
            let title = self.tab_label(group, false);
            for run in page.submissions.iter().rev() {
                let command = run.content.label();
                let alert = if scope == WindowRunScope::ArmedOutputAlerts {
                    let Some(rule) = run.transcript.output_alert_rule() else {
                        continue;
                    };
                    Some(rule)
                } else {
                    None
                };
                let (rule, host) = alert.as_ref().map_or(("", ""), |rule| {
                    (
                        rule.query.as_str(),
                        rule.host.as_deref().unwrap_or("All output hosts"),
                    )
                });
                let Some(rank) = (match &pattern {
                    Some(pattern) => pattern.rank_group_run(
                        run.id,
                        [
                            (&title, true),
                            (command, true),
                            (rule, false),
                            (host, false),
                        ],
                    ),
                    None => matches(&terms, run.id, &[&title, command, rule, host])
                        .then_some(Default::default()),
                }) else {
                    continue;
                };
                let command = run.content.display_label();
                let label = if alert.is_some() {
                    format!("{title} · Run {} · {host} · {rule} · {command}", run.id)
                } else {
                    format!("{title} · Run {} · {command}", run.id)
                };
                let enabled = page.can_open_window_run(scope, run.id);
                let progress = progress::Summary::capture(&run.results);
                let mut chord = progress.picker_caption();
                if !enabled {
                    chord.push_str(" · View open");
                }
                rows.push((
                    (!progress.in_progress(), rank),
                    Row {
                        id: CommandId::WindowGroupRun(scope, group, run.id),
                        label,
                        chord,
                        enabled,
                    },
                ));
            }
        }
        // Ties stay in tab order, newest first within each tab.
        rows.sort_by_key(|(order, _)| *order);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    pub(in crate::app) fn open_window_group_run(
        &mut self,
        scope: WindowRunScope,
        group: TabId,
        run: u64,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(Page::HostGroup(page)) = self.tabs.get(group).map(|tab| &tab.page) else {
            return;
        };
        if !page.can_open_window_run(scope, run)
            || !page.submissions.iter().any(|item| {
                item.id == run
                    && (scope == WindowRunScope::All
                        || item.transcript.output_alert_rule().is_some())
            })
        {
            return;
        }
        if page.can_view_run() {
            self.show_group_run(group, run);
        } else {
            self.tabs.select(group);
        }
        self.sync_selection(ctx);
        self.activate(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_group_and_command_terms_with_an_exact_run_number() {
        assert!(matches(
            &["west", "probe", "#3"],
            3,
            &["fleet west", "PROBE"]
        ));
        assert!(!matches(
            &["west", "probe", "#3"],
            30,
            &["fleet west", "PROBE"]
        ));
        assert!(!matches(&["east", "probe"], 3, &["fleet west", "PROBE"]));
        assert!(matches(&["#pending"], 3, &["fleet west", "probe #pending"]));
        assert!(matches(
            &["east", "deploy", "ready", "#4"],
            4,
            &["Fleet", "DEPLOY", "^READY$", "East"]
        ));
    }
}
