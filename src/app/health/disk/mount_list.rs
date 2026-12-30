use super::*;
use std::cmp::Reverse;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Path,
    Space,
    Inodes,
    Available,
    FreeInodes,
}

impl Order {
    const CHOICES: [Self; 5] = [
        Self::Path,
        Self::Space,
        Self::Inodes,
        Self::Available,
        Self::FreeInodes,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Path => "Path",
            Self::Space => "Disk used",
            Self::Inodes => "Inodes used",
            Self::Available => "Least free space",
            Self::FreeInodes => "Fewest free inodes",
        }
    }
}

pub enum Edit {
    Filter(String),
    Sort(Order),
}

#[derive(Clone, Default)]
struct Query {
    filter: String,
    order: Order,
}

impl Query {
    fn select<'a>(&self, mounts: impl Iterator<Item = &'a Mount>) -> Vec<&'a Mount> {
        let text = self.filter.to_lowercase();
        let terms: Vec<_> = text.split_whitespace().collect();
        let mut items: Vec<_> = mounts
            .filter(|mount| {
                if terms.is_empty() {
                    return true;
                }
                let device = mount
                    .device_number
                    .map_or_else(String::new, |(major, minor)| format!("{major}:{minor}"));
                let fields = format!(
                    "{} {} {device}",
                    path_label(&mount.path.display()),
                    mount.filesystem
                )
                .to_lowercase();
                terms.iter().all(|term| fields.contains(term))
            })
            .collect();
        // Input is already ordered by raw path and ID. Stable sorting leaves
        // ties in that order and keeps missing measurements at the bottom.
        match self.order {
            Order::Path => {}
            Order::Space => items.sort_by_key(|m| Reverse(m.watch_percent(DiskUnit::Space))),
            Order::Inodes => items.sort_by_key(|m| Reverse(m.watch_percent(DiskUnit::Inodes))),
            Order::Available => items.sort_by_key(|m| {
                let free = m.space.map(|space| space.available);
                (free.is_none(), free)
            }),
            Order::FreeInodes => items.sort_by_key(|m| {
                let free = m.inodes.map(|counts| counts.free());
                (free.is_none(), free)
            }),
        }
        items
    }
}

pub(in crate::app::health) struct List {
    connection: Connection,
    device: Option<(u32, u32)>,
    query: Query,
    ids: Arc<[u32]>,
    source: VirtualSource,
}

