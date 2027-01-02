use super::*;
use health::{ServiceUnit, group::failed_services};
use w11term::diagnostic_text::approval_text_preview;

const PREVIEW: usize = 8;

struct Host {
    pane: u64,
    name: String,
    address: String,
    generation: Option<u64>,
    expanded: bool,
    result: Option<Result<Vec<ServiceUnit>, String>>,
}

impl Host {
    fn rank(&self) -> u8 {
        match &self.result {
            Some(Ok(units)) if units.is_empty() => 2,
            Some(Err(_)) => 1,
            _ => 0,
        }
    }

    fn listed_units(&self) -> &[ServiceUnit] {
        match &self.result {
            Some(Ok(units)) if self.expanded => units,
            Some(Ok(units)) => &units[..units.len().min(PREVIEW)],
            _ => &[],
        }
    }

    fn links(
        &self,
        total: usize,
        id: TabId,
        revision: u64,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let pane = self.pane;
        let links = self
            .listed_units()
            .iter()
            .map(|unit| {
                let choice = unit.clone();
                KeyedView::new(
                    unit.name().to_owned(),
                    HyperlinkButton::new()
                        .automation_name(format!("Inspect {} on {}", unit.name(), self.name))
                        .on_click(ctx.callback(move |_| {
                            message(
                                id,
                                Action::InspectFailedService(revision, pane, choice.clone()),
                            )
                        }))
                        .content(
                            TextBlock::new()
                                .text(unit.name().to_owned())
                                .text_wrapping(TextWrapping::Wrap),
                        ),
                )
            })
            .collect::<Vec<_>>();
        let more = if total > PREVIEW {
            let label = if self.expanded {
                "Show fewer".to_owned()
            } else {
                format!("Show {} more", total - PREVIEW)
            };
            Button::new()
                .on_click(
                    ctx.callback(move |_| message(id, Action::ToggleServiceList(revision, pane))),
                )
                .content(label)
        } else {
            View::empty()
        };
        StackPanel::new().children((StackPanel::new().keyed_children(links), more))
    }

    fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> KeyedView {
        let (caption, names) = match &self.result {
            None => ("Waiting…".into(), View::empty()),
            Some(Err(error)) => (
                format!("Unavailable · {}", approval_text_preview(error, 300)),
                View::empty(),
            ),
            Some(Ok(units)) if units.is_empty() => ("No failed services".into(), View::empty()),
            Some(Ok(units)) => {
                let label = if units.len() == 1 {
                    "1 failed service".into()
                } else {
                    format!("{} failed services", units.len())
                };
                (label, self.links(units.len(), id, revision, ctx))
            }
        };
        KeyedView::new(
            self.pane,
            StackPanel::new().spacing(4.0).children((
                TextBlock::new()
                    .text(&self.name)
                    .font_size(17.0)
                    .text_wrapping(TextWrapping::Wrap),
                TextBlock::new()
                    .text(caption)
                    .text_wrapping(TextWrapping::Wrap),
                names,
            )),
        )
    }
}

pub(super) struct Page {
    hosts: Vec<Host>,
    feedback: Option<String>,
    running: Option<oneshot::Sender<()>>,
    summary: String,
}

impl Page {
    fn affected(&self) -> Option<BTreeSet<u64>> {
        if !self.idle() {
            return None;
        }
        let panes: BTreeSet<_> = self
            .hosts
            .iter()
            .filter_map(|host| {
                matches!(&host.result, Some(Ok(units)) if !units.is_empty()).then_some(host.pane)
            })
            .collect();
        (!panes.is_empty() && panes.len() < self.hosts.len()).then_some(panes)
    }

    fn matches_selection(
        &self,
        offered: &BTreeSet<u64>,
        checked: &BTreeSet<u64>,
        visible: &BTreeMap<u64, &str>,
        logins: &BTreeMap<u64, u64>,
    ) -> bool {
        self.affected().as_ref() == Some(offered)
            && self.panes() == *checked
            && self
                .hosts
                .iter()
                .filter(|host| offered.contains(&host.pane))
                .all(|host| {
                    visible.get(&host.pane).copied() == Some(host.address.as_str())
                        && host.generation.is_some()
                        && logins.get(&host.pane).copied() == host.generation
                })
    }

    pub(super) fn toggle_units(&mut self, pane: u64) {
        if let Some(host) = self.hosts.iter_mut().find(|host| host.pane == pane) {
            host.expanded = !host.expanded;
        }
    }

