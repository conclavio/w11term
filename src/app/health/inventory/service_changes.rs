//! Compare complete live service lists. Missing units are display-only rows,
//! kept out of the inventory used to authorize log and inspection actions.
use super::*;
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, BTreeSet};
use w11term::clipboard;

pub enum Edit {
    Pin,
    Clear,
    ChangesOnly(bool),
}

struct Baseline {
    at: DateTime<Utc>,
    services: BTreeMap<String, Arc<Service>>,
}

#[derive(Default, Clone)]
pub(super) struct Settings {
    pinned: Option<Arc<Baseline>>,
    pub(super) changes_only: bool,
}

#[derive(Default)]
pub(super) struct Comparison {
    pub(super) settings: Settings,
    ticket: Arc<()>,
    copy_current: bool,
    copy_revision: Arc<()>,
    copy_notice: Option<String>,
    at: Option<DateTime<Utc>>,
    notes: BTreeMap<String, String>,
    new: usize,
    pub(super) missing: Vec<Row>,
}

#[derive(PartialEq)]
struct State<'a> {
    runtime: Option<(&'a str, &'a str, &'a str)>,
    installed: Option<&'a str>,
    start: Option<u64>,
}

impl<'a> From<&'a Service> for State<'a> {
    fn from(service: &'a Service) -> Self {
        Self {
            runtime: service
                .runtime
                .as_ref()
                .map(|s| (s.active.as_str(), s.sub.as_str(), s.load.as_str())),
            installed: service.installed.as_deref(),
            start: service.runtime.as_ref().and_then(|s| s.started_us),
        }
    }
}

fn change(before: State<'_>, after: State<'_>) -> Option<String> {
    let mut notes = Vec::new();
    if before.runtime != after.runtime {
        notes.push(match before.runtime {
            Some((active, sub, load)) => format!("Previously {active} · {sub} ({load})"),
            None => "Previously not loaded".into(),
        });
    }
    if before.installed != after.installed {
        notes.push(match (before.installed, after.installed) {
            (Some(old), None) => format!("Previously {old} · Unit file no longer listed"),
            (Some(old), _) => format!("Previously {old}"),
            (None, _) => "Unit file newly listed".into(),
        });
    }
    // The optional systemd query reports a monotonic start or active entry.
    // A missing timestamp cannot establish a restart.
    if matches!((before.start, after.start), (Some(a), Some(b)) if a != b) {
        notes.push("Start time changed".into());
    }
    (!notes.is_empty()).then(|| notes.join(" · "))
}

impl Comparison {
    pub(super) fn begin_refresh(&mut self) {
        // Visiting a journal can clear the browser's error after a failed
        // refresh. Only a fresh inventory should make the rows copyable again.
        self.copy_current = false;
        self.copy_notice = None;
    }

    pub(super) fn invalidate_copy(&mut self) {
        // A filter or sort changes the table without changing the journal window.
        self.copy_revision = Arc::new(());
        self.copy_notice = None;
    }

    fn window(&self, ticket: &Arc<()>) -> Option<(LogRange, log::Anchors)> {
        let before = self.settings.pinned.as_ref()?.at;
        let after = self.at?;
        if !Arc::ptr_eq(ticket, &self.ticket) || after <= before {
            return None;
        }
        changes::reading_window(before, after)
    }

    pub(super) fn loaded(&mut self, rows: &[Row]) {
        self.copy_current = true;
        self.at = Some(Utc::now());
        self.compare(rows);
    }

    fn compare(&mut self, rows: &[Row]) {
        self.ticket = Arc::new(());
        self.notes.clear();
        self.new = 0;
        self.missing.clear();
        let Some(pin) = self.settings.pinned.as_ref() else {
            return;
        };
        let mut seen = BTreeSet::new();
        for service in rows.iter().filter_map(|row| row.service.as_deref()) {
            let name = service.unit.name();
            seen.insert(name);
            let note = if let Some(before) = pin.services.get(name) {
                change(before.as_ref().into(), service.into())
            } else {
                self.new += 1;
                Some("Newly listed".into())
            };
            if let Some(note) = note {
                self.notes.insert(name.to_owned(), note);
            }
        }
        for (name, old) in &pin.services {
            if !seen.contains(name.as_str()) {
                let mut row = Row::from(old.clone());
                row.status = format!("No longer listed · Previously {}", row.status);
                row.started_us = None;
                row.service_status = ServiceStatus::All;
                self.missing.push(row);
            }
        }
    }

