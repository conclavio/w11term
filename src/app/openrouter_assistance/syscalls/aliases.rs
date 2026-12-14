//! Number only rows used in this conversation. The lookup tables store
//! indices, so neither the review nor these tables own the original strings.
use super::*;
use w11term::syscall_trace::ComparisonRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Label {
    Resource(usize),
    Executable(usize),
    Working(usize),
    Failing(usize),
}

impl Label {
    pub(super) fn field(self) -> String {
        match self {
            Self::Resource(id) => format!("Resource R{id}"),
            Self::Executable(id) => format!("Executable E{id}"),
            Self::Working(id) => format!("Working process W{id}"),
            Self::Failing(id) => format!("Failing process F{id}"),
        }
    }

    fn local(self, row: &ComparisonRow) -> Option<String> {
        let value = match self {
            Self::Resource(_) => approval_text_preview(&row.resource, 240),
            Self::Executable(_) => approval_text_preview(&row.process, 240),
            Self::Working(_) => format!("PID {}", row.pids[0]?),
            Self::Failing(_) => format!("PID {}", row.pids[1]?),
        };
        Some(format!("{} · {value}", self.field()))
    }
}

#[derive(Default, Clone)]
pub(super) struct Aliases {
    resources: Vec<usize>,
    executables: Vec<usize>,
    pids: [Vec<usize>; 2],
}

fn number(ids: &mut Vec<usize>, index: usize, same: impl Fn(usize) -> bool) -> usize {
    if let Some(found) = ids.iter().position(|&i| same(i)) {
        return found + 1;
    }
    ids.push(index);
    ids.len()
}

impl Aliases {
    pub(super) fn labels(&mut self, compare: &Comparison, index: usize) -> Vec<Label> {
        let rows = compare.rows();
        let row = &rows[index];
        let mut fields = Vec::new();
        if !row.resource.is_empty() {
            let id = number(&mut self.resources, index, |i| {
                rows[i].resource == row.resource
            });
            fields.push(Label::Resource(id));
        }
        if !row.process.is_empty() && row.process.as_ref() != "Executable unavailable" {
            let id = number(&mut self.executables, index, |i| {
                rows[i].process == row.process
            });
            fields.push(Label::Executable(id));
        }
        for (side, label) in [Label::Working, Label::Failing].into_iter().enumerate() {
            if row.pids[side].is_some() {
                let id = number(&mut self.pids[side], index, |i| {
                    rows[i].pids[side] == row.pids[side]
                });
                fields.push(label(id));
            }
        }
        fields
    }
}

impl PageState {
    pub(in crate::app::openrouter_assistance) fn syscall_alias_fields(
        &self,
        id: TabId,
        app: &TerminalApp,
        ctx: &ViewContext<TerminalApp>,
        fields: &mut Vec<KeyedView>,
    ) {
        if self.task != Some(Task::SyscallComparison)
            || !self.conversation_visible()
            || self.turns.is_empty()
        {
            return;
        }
        let (Some(tab), Some(source)) = (self.source_tab, self.reviewed_syscalls()) else {
            return;
        };
        // Only use labels assigned locally, retained by the reviewed heading
        // and still visible in the same comparison. Never parse model text.
        let mut visible = BTreeMap::new();
        for &(index, label) in &source.labels {
            if !visible.contains_key(&label)
                && source.links.iter().any(|(reference, &sample)| {
                    reference.change == index + 1
                        && app
                            .reviewed_syscall_page(tab, &source.comparison, index, sample)
                            .is_some()
                })
            {
                visible.insert(label, index);
            }
        }
        if visible.is_empty() {
            return;
        }
        let mut lines = Vec::new();
        if self.expanded.contains(&Section::SyscallAliases)
            && let Some(comparison) = source.comparison.upgrade()
        {
            for (label, index) in visible {
                if let Some(text) = comparison
                    .rows()
                    .get(index)
                    .and_then(|row| label.local(row))
                {
                    lines.push(KeyedView::new(
                        lines.len(),
                        TextBlock::new()
                            .text(text)
                            .text_wrapping(TextWrapping::Wrap),
                    ));
                }
            }
        }
        fields.push(KeyedView::new(
            "syscall-aliases",
            self.expander(id, Section::SyscallAliases, ctx)
                .automation_name("Local alias key")
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text("Local alias key · Reveal names and PIDs")),
                    SlotView::new(ExpanderSlot::Content, StackPanel::new().spacing(4.).children((
                        TextBlock::new().text("Only on this PC · Reviewed changes visible in the original comparison").text_wrapping(TextWrapping::Wrap),
                        StackPanel::new().keyed_children(lines),
                    ))),
                ]),
        ));
    }
}