    fn source(&self, pane: u64, unit: &ServiceUnit) -> Option<u64> {
        self.hosts
            .iter()
            .find(|host| host.pane == pane && host.listed_units().contains(unit))?
            .generation
    }

    pub(super) fn panes(&self) -> BTreeSet<u64> {
        self.hosts.iter().map(|host| host.pane).collect()
    }

    pub(super) fn idle(&self) -> bool {
        self.running.is_none()
    }

    pub(super) fn finish(&mut self, result: Result<failed_services::Results, String>) {
        // Dropping the sender interrupts the collector. Ignore any late completion.
        if self.running.take().is_none() {
            return;
        }
        let mut readings = match result {
            Ok(readings) => readings.into_iter().collect::<BTreeMap<_, _>>(),
            Err(error) => {
                self.summary = error;
                for host in &mut self.hosts {
                    host.result
                        .get_or_insert_with(|| Err("No reading collected".into()));
                }
                return;
            }
        };
        for host in &mut self.hosts {
            if host.result.is_none() {
                host.result = Some(
                    readings
                        .remove(&host.pane)
                        .unwrap_or_else(|| Err("No reply for this pane".into())),
                );
            }
        }
        self.hosts.sort_by_key(Host::rank);
        let failed = self.hosts.iter().filter(|host| host.rank() == 0).count();
        let unavailable = self.hosts.iter().filter(|host| host.rank() == 1).count();
        let count = self.hosts.len();
        let noun = if count == 1 { "host" } else { "hosts" };
        self.summary = format!(
            "Checked at {} · {count} {noun} · {failed} with failures · {unavailable} unavailable",
            Local::now().format("%H:%M:%S%.3f")
        );
    }

    pub(super) fn view(&self, id: TabId, revision: u64, ctx: &ViewContext<TerminalApp>) -> View {
        let running = !self.idle();
        let select = self.affected().map_or_else(View::empty, |panes| {
            let label = format!("Select affected ({})", panes.len());
            Button::new()
                .automation_name("Select hosts with failures")
                .on_click(ctx.callback(move |_| {
                    message(id, Action::SelectFailedHosts(revision, panes.clone()))
                }))
                .content(label)
        });
        let rows = self
            .hosts
            .iter()
            .map(|host| host.view(id, revision, ctx))
            .collect::<Vec<_>>();
        Grid::new()
            .margin(16.0)
            .row_spacing(12.0)
            .rows([GridLength::Auto, GridLength::STAR])
            .children((
                StackPanel::new().spacing(8.0).children((
                    TextBlock::new().text("Failed services").font_size(24.0),
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(8.0)
                        .children((
                            Button::new()
                                .on_click(
                                    ctx.callback(move |_| {
                                        message(id, Action::ServicesBack(revision))
                                    }),
                                )
                                .content("Back to host group"),
                            Button::new()
                                .is_enabled(!self.hosts.is_empty())
                                .on_click(ctx.callback(move |_| {
                                    message(
                                        id,
                                        if running {
                                            Action::ServicesCancel(revision)
                                        } else {
                                            Action::ServicesRefresh(revision)
                                        },
                                    )
                                }))
                                .content(if running {
                                    "Cancel check"
                                } else {
                                    "Check again"
                                }),
                            select,
                        )),
                    TextBlock::new()
                        .text(&self.summary)
                        .text_wrapping(TextWrapping::Wrap),
                    self.feedback.as_deref().map_or_else(View::empty, |text| {
                        TextBlock::new()
                            .text(text)
                            .text_wrapping(TextWrapping::Wrap)
                            .into()
                    }),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(16.0).keyed_children(rows)),
            ))
    }
}

impl TerminalApp {
    pub(super) fn select_group_failures(
        &mut self,
        id: TabId,
        revision: u64,
        offered: BTreeSet<u64>,
    ) {
        let Some(logins) = self.follow_up_logins(id, &offered) else {
            return;
        };
        let roster = self.host_group_targets();
        let Some(group) = self
            .host_group_mut(id)
            .filter(|group| group.health_check.revision == revision)
        else {
            return;
        };
        let checked = group.selected_shown(&roster);
        let visible = group.visible_addresses(&roster);
        let Some(page) = &mut group.health_check.failed_services else {
            return;
        };
        if !page.matches_selection(&offered, &checked, &visible, &logins) {
            page.feedback = Some("The affected hosts or their SSH logins changed. Review the roster and check again.".into());
            return;
        }
        group.load_scoped_draft(group.draft.clone(), offered);
        group.health_check.failed_services = None;
    }