    pub(super) fn display_row<'a>(&'a self, rows: &'a [Row], index: usize) -> &'a Row {
        rows.get(index)
            .unwrap_or_else(|| &self.missing[index - rows.len()])
    }

    pub(super) fn note(&self, row: &Row) -> Option<&str> {
        self.notes.get(&row.name).map(String::as_str)
    }

    fn summary(&self) -> Option<String> {
        let pin = self.settings.pinned.as_ref()?;
        let at = self.at?;
        Some(format!(
            "{} changed · {} new · {} no longer listed\nPinned {} · Checked {}",
            self.notes.len() - self.new,
            self.new,
            self.missing.len(),
            inspection::local_time(pin.at),
            inspection::local_time(at)
        ))
    }
}

fn service_cells(service: Option<&Service>) -> [String; 5] {
    let runtime = service.and_then(|s| s.runtime.as_ref());
    [
        runtime.map(|s| s.load.as_str()),
        runtime.map(|s| s.active.as_str()),
        runtime.map(|s| s.sub.as_str()),
        service.and_then(|s| s.installed.as_deref()),
        runtime.map(|s| s.description.as_str()),
    ]
    .map(|value| spreadsheet_cell(value.unwrap_or_default()))
}

impl Browser {
    fn can_copy_services(&self) -> bool {
        self.live_services()
            && self.service_diff.copy_current
            && self.started
            && !self.pending()
            && matches!(self.inventory_refresh, InventoryRefresh::Idle)
            && self.error.is_none()
            && self.action_review.is_none()
            && !self.matches.is_empty()
    }