impl List {
    pub(super) fn new<'a>(
        mounts: impl Iterator<Item = &'a Mount>,
        previous: Option<&Self>,
        connection: Connection,
        device: Option<(u32, u32)>,
        sender: LocalSender<Message>,
    ) -> Self {
        let query = previous.map_or_else(Query::default, |list| list.query.clone());
        let items = query.select(mounts);
        let ids = items.iter().map(|mount| mount.id).collect::<Arc<[u32]>>();
        let revision = previous.map_or(0, |old| {
            old.source
                .key_revision()
                .wrapping_add(u64::from(ids != old.ids))
        });
        let source = mount_rows(
            items.into_iter(),
            revision,
            ids.clone(),
            connection,
            device,
            sender,
        );
        Self {
            connection,
            device,
            query,
            ids,
            source,
        }
    }

    pub(super) fn contains(&self, id: u32) -> bool {
        self.ids.contains(&id)
    }

    pub(super) fn edit(&mut self, edit: Edit, snapshot: &Snapshot, sender: LocalSender<Message>) {
        match edit {
            Edit::Filter(filter) if filter != self.query.filter => {
                self.query.filter = filter.chars().take(256).collect()
            }
            Edit::Sort(order) if order != self.query.order => self.query.order = order,
            _ => return,
        }
        let device = self.device;
        let mounts = snapshot
            .mounts
            .iter()
            .filter(|m| device.is_none() || device == m.device_number);
        *self = Self::new(mounts, Some(self), self.connection, device, sender);
    }

    pub(in crate::app::health) fn view(&self, ctx: &ViewContext<TerminalApp>) -> View {
        let connection = self.connection;
        let device = self.device;
        let edit = move |edit| {
            message(Action::List {
                pane: connection.pane,
                generation: connection.generation,
                device,
                edit,
            })
        };
        let selected = Order::CHOICES
            .iter()
            .position(|&order| order == self.query.order);
        let filter = TextBox::new()
            .automation_name("Filter mountpoints")
            .automation_id(crate::input::HEALTH_INVENTORY_FILTER_TAG)
            .placeholder_text("Path, type or device")
            .text(&self.query.filter)
            .on_text_changed(ctx.callback(move |text| edit(Edit::Filter(text))));
        let sort = ComboBox::new()
            .grid_column(1)
            .automation_name("Sort mountpoints")
            .items_source(Order::CHOICES.map(Order::label))
            .selected_index(selected)
            .on_selection_changed(ctx.callback(move |choice: Option<usize>| {
                choice
                    .filter(|index| Some(*index) != selected)
                    .and_then(|index| Order::CHOICES.get(index))
                    .map_or(Message::ControlIdle, |&order| edit(Edit::Sort(order)))
            }));
        let body: View = if self.ids.is_empty() {
            caption("No matching mountpoints").into()
        } else {
            ItemsRepeater::new()
                .virtual_source(self.source.clone())
                .into()
        };
        StackPanel::new().spacing(5.).children((
            Grid::new()
                .columns([GridLength::STAR, GridLength::Auto])
                .column_spacing(4.)
                .children((filter, sort)),
            body,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::{Inodes, Space};

    fn sample(id: u32, path: &str, usage: Option<(u64, u64, u64, u64)>) -> Mount {
        Mount {
            id,
            path: RemotePath::from_utf8(path).unwrap(),
            filesystem: if usage.is_some() { "xfs" } else { "nfs4" }.into(),
            device_number: usage.map(|_| (259, id)),
            space: usage.map(|(used, available, _, _)| Space {
                total: used + available,
                used,
                available,
            }),
            inodes: usage.and_then(|(_, _, total, free)| Inodes::new(total, free)),
        }
    }

    #[test]
    fn match_all_terms_across_mount_fields_and_keep_unmeasured_rows_searchable() {
        let mounts = [
            sample(7, "/data archive", Some((1, 2, 3, 2))),
            sample(12, "/net", None),
        ];
        for (filter, expected) in [
            ("xFs    259:7 ARCHIVE", vec![7]),
            ("/DATA arc", vec![7]),
            ("259:7 nfs", vec![]),
            ("NFS4", vec![12]),
            ("  ", vec![7, 12]),
        ] {
            let query = Query {
                filter: filter.into(),
                order: Order::Path,
            };
            assert_eq!(
                query
                    .select(mounts.iter())
                    .iter()
                    .map(|m| m.id)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[test]
    fn usage_and_free_space_have_distinct_rankings_and_unknowns_always_sort_last() {
        let mounts = [
            sample(1, "/a", None),
            sample(2, "/b", Some((9000, 1000, 100, 4))),
            sample(3, "/c", Some((600, 400, 1000, 10))),
            sample(4, "/d", Some((600, 400, 1000, 10))),
        ];
        for (order, expected) in [
            (Order::Path, [1, 2, 3, 4]),
            (Order::Space, [2, 3, 4, 1]),
            (Order::Inodes, [3, 4, 2, 1]),
            (Order::Available, [3, 4, 2, 1]),
            (Order::FreeInodes, [2, 3, 4, 1]),
        ] {
            let query = Query {
                filter: String::new(),
                order,
            };
            assert_eq!(
                query
                    .select(mounts.iter())
                    .iter()
                    .map(|m| m.id)
                    .collect::<Vec<_>>(),
                expected
            );
        }
    }
}