    pub(super) fn open_group_failure(
        &mut self,
        id: TabId,
        revision: u64,
        pane: u64,
        unit: ServiceUnit,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(generation) = self
            .host_group_mut(id)
            .filter(|group| group.health_check.revision == revision)
            .and_then(|group| group.health_check.failed_services.as_ref())
            .and_then(|page| page.source(pane, &unit))
        else {
            return;
        };
        if self
            .group_health_target(pane)
            .is_ok_and(|target| target.connection_generation() == generation)
        {
            self.focus_host_group_pane(id, pane, ctx);
            if self.inspect_group_service(pane, generation, unit, ctx) {
                return;
            }
            if self.tabs.select(id) {
                self.sync_selection(ctx);
                self.activate(ctx);
            }
        }
        if let Some(group) = self.host_group_mut(id)
            && group.health_check.revision == revision
            && let Some(page) = &mut group.health_check.failed_services
        {
            page.feedback = Some(format!(
                "Pane {pane} closed or its SSH connection changed. Check again before inspecting this service."
            ));
        }
    }

    pub(super) fn check_group_services(
        &mut self,
        id: TabId,
        expected: BTreeSet<u64>,
        ctx: &ComponentContext<Self>,
    ) {
        let targets = self.host_group_targets();
        let Some(group) = self.host_group_mut(id) else {
            return;
        };
        if group.health_check.is_open() || group.health_check.rollout_restore_pending() {
            return;
        }
        group.health_check.revision += 1;
        let revision = group.health_check.revision;
        let Ok(shown) = selected_hosts(group, &targets, Some(&expected)) else {
            group.health_check.failed_services = Some(Page {
                hosts: Vec::new(),
                feedback: None,
                running: None,
                summary: "The checked hosts changed. Go back and review the roster.".into(),
            });
            return;
        };
        let mut sources = Vec::new();
        let mut hosts = Vec::new();
        for target in shown {
            let pane = target.pane;
            let (generation, result) = match self.group_health_target(pane) {
                Ok(source) => {
                    let generation = source.connection_generation();
                    sources.push((pane, source));
                    (Some(generation), None)
                }
                Err(error) => (None, Some(Err(format!("{error:#}")))),
            };
            hosts.push(Host {
                pane,
                name: target.names.display(pane),
                address: target.names.address().into(),
                generation,
                expanded: false,
                result,
            });
        }
        let (cancel, stopped) = oneshot::channel();
        let mut page = Page {
            hosts,
            feedback: None,
            running: Some(cancel),
            summary: "Checking services…".into(),
        };
        if sources.is_empty() {
            page.finish(Ok(Vec::new()));
        } else {
            ctx.spawn_background_with_rejection(
                move |_| {
                    let result = failed_services::check_blocking(sources, stopped)
                        .map_err(|error| format!("{error:#}"));
                    message(id, Action::ServicesFinished(revision, result))
                },
                message(
                    id,
                    Action::ServicesFinished(
                        revision,
                        Err("Could not schedule the service check".into()),
                    ),
                ),
            );
        }
        if let Some(group) = self.host_group_mut(id) {
            group.health_check.failed_services = Some(page);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending() -> (Page, oneshot::Receiver<()>) {
        let (cancel, stopped) = oneshot::channel();
        let hosts = (1..=3)
            .map(|pane| Host {
                pane,
                name: format!("Pane {pane}"),
                address: format!("ops@{pane}:22"),
                generation: Some(100 + pane),
                expanded: false,
                result: None,
            })
            .collect();
        (
            Page {
                hosts,
                feedback: None,
                running: Some(cancel),
                summary: String::new(),
            },
            stopped,
        )
    }

    #[test]
    fn mixed_results_select_only_confirmed_failures_on_original_logins() {
        let (mut page, _stopped) = pending();
        assert_eq!(page.affected(), None);
        let unit = ServiceUnit::parse_instance("web.service").unwrap();
        page.finish(Ok(vec![
            (1, Ok(vec![unit])),
            (2, Err("denied".into())),
            (3, Ok(vec![])),
        ]));
        let failed = BTreeSet::from([1]);
        assert_eq!(page.affected().as_ref(), Some(&failed));
        let checked = page.panes();
        let visible = BTreeMap::from([(1, "ops@1:22")]);
        let logins = BTreeMap::from([(1, 101)]);
        assert!(page.matches_selection(&failed, &checked, &visible, &logins));
        assert!(!page.matches_selection(&BTreeSet::from([1, 2]), &checked, &visible, &logins));
        assert!(!page.matches_selection(&failed, &BTreeSet::from([2, 3]), &visible, &logins));
        assert!(!page.matches_selection(&failed, &checked, &BTreeMap::new(), &logins));
        assert!(!page.matches_selection(
            &failed,
            &checked,
            &BTreeMap::from([(1, "ops@changed:22")]),
            &logins
        ));
        assert!(!page.matches_selection(&failed, &checked, &visible, &BTreeMap::from([(1, 102)])));
        assert!(!page.matches_selection(&failed, &checked, &visible, &BTreeMap::new()));
    }

    #[test]
    fn a_replaced_login_blocks_the_entire_follow_up() {
        let (mut page, _stopped) = pending();
        let unit = ServiceUnit::parse_instance("web.service").unwrap();
        page.finish(Ok(vec![
            (1, Ok(vec![unit.clone()])),
            (2, Ok(vec![unit])),
            (3, Ok(vec![])),
        ]));
        let failed = BTreeSet::from([1, 2]);
        let checked = page.panes();
        let visible = BTreeMap::from([(1, "ops@1:22"), (2, "ops@2:22"), (3, "ops@3:22")]);
        let mut logins = BTreeMap::from([(1, 101), (2, 102)]);
        assert!(page.matches_selection(&failed, &checked, &visible, &logins));
        logins.insert(2, 202);
        assert!(!page.matches_selection(&failed, &checked, &visible, &logins));
        assert!(!page.matches_selection(&BTreeSet::from([1]), &checked, &visible, &logins));
    }

    #[test]
    fn no_selection_action_for_uniform_or_canceled_checks() {
        let unit = ServiceUnit::parse_instance("web.service").unwrap();
        for units in [vec![], vec![unit]] {
            let (mut page, _stopped) = pending();
            page.finish(Ok((1..=3).map(|pane| (pane, Ok(units.clone()))).collect()));
            assert!(page.affected().is_none());
        }
        let (mut page, _stopped) = pending();
        page.finish(Err("Canceled".into()));
        assert!(page.affected().is_none());
    }

    #[test]
    fn inspect_only_displayed_failures_on_the_original_pane() {
        let (mut page, _stopped) = pending();
        let units = (0..=PREVIEW)
            .map(|index| ServiceUnit::parse_instance(&format!("worker@{index}.service")).unwrap())
            .collect::<Vec<_>>();
        page.finish(Ok(vec![(2, Ok(units.clone()))]));
        assert_eq!(page.source(2, &units[0]), Some(102));
        assert_eq!(page.source(1, &units[0]), None);
        assert_eq!(page.source(2, &units[PREVIEW]), None);
        page.toggle_units(2);
        assert_eq!(page.source(2, &units[PREVIEW]), Some(102));
        page.toggle_units(2);
        assert_eq!(page.source(2, &units[PREVIEW]), None);
    }

    #[test]
    fn group_failures_then_missing_results_then_healthy() {
        let (mut page, _stopped) = pending();
        let unit = ServiceUnit::parse_instance("backup.service").unwrap();
        page.finish(Ok(vec![(1, Ok(vec![])), (3, Ok(vec![unit]))]));
        assert_eq!(
            page.hosts.iter().map(|row| row.pane).collect::<Vec<_>>(),
            [3, 2, 1]
        );
        assert!(
            page.summary
                .ends_with("3 hosts · 1 with failures · 1 unavailable")
        );
    }

    #[test]
    fn cancellation_keeps_retry_scope_and_ignores_late_completion() {
        let (mut page, mut stopped) = pending();
        page.finish(Err("Check canceled".into()));
        assert!(matches!(stopped.try_recv(), Err(TryRecvError::Closed)));
        page.finish(Ok(vec![(1, Ok(vec![]))]));
        assert_eq!(page.panes(), BTreeSet::from([1, 2, 3]));
        assert_eq!(page.summary, "Check canceled");
        assert!(
            page.hosts
                .iter()
                .all(|host| host.result.as_ref().unwrap().is_err())
        );
        let mut group = HostGroup::default();
        group.health_check.failed_services = Some(page);
        assert!(!group.can_view_run());
    }
}
