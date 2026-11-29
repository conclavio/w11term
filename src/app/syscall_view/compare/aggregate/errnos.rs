use super::*;
use trace::ErrnoChange;

const ERRNOS_PER_PAGE: usize = 16;

impl ViewState {
    fn selected_syscall(&self) -> Option<&SummaryChange> {
        self.result.as_ref()?.rows().get(self.selected)
    }

    pub(super) fn page_errnos(&mut self, next: bool) {
        if let Some(row) = self.selected_syscall() {
            let page = self.selected_errno / ERRNOS_PER_PAGE;
            let next = step(page, row.errnos().len().div_ceil(ERRNOS_PER_PAGE), next);
            if next != page {
                self.selected_errno = next * ERRNOS_PER_PAGE;
            }
        }
    }

    pub(super) fn select_errno(
        &mut self,
        revision: u64,
        syscall: usize,
        page: usize,
        index: usize,
    ) {
        if revision == self.revision
            && syscall == self.selected
            && page == self.selected_errno / ERRNOS_PER_PAGE
            && index < ERRNOS_PER_PAGE
            && let Some(row) = self.selected_syscall()
        {
            let index = page * ERRNOS_PER_PAGE + index;
            if index < row.errnos().len() {
                self.selected_errno = index;
            }
        }
    }

    pub(super) fn errno_details(
        &self,
        tab: TabId,
        errnos: &[ErrnoChange],
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let Some(errno) = errnos.get(self.selected_errno) else {
            return Vec::new();
        };
        let syscall = self.selected;
        let revision = self.revision;
        let page = self.selected_errno / ERRNOS_PER_PAGE;
        let start = page * ERRNOS_PER_PAGE;
        let pages = errnos.len().div_ceil(ERRNOS_PER_PAGE);
        let items: Vec<_> = errnos[start..]
            .iter()
            .take(ERRNOS_PER_PAGE)
            .map(|errno| format!("{} · {:+}", errno.errno, errno.delta()))
            .collect();
        let mut fields = vec![
            line("errno-heading", "Errno breakdown".to_owned()),
            KeyedView::new(
                format!("errno-{revision}-{syscall}-{page}"),
                ComboBox::new()
                    .automation_name("Syscall error code")
                    .items_source(items)
                    .selected_index(self.selected_errno - start)
                    .is_enabled(idle)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            event(Action::ErrnoSelect {
                                tab,
                                revision,
                                syscall,
                                page,
                                index,
                            })
                        })
                    })),
            ),
        ];
        if pages > 1 {
            fields.push(KeyedView::new(
                "errno-pages",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(6.0)
                    .keyed_children(vec![
                        KeyedView::new(
                            "previous",
                            Button::new()
                                .is_enabled(idle && page > 0)
                                .on_click(
                                    ctx.callback(move |_| event(Action::ErrnoPage(tab, false))),
                                )
                                .content("Previous error codes"),
                        ),
                        line("page", format!("{} of {pages}", page + 1)),
                        KeyedView::new(
                            "next",
                            Button::new()
                                .is_enabled(idle && page + 1 < pages)
                                .on_click(
                                    ctx.callback(move |_| event(Action::ErrnoPage(tab, true))),
                                )
                                .content("Next error codes"),
                        ),
                    ]),
            ));
        }
        let [working, failing] = errno
            .sides
            .map(|stats| stats.map_or(0, |stats| stats.count));
        let [working_followups, failing_followups] = errno
            .sides
            .map(|stats| stats.map_or(0, |stats| stats.later_successes));
        fields.push(line(
            "errno-counts",
            format!("{} · Working {working} · Failing {failing}", errno.errno),
        ));
        if working_followups != 0 || failing_followups != 0 {
            fields.push(line(
                "errno-followups",
                format!("With a later matching success · Working {working_followups} · Failing {failing_followups}"),
            ));
        }
        for (side, stats) in errno.sides.iter().enumerate() {
            if stats.is_some() {
                fields.push(KeyedView::new(
                    format!("jump-errno-{side}"),
                    Button::new()
                        .is_enabled(idle)
                        .on_click(ctx.callback(move |_| {
                            event(Action::Jump(tab, side, EvidenceKind::FirstError))
                        }))
                        .content(if side == 0 {
                            "Open first working error"
                        } else {
                            "Open first failing error"
                        }),
                ));
            }
        }
        fields
    }
}
