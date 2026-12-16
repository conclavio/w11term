//! Keep original process indices across local sorting, filtering and paging.
use super::*;

const PAGE_SIZE: usize = 12;

#[derive(Default)]
pub(super) struct Browser {
    pub filter: String,
    pub page: usize,
    // A panel ticket guards the connection. This revision also retires the
    // buttons from the previous results without dropping queued typing.
    pub revision: u64,
    indices: Vec<usize>,
}

impl Browser {
    pub fn refresh<'a>(&mut self, rows: impl Iterator<Item = (&'a str, &'a str, Option<i32>)>) {
        let query = Query::names_and_details(&self.filter);
        let mut matches = rows
            .enumerate()
            .filter_map(|(index, (command, state, code))| {
                let exit = code.map(|n| format!("exit {n}")).unwrap_or_default();
                let fields = [(command, true), (state, true), (exit.as_str(), false)];
                query
                    .rank_text_fields(fields.into_iter())
                    .map(|rank| (rank, index))
            })
            .collect::<Vec<_>>();
        // Server order breaks ties, including the empty filter.
        matches.sort_by_key(|&(rank, _)| rank);
        self.indices = matches.into_iter().map(|(_, i)| i).collect();
        self.page = self.page.min(self.pages().saturating_sub(1));
        self.revision += 1;
    }

    pub fn pages(&self) -> usize {
        self.indices.len().div_ceil(PAGE_SIZE)
    }

    pub fn visible(&self) -> &[usize] {
        let start = self.page * PAGE_SIZE;
        &self.indices[start..(start + PAGE_SIZE).min(self.indices.len())]
    }

    pub fn range_label(&self) -> String {
        let count = self.indices.len();
        if count <= PAGE_SIZE {
            return if count == 1 {
                "1 command".into()
            } else {
                format!("{count} commands")
            };
        }
        let start = self.page * PAGE_SIZE;
        if self.visible().len() == 1 {
            format!("{} of {count}", start + 1)
        } else {
            format!("{}–{} of {count}", start + 1, start + self.visible().len())
        }
    }

    pub fn go_to(&mut self, revision: u64, page: usize) {
        if revision == self.revision && page != self.page && page < self.pages() {
            self.page = page;
            self.revision += 1;
        }
    }

    pub fn can_read(&self, revision: u64, index: usize) -> bool {
        revision == self.revision && self.visible().contains(&index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_row_click_never_reads_a_different_page_or_refreshed_run() {
        let mut browser = Browser::default();
        let rows = std::iter::repeat_n(("uptime", "completed", Some(0)), 25);
        browser.refresh(rows.clone());
        assert_eq!(browser.range_label(), "1–12 of 25");
        let first = browser.revision;
        assert!(browser.can_read(first, 11));
        assert!(!browser.can_read(first, 12));
        browser.go_to(first, 2);
        assert_eq!(browser.visible(), &[24]);
        assert_eq!(browser.range_label(), "25 of 25");
        browser.go_to(first, 1);
        browser.go_to(browser.revision, usize::MAX);
        assert_eq!(browser.page, 2);
        assert!(!browser.can_read(first, 24));
        let before = browser.revision;
        browser.refresh(rows.take(1));
        assert_eq!(browser.page, 0);
        assert_eq!(browser.range_label(), "1 command");
        assert!(!browser.can_read(before, 0));
        assert!(!browser.can_read(first, 0));
    }

    #[test]
    fn fuzzy_commands_status_and_exit_codes_share_one_local_filter() {
        let long = format!("{} private-command", "雪".repeat(255));
        let rows = [
            ("private-command", "running", None),
            ("private-command", "completed", Some(7)),
            (long.as_str(), "completed", Some(0)),
            ("uptime", "completed", Some(0)),
        ];
        let mut browser = Browser {
            filter: "PRVTCMD COMPLETED EXIT 0".into(),
            ..Default::default()
        };
        browser.refresh(rows.into_iter());
        assert_eq!(browser.visible(), &[2]);
        let before = browser.revision;
        browser.filter = "private !running".into();
        browser.refresh(rows.into_iter());
        assert_eq!(browser.visible(), &[1, 2]);
        assert!(!browser.can_read(before, 2));
        browser.filter = "definitely-missing".into();
        browser.refresh(rows.into_iter());
        assert!(browser.visible().is_empty());
        assert_eq!(browser.pages(), 0);
    }
}
