//! Plain-text snapshot of the displayed process table, across all its pages.
use super::*;
use w11term::{clipboard, diagnostic_text::approval_text};

fn field(value: Option<impl ToString>) -> String {
    value.map(|v| v.to_string()).unwrap_or_default()
}

pub(super) fn name_cell(name: &str) -> String {
    let mut name = approval_text(name);
    // Keep remote names in a single text cell when pasted into a spreadsheet.
    if name
        .trim_start()
        .starts_with(['=', '+', '-', '@', '"', '＝', '＋', '－', '＠'])
    {
        name.insert(0, '\'');
    }
    name
}

impl Browser {
    pub(in crate::app::health) fn copy_table(&mut self, revision: &Arc<()>, timestamp: &str) {
        self.copy_note = Some(if !Arc::ptr_eq(revision, &self.revision) {
            "The process list changed. Pause sampling and try again.".into()
        } else {
            match self.table_text(timestamp) {
                Ok(text) => match clipboard::write(&text) {
                    Ok(()) => match self.visible_count() {
                        1 => "Copied 1 process row".into(),
                        n => format!("Copied {n} process rows"),
                    },
                    Err(error) => format!("Could not copy process table · {error}"),
                },
                Err(message) => message.into(),
            }
        });
    }

    pub(super) fn table_text(&self, timestamp: &str) -> Result<String, &'static str> {
        if self.visible_count() == 0 || self.status.is_some() {
            return Err("No process rows to copy");
        }
        let mut text = String::from(
            "Sampled at\tScan\tPID\tPPID\tName\tState\tCPU %\tRSS bytes\tThreads\tAge s",
        );
        if self.metrics.identities {
            text.push_str("\tProcess change");
        }
        if self.metrics.rss_change {
            text.push_str("\tRSS change bytes");
        }
        if self.metrics.uses_baseline() {
            text.push_str("\tBaseline\tInterval s");
        }
        if self.metrics.storage {
            text.push_str(if self.metrics.uses_baseline() {
                "\tRead B/s\tWrite B/s\tI/O interval s"
            } else {
                "\tRead B/s\tWrite B/s\tInterval s"
            });
        }
        if self.order == Order::MajorFaults {
            text.push_str("\tMajor faults/s");
        }
        let mut matched = vec![false; self.rows.len()];
        if self.tree.enabled {
            text.push_str("\tDepth\tRow");
            for &index in &self.matches {
                matched[index] = true;
            }
        }
        let scan = if self.partial { "Partial" } else { "Complete" };
        for offset in 0..self.visible_count() {
            let (index, position) = self.visible_row(offset);
            let row = &self.rows[index];
            let mut cells = vec![
                timestamp.to_owned(),
                scan.to_owned(),
                row.pid.to_string(),
                field(row.parent_pid),
                name_cell(&row.name),
                field(row.state),
                field(row.cpu.map(|n| format!("{}.{}", n / 10, n % 10))),
                row.resident.to_string(),
                field(row.threads),
                field(row.age_seconds),
            ];
            if self.metrics.identities {
                cells.push(resident::identity(self.memory.earlier(index)).into());
            }
            if self.metrics.rss_change {
                cells.push(field(self.memory.change(index, row)));
            }
            if self.metrics.uses_baseline() {
                let (source, elapsed) = self.memory.baseline();
                cells.push(source.into());
                cells.push(field(elapsed.map(|d| d.as_secs_f64())));
            }
            if self.metrics.storage {
                cells.push(field(row.storage.map(|rates| rates.read)));
                cells.push(field(row.storage.map(|rates| rates.write)));
                cells.push(field(
                    self.storage
                        .and_then(|s| s.elapsed)
                        .map(|d| d.as_secs_f64()),
                ));
            }
            if self.order == Order::MajorFaults {
                cells.push(field(
                    row.major_millifaults_per_second
                        .map(|n| format!("{}.{:03}", n / 1000, n % 1000)),
                ));
            }
            if let Some(position) = position {
                cells.push(position.depth.to_string());
                cells.push(if matched[index] { "Match" } else { "Parent" }.into());
            }
            text.push_str("\r\n");
            text.push_str(&cells.join("\t"));
            if text.len() > clipboard::MAX_TEXT {
                return Err("Process table exceeds 1 MiB. Narrow the filter and copy again.");
            }
        }
        Ok(text)
    }

    pub(super) fn count_row(
        &self,
        count: &str,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        let revision = self.revision.clone();
        let paused = app.health.sampling.paused();
        let action = if paused && self.visible_count() > 0 && self.status.is_none() {
            Some(self.review_button(app, ctx))
        } else if !paused && self.can_watch() {
            Some(self.watch_button(ctx))
        } else {
            None
        };
        let label = caption(count).vertical_alignment(VerticalAlignment::Center);
        let copy = title_tools::button("Copy process table")
                    .grid_column(if action.is_some() { 2 } else { 1 })
                    .width(32.0)
                    .height(28.0)
                    .is_enabled(self.visible_count() > 0)
                    .on_click(ctx.callback(move |_| message(Action::CopyTable(visit.clone(), revision.clone()))))
                    .content(FontIcon::new().glyph("\u{e8c8}").tooltip_with(title_tools::below(
                        "Copy process table · Tab-separated text across all pages, including visible parents"
                    )));
        let grid = Grid::new().column_spacing(6.0);
        if let Some(action) = action {
            grid.columns([GridLength::Star(1.0), GridLength::Auto, GridLength::Auto])
                .children((label, action, copy))
        } else {
            grid.columns([GridLength::Star(1.0), GridLength::Auto])
                .children((label, copy))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::row;
    use super::*;

    #[test]
    fn copy_uses_all_matching_pages_in_rank_order_and_skips_unknown_values() {
        let mut list = Browser {
            rows: (1..=24)
                .map(|pid| {
                    row(
                        pid,
                        if pid == 12 { "hidden" } else { "worker" },
                        u64::from(pid),
                        (pid > 1).then_some(0),
                    )
                })
                .collect(),
            partial: true,
            ..Browser::default()
        };
        list.filter("worker".into());
        list.order(Order::Memory);
        list.page(1);
        assert_eq!(list.page, 1);
        let text = list.table_text("stamp").unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 24);
        assert_eq!(lines[1], "stamp\tPartial\t24\t\tworker\t\t0.0\t24\t\t");
        assert_eq!(lines[23], "stamp\tPartial\t1\t\tworker\t\t\t1\t\t");
        assert!(!text.contains("\t12\t"));
        let earlier = list.revision.clone();
        list.filter("missing".into());
        list.copy_table(&earlier, "new");
        assert!(list.copy_note.as_deref().unwrap().contains("changed"));
        assert!(list.table_text("new").is_err());
    }

    #[test]
    fn tree_copy_keeps_context_marks_matches_and_respects_collapse() {
        let mut list = Browser {
            rows: [
                row(10, "parent", 0, None),
                Row {
                    parent_pid: Some(10),
                    state: Some('S'),
                    threads: Some(3),
                    age_seconds: Some(75),
                    ..row(11, "child", 32, Some(103))
                },
                row(12, "other", 50, None),
            ]
            .into(),
            ..Browser::default()
        };
        list.set_tree(true);
        list.set_branch((10, 0), false);
        assert!(!list.table_text("now").unwrap().contains("child"));
        list.filter("child".into());
        let text = list.table_text("now").unwrap();
        assert!(text.contains("0\tParent\r\n"));
        assert!(text.ends_with("11\t10\tchild\tS\t10.3\t32\t3\t75\t1\tMatch"));
        assert!(!text.contains("other"));
    }

    #[test]
    fn copy_escapes_remote_cells_and_refuses_an_oversized_table() {
        for name in ["=1+2", " +cmd", " -A", "@name", "\"quoted", "＝sum"] {
            assert_eq!(name_cell(name), format!("'{name}"));
        }
        assert_eq!(name_cell("normal worker"), "normal worker");
        let cell = name_cell("one\ttwo\r\nthree\u{202e}");
        assert!(!cell.contains(['\t', '\r', '\n', '\u{202e}']));
        let mut list = Browser {
            rows: [row(9, &"x".repeat(clipboard::MAX_TEXT), 50, None)].into(),
            ..Browser::default()
        };
        list.update_matches();
        assert!(list.table_text("now").unwrap_err().contains("1 MiB"));
    }
}
