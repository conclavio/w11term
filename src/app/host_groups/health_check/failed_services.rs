use super::*;
use health::{ServiceUnit, group::failed_services};
use w11term::diagnostic_text::approval_text_preview;

struct Host {
    pane: u64,
    name: String,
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

    fn view(&self) -> KeyedView {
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
                let names = units
                    .iter()
                    .map(ServiceUnit::name)
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    label,
                    TextBlock::new()
                        .text(names)
                        .text_wrapping(TextWrapping::Wrap)
                        .into(),
                )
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
    running: Option<oneshot::Sender<()>>,
    summary: String,
}

impl Page {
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
        let rows = self.hosts.iter().map(Host::view).collect::<Vec<_>>();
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
                        )),
                    TextBlock::new()
                        .text(&self.summary)
                        .text_wrapping(TextWrapping::Wrap),
                )),
                ScrollViewer::new()
                    .grid_row(1)
                    .vertical_scroll_bar_visibility(ScrollBarVisibility::Auto)
                    .content(StackPanel::new().spacing(16.0).keyed_children(rows)),
            ))
    }
}

impl TerminalApp {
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
                running: None,
                summary: "The checked hosts changed. Go back and review the roster.".into(),
            });
            return;
        };
        let mut sources = Vec::new();
        let mut hosts = Vec::new();
        for target in shown {
            let pane = target.pane;
            let result = match self.group_health_target(pane) {
                Ok(source) => {
                    sources.push((pane, source));
                    None
                }
                Err(error) => Some(Err(format!("{error:#}"))),
            };
            hosts.push(Host {
                pane,
                name: target.names.display(pane),
                result,
            });
        }
        let (cancel, stopped) = oneshot::channel();
        let mut page = Page {
            hosts,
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
                result: None,
            })
            .collect();
        (
            Page {
                hosts,
                running: Some(cancel),
                summary: String::new(),
            },
            stopped,
        )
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