    fn service_table_text(&self, revision: &Arc<()>) -> Result<String, &'static str> {
        let diff = &self.service_diff;
        if !Arc::ptr_eq(revision, &diff.copy_revision) {
            return Err("The service list changed. Copy again.");
        }
        if !self.can_copy_services() {
            return Err("No current service rows to copy");
        }
        let checked = inspection::local_time(diff.at.ok_or("No service reading to copy")?);
        let baseline = diff
            .settings
            .pinned
            .as_ref()
            .map(|pin| (pin, inspection::local_time(pin.at)));
        let mut text =
            String::from("Checked at\tUnit\tLoad\tActive\tSubstate\tUnit file\tDescription");
        if baseline.is_some() {
            text.push_str("\tPinned at\tChange\tBefore load\tBefore active\tBefore substate\tBefore unit file\tBefore description");
        }
        for &index in &self.matches {
            let row = diff.display_row(&self.rows, index);
            let mut cells = vec![checked.clone(), spreadsheet_cell(&row.name)];
            // A missing display row carries its old Service for filtering. Only
            // the live list can supply values for the current columns.
            let current = self.rows.get(index).and_then(|r| r.service.as_deref());
            cells.extend(service_cells(current));
            if let Some((pin, pinned)) = &baseline {
                let change = if current.is_none() {
                    "No longer listed"
                } else {
                    diff.note(row).unwrap_or("Unchanged")
                };
                cells.push(pinned.clone());
                cells.push(spreadsheet_cell(change));
                cells.extend(service_cells(pin.services.get(&row.name).map(Arc::as_ref)));
            }
            text.push_str("\r\n");
            text.push_str(&cells.join("\t"));
            if text.len() > clipboard::MAX_TEXT {
                return Err("Service table exceeds 1 MiB. Narrow the filter and copy again.");
            }
        }
        Ok(text)
    }

    pub(super) fn copy_service_table(&mut self, visit: &Arc<()>, revision: &Arc<()>) {
        if !Arc::ptr_eq(visit, &self.visit) || !self.can_copy_services() {
            return;
        }
        self.service_diff.copy_notice = Some(match self.service_table_text(revision) {
            Ok(text) => match clipboard::write(&text) {
                Ok(()) => match self.matches.len() {
                    1 => "Copied 1 service row".into(),
                    n => format!("Copied {n} service rows"),
                },
                Err(error) => format!("Could not copy service table · {error}"),
            },
            Err(message) => message.into(),
        });
    }

    pub(super) fn service_copy_notice(&self) -> Option<KeyedView> {
        self.service_diff
            .copy_notice
            .as_deref()
            .filter(|_| self.can_copy_services())
            .map(|text| KeyedView::new("service-copy", caption(text)))
    }

    pub(super) fn with_service_interval(
        &self,
        item: View,
        row: &Row,
        name: &str,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let InventoryTarget::Service(unit) = &row.target else {
            return item;
        };
        let diff = &self.service_diff;
        if !self.live_services() || !unit.has_journal() || diff.window(&diff.ticket).is_none() {
            return item;
        }
        let visit = self.visit.clone();
        let ticket = diff.ticket.clone();
        let unit = unit.clone();
        let button = saved::comparison_button(
            &format!("Journal between service lists for {name}"),
            "\u{e8a5}",
            !self.pending(),
            ctx.callback(move |_| {
                message(Action::ServiceInterval(
                    visit.clone(),
                    ticket.clone(),
                    unit.clone(),
                ))
            }),
        );
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                item,
                Border::new()
                    .grid_column(1)
                    .vertical_alignment(VerticalAlignment::Center)
                    .content(button),
            ))
    }

    pub(super) fn service_interval(
        &self,
        visit: &Arc<()>,
        ticket: &Arc<()>,
        unit: &ServiceUnit,
    ) -> Option<Browser> {
        if !self.live_services()
            || self.pending()
            || self.action_review.is_some()
            || !Arc::ptr_eq(visit, &self.visit)
            || !unit.has_journal()
        {
            return None;
        }
        let (range, _) = self.service_diff.window(ticket)?;
        // Removed units are eligible for this read-only historical query only.
        // Require the exact unit from the current page of the same comparison.
        let target = InventoryTarget::Service(unit.clone());
        if !self
            .matches
            .iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .any(|&i| self.service_diff.display_row(&self.rows, i).target == target)
        {
            return None;
        }
        let mut log = Browser {
            return_label: "Back to services",
            start_range: Some(range),
            comparison_ticket: Some(ticket.clone()),
            direct: true,
            ..Browser::new(Kind::Systemd)
        };
        log.select_target_log(target, unit.name().to_owned());
        Some(log)
    }

    pub(super) fn service_list_anchors(&self) -> Option<log::Anchors> {
        let original = if self.host_journal().is_some() {
            self.return_browser.as_deref()?
        } else {
            self
        };
        let parent = original.return_browser.as_ref()?;
        let (expected, anchors) = parent
            .service_diff
            .window(original.comparison_ticket.as_ref()?)?;
        (self.history.loaded == Some(expected) && original.history.loaded == Some(expected))
            .then_some(anchors)
    }

    pub(super) fn live_services(&self) -> bool {
        self.section() == Some(Section::Services) && self.interval_services.is_none()
    }

    pub(super) fn edit_comparison(
        &mut self,
        visit: &Arc<()>,
        ticket: &Arc<()>,
        edit: Edit,
    ) -> bool {
        if !self.live_services()
            || self.pending()
            || !self.list_loaded
            || !Arc::ptr_eq(visit, &self.visit)
            || !Arc::ptr_eq(ticket, &self.service_diff.ticket)
        {
            return false;
        }
        let diff = &mut self.service_diff;
        match edit {
            Edit::Pin if diff.settings.pinned.is_none() && self.error.is_none() => {
                let Some(at) = diff.at else { return false };
                let services = self
                    .rows
                    .iter()
                    .filter_map(|row| Some((row.name.clone(), row.service.clone()?)))
                    .collect::<BTreeMap<_, _>>();
                if services.len() != self.rows.len() {
                    return false;
                }
                diff.settings.pinned = Some(Arc::new(Baseline { at, services }));
                diff.compare(&self.rows);
            }
            Edit::Clear if diff.settings.pinned.is_some() => {
                diff.settings = Settings::default();
                diff.compare(&self.rows);
            }
            Edit::ChangesOnly(enabled)
                if diff.settings.pinned.is_some() && diff.settings.changes_only != enabled =>
            {
                diff.settings.changes_only = enabled;
            }
            _ => return false,
        }
        true
    }

    pub(super) fn service_count(&self, count: TextBlock, ctx: &ViewContext<TerminalApp>) -> View {
        let diff = &self.service_diff;
        let pinned = diff.settings.pinned.is_some();
        let toggle = if pinned {
            let visit = self.visit.clone();
            let ticket = diff.ticket.clone();
            CheckBox::new()
                .grid_column(1)
                .automation_name("Changes only")
                .is_checked(diff.settings.changes_only)
                .is_enabled(!self.pending())
                .on_is_checked_changed(ctx.callback(move |enabled| {
                    message(Action::ServiceComparison(
                        visit.clone(),
                        ticket.clone(),
                        Edit::ChangesOnly(enabled),
                    ))
                }))
                .content("Changes only")
        } else {
            View::empty()
        };
        let visit = self.visit.clone();
        let ticket = diff.ticket.clone();
        let (label, glyph) = if pinned {
            ("Clear service list baseline", "\u{e77a}")
        } else {
            ("Use service list as baseline", "\u{e718}")
        };
        let pin = saved::comparison_button(
            label,
            glyph,
            !self.pending() && (pinned || self.error.is_none()),
            ctx.callback(move |_| {
                message(Action::ServiceComparison(
                    visit.clone(),
                    ticket.clone(),
                    if pinned { Edit::Clear } else { Edit::Pin },
                ))
            }),
        );
        let visit = self.visit.clone();
        let revision = diff.copy_revision.clone();
        let copy = saved::comparison_button(
            "Copy service table",
            "\u{e8c8}",
            self.can_copy_services(),
            ctx.callback(move |_| {
                message(Action::CopyServiceTable(visit.clone(), revision.clone()))
            }),
        );
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(4.0)
            .children((
                count.vertical_alignment(VerticalAlignment::Center),
                toggle,
                Border::new().grid_column(2).content(pin),
                Border::new().grid_column(3).content(copy),
            ))
    }

    pub(super) fn service_summary(&self) -> Option<KeyedView> {
        self.service_diff
            .summary()
            .map(|text| KeyedView::new("service-summary", caption(&text)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(name: &str, installed: &str) -> Row {
        Row::from(Service {
            unit: ServiceUnit::parse_instance(name).unwrap(),
            runtime: None,
            installed: Some(installed.into()),
        })
    }

    fn edit(browser: &mut Browser, prefs: &mut Preferences, change: Edit) {
        browser.edit_listing(
            Action::ServiceComparison(
                browser.visit.clone(),
                browser.service_diff.ticket.clone(),
                change,
            ),
            prefs,
        );
    }

    #[test]
    fn compares_structured_states_and_only_known_starts() {
        let current = |start| State {
            runtime: Some(("active", "running", "loaded")),
            installed: Some("enabled"),
            start,
        };
        assert_eq!(change(current(None), current(Some(4))), None);
        assert_eq!(change(current(Some(2)), current(None)), None);
        assert_eq!(change(current(Some(4)), current(Some(4))), None);
        assert_eq!(
            change(current(Some(9)), current(Some(4))).as_deref(),
            Some("Start time changed")
        );
        let before = State {
            runtime: Some(("failed", "failed", "loaded")),
            installed: Some("disabled"),
            start: None,
        };
        assert_eq!(
            change(before, current(Some(1))).as_deref(),
            Some("Previously failed · failed (loaded) · Previously disabled")
        );
        for runtime in [
            None,
            Some(("active", "exited", "loaded")),
            Some(("active", "running", "masked")),
        ] {
            assert!(
                change(
                    State {
                        runtime,
                        ..current(None)
                    },
                    current(None)
                )
                .is_some()
            );
        }
    }

    #[test]
    fn service_copy_follows_filter_and_sort_across_all_pages() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        list.started = true;
        let names: Vec<_> = (0..=PAGE)
            .map(|n| format!("worker{n:02}.service"))
            .collect();
        list.set_rows(
            names
                .iter()
                .rev()
                .map(|name| service(name, "enabled"))
                .chain([service("hidden.service", "enabled")])
                .collect(),
        );
        let original = list.service_diff.copy_revision.clone();
        list.filter_selection("worker".into());
        assert!(list.service_table_text(&original).is_err());
        let filtered = list.service_diff.copy_revision.clone();
        list.edit_listing(
            Action::ServiceOrder(list.visit.clone(), ServiceOrder::Name),
            &mut prefs,
        );
        assert!(list.service_table_text(&filtered).is_err());
        let sorted = list.service_diff.copy_revision.clone();
        list.edit_listing(Action::Page(list.visit.clone(), 1), &mut prefs);
        assert_eq!(list.page, 1);
        let text = list.service_table_text(&sorted).unwrap();
        assert!(!text.contains("Pinned at"));
        let copied: Vec<_> = text
            .lines()
            .skip(1)
            .map(|row| row.split('\t').nth(1).unwrap())
            .collect();
        assert_eq!(copied, names);
        list.set_rows(vec![service("worker00.service", "disabled")]);
        assert!(list.service_table_text(&sorted).is_err());
        list.copy_service_table(&Arc::new(()), &sorted);
        assert!(list.service_diff.copy_notice.is_none());
        list.copy_service_table(&list.visit.clone(), &sorted);
        assert_eq!(
            list.service_diff.copy_notice.as_deref(),
            Some("The service list changed. Copy again.")
        );
        list.error = Some("refresh failed".into());
        assert!(!list.can_copy_services());
        list.error = None;
        list.started = false;
        assert!(matches!(
            list.next_request(),
            Some(Request::Inventory(Kind::Systemd))
        ));
        list.return_to_listing();
        assert!(!list.can_copy_services());
        list.set_rows(vec![service("worker00.service", "active")]);
        assert!(list.can_copy_services());
    }

    #[test]
    fn service_copy_keeps_baseline_and_current_values_separate() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        list.started = true;
        list.set_rows(vec![
            service("old.service", "enabled"),
            service("same.service", "enabled"),
            service("changed.service", "disabled"),
        ]);
        edit(&mut list, &mut prefs, Edit::Pin);
        list.set_rows(vec![
            service("new.service", "enabled"),
            service("same.service", "enabled"),
            service("changed.service", "enabled"),
        ]);
        let original = list.service_diff.copy_revision.clone();
        edit(&mut list, &mut prefs, Edit::ChangesOnly(true));
        assert!(list.service_table_text(&original).is_err());
        let text = list
            .service_table_text(&list.service_diff.copy_revision)
            .unwrap();
        let lines: Vec<Vec<_>> = text
            .lines()
            .map(|line| line.split('\t').collect())
            .collect();
        assert_eq!(lines.len(), 4);
        assert!(lines.iter().all(|line| line.len() == 14));
        assert_eq!(lines[1][1], "new.service");
        assert_eq!(lines[1][8], "Newly listed");
        assert!(lines[1][9..].iter().all(|cell| cell.is_empty()));
        assert_eq!(lines[2][1], "changed.service");
        assert_eq!((lines[2][5], lines[2][12]), ("enabled", "disabled"));
        assert_eq!(lines[3][1], "old.service");
        assert!(lines[3][2..7].iter().all(|cell| cell.is_empty()));
        assert_eq!((lines[3][8], lines[3][12]), ("No longer listed", "enabled"));
        list.filter_selection("absent".into());
        assert!(!list.can_copy_services());
    }

    #[test]
    fn service_copy_escapes_remote_cells_and_rejects_oversized_tables() {
        let mut list = Browser::new(Kind::Systemd);
        list.started = true;
        list.set_rows(vec![service(
            "-worker.service",
            " =1+2\tnew\r\nrow\u{202e}",
        )]);
        let text = list
            .service_table_text(&list.service_diff.copy_revision)
            .unwrap();
        assert_eq!(text.lines().count(), 2);
        let cells: Vec<_> = text.lines().nth(1).unwrap().split('\t').collect();
        assert_eq!(cells.len(), 7);
        assert_eq!(cells[1], "'-worker.service");
        assert!(cells[5].starts_with("' =1+2"));
        assert!(!cells[5].contains('\u{202e}'));
        list.set_rows(vec![service(
            "big.service",
            &"x".repeat(clipboard::MAX_TEXT),
        )]);
        assert!(
            list.service_table_text(&list.service_diff.copy_revision)
                .unwrap_err()
                .contains("1 MiB")
        );
    }

    #[test]
    fn full_pin_precedes_search_and_paging_and_missing_rows_stay_read_only() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        let items = || (0..PAGE + 2).map(|n| service(&format!("worker{n}.service"), "enabled"));
        list.set_rows(items().collect());
        list.query = "unit:worker0.service".into();
        list.update_matches();
        edit(&mut list, &mut prefs, Edit::Pin);
        assert_eq!(
            list.service_diff
                .settings
                .pinned
                .as_ref()
                .unwrap()
                .services
                .len(),
            PAGE + 2
        );
        let clear = Action::ServiceComparison(
            list.visit.clone(),
            list.service_diff.ticket.clone(),
            Edit::Clear,
        );
        list.set_rows(
            items()
                .skip(1)
                .chain([service("Worker0.service", "enabled")])
                .collect(),
        );
        list.edit_listing(clear, &mut prefs);
        assert_eq!(list.service_diff.new, 1);
        assert_eq!(list.service_diff.missing.len(), 1);
        assert_eq!(list.matches, [PAGE + 2]);
        assert_eq!(
            list.service_diff
                .display_row(&list.rows, list.matches[0])
                .name,
            "worker0.service"
        );
        assert!(!list.rows.iter().any(|r| r.name == "worker0.service"));
        list.query.clear();
        list.page = 1;
        list.service_order = ServiceOrder::Name;
        edit(&mut list, &mut prefs, Edit::ChangesOnly(true));
        assert_eq!(list.page, 0);
        assert_eq!(list.matches, [PAGE + 1, PAGE + 2]);
        list.service_status = ServiceStatus::NotLoaded;
        list.update_matches();
        assert_eq!(list.matches, [PAGE + 1]);
        list.filter_selection("unit:worker1.service".into());
        assert_eq!(list.matches, [0]);
        assert!(prefs.comparison.changes_only);
        edit(&mut list, &mut prefs, Edit::Clear);
        assert!(list.service_diff.missing.is_empty() && !prefs.comparison.changes_only);
        assert!(prefs.comparison.pinned.is_none());
    }

    #[test]
    fn only_a_successful_live_list_can_be_pinned() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        edit(&mut list, &mut prefs, Edit::Pin);
        assert!(prefs.comparison.pinned.is_none());
        list.set_rows(vec![service("app.service", "enabled")]);
        list.error = Some("refresh failed".into());
        edit(&mut list, &mut prefs, Edit::Pin);
        assert!(prefs.comparison.pinned.is_none());
        list.error = None;
        for mode in [IntervalServices::Current, IntervalServices::Journal(None)] {
            list.interval_services = Some(mode);
            edit(&mut list, &mut prefs, Edit::Pin);
            assert!(prefs.comparison.pinned.is_none());
        }
        list.interval_services = None;
        let mut docker = prefs.open(Kind::Docker);
        docker.set_rows(vec![]);
        edit(&mut docker, &mut prefs, Edit::Pin);
        assert!(prefs.comparison.pinned.is_none());
        edit(&mut list, &mut prefs, Edit::Pin);
        edit(&mut list, &mut prefs, Edit::ChangesOnly(true));
        assert!(prefs.comparison.pinned.is_some());
        let mut next = prefs.open(Kind::Systemd);
        assert!(next.service_diff.summary().is_none());
        next.set_rows(vec![service("app.service", "disabled")]);
        assert_eq!(next.matches, [0]);
        next.set_rows(vec![service("app.service", "enabled")]);
        assert!(next.matches.is_empty());
    }

    #[test]
    fn refresh_behind_a_service_journal_updates_the_comparison_before_back() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        let name = "worker.service";
        list.set_rows(vec![service(name, "disabled")]);
        edit(&mut list, &mut prefs, Edit::Pin);
        let ticket = list.service_diff.ticket.clone();
        list.select_target_log(list.rows[0].target.clone(), name.into());
        assert!(matches!(list.next_request(), Some(Request::Log(..))));
        list.refresh_inventory_state(Kind::Systemd);
        assert!(matches!(
            list.next_request(),
            Some(Request::Inventory(Kind::Systemd))
        ));
        list.set_rows(vec![service(name, "enabled")]);
        list.return_to_listing();
        edit(&mut list, &mut prefs, Edit::ChangesOnly(true));
        assert!(!Arc::ptr_eq(&ticket, &list.service_diff.ticket));
        assert_eq!(list.matches, [0]);
        assert_eq!(
            list.service_diff.note(&list.rows[0]),
            Some("Previously disabled")
        );
    }

    #[test]
    fn service_journals_use_the_pinned_receipt_and_exact_current_unit() {
        let mut prefs = Preferences::default();
        let mut list = prefs.open(Kind::Systemd);
        let unit = ServiceUnit::parse_instance("gone.service").unwrap();
        let unknown = ServiceUnit::parse_instance("other.service").unwrap();
        let before = DateTime::from_timestamp(1_800_000_000, 420_000_000).unwrap();
        let after = DateTime::from_timestamp(1_800_000_040, 210_000_000).unwrap();
        list.set_rows(vec![service(unit.name(), "enabled")]);
        list.service_diff.at = Some(before);
        edit(&mut list, &mut prefs, Edit::Pin);
        let stale = list.service_diff.ticket.clone();
        assert!(list.service_interval(&list.visit, &stale, &unit).is_none());
        list.set_rows(vec![service("new.service", "static")]);
        list.service_diff.at = Some(after);
        let ticket = list.service_diff.ticket.clone();
        assert!(list.service_interval(&list.visit, &stale, &unit).is_none());
        assert!(
            list.service_interval(&list.visit, &ticket, &unknown)
                .is_none()
        );
        assert!(
            list.service_interval(&Arc::new(()), &ticket, &unit)
                .is_none()
        );
        let mut journal = list.service_interval(&list.visit, &ticket, &unit).unwrap();
        list.filter_selection("unit:new.service".into());
        assert!(list.service_interval(&list.visit, &ticket, &unit).is_none());
        let Some(Request::Log(
            LogSource::Target(InventoryTarget::Service(target), _),
            Some(range),
            None,
        )) = journal.next_request()
        else {
            panic!("missing bounded service journal");
        };
        assert_eq!(target, unit);
        let (from, until) = range.bounds();
        assert_eq!(from.timestamp(), before.timestamp());
        assert_eq!(until.timestamp(), after.timestamp() + 1);
        journal.return_browser = Some(Box::new(list));
        assert!(journal.service_list_anchors().is_none());
        journal.history.loaded = Some(range);
        let anchors = log::Anchors::Inspections { before, after };
        assert!(journal.service_list_anchors() == Some(anchors));
        assert!(journal.inspection_log().is_none());
        let mut host = Browser::historical_host_journal(
            HostJournal::System,
            range,
            "Back",
            JournalFilter::default(),
        );
        host.history.loaded = Some(range);
        host.return_browser = Some(Box::new(journal));
        assert!(host.service_list_anchors() == Some(anchors));
        host.history.loaded = LogRange::around_sample(before);
        assert!(host.service_list_anchors().is_none());
        let original = host.return_browser.as_mut().unwrap();
        original.comparison_ticket = Some(Arc::new(()));
        assert!(original.service_list_anchors().is_none());
    }

    #[test]
    fn only_verified_siblings_share_the_pin() {
        let mut panel = Panel::default();
        let first = Connection {
            pane: 1,
            generation: 1,
        };
        let second = Connection {
            pane: 2,
            generation: 1,
        };
        panel.select_live(first, "dev@host:22".into(), 100);
        let mut list = panel.inventory_preferences.open(Kind::Systemd);
        list.set_rows(vec![service("app.service", "enabled")]);
        edit(&mut list, &mut panel.inventory_preferences, Edit::Pin);
        edit(
            &mut list,
            &mut panel.inventory_preferences,
            Edit::ChangesOnly(true),
        );
        panel.inventory = Some(list);
        panel.suspend_live();
        panel.select_live(second, "dev@host:22".into(), 100);
        let sibling = panel.inventory.as_mut().unwrap();
        sibling.set_rows(vec![]);
        assert_eq!(sibling.service_diff.missing.len(), 1);
        assert!(sibling.service_diff.settings.changes_only);
        panel.select_live(
            Connection {
                generation: 2,
                ..second
            },
            "dev@host:22".into(),
            101,
        );
        assert!(panel.inventory_preferences.comparison.pinned.is_none());
        assert!(!panel.inventory_preferences.comparison.changes_only);
    }
}
