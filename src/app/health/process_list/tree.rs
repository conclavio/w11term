use super::Row;
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub index: usize,
    pub depth: usize,
    pub expanded: Option<bool>,
}

#[derive(Default)]
pub(super) struct Tree {
    pub enabled: bool,
    collapsed: BTreeSet<(u32, u64)>,
    pub visible: Vec<Position>,
}

impl Tree {
    pub fn set_expanded(&mut self, id: (u32, u64), expanded: bool) {
        if expanded {
            self.collapsed.remove(&id);
        } else {
            self.collapsed.insert(id);
        }
    }

    pub fn rebuild(&mut self, rows: &[Row], ordered: &[usize], matches: &[usize], filtered: bool) {
        let by_pid: HashMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| (row.pid, index))
            .collect();
        self.collapsed.retain(|&(pid, start)| {
            by_pid
                .get(&pid)
                .is_some_and(|&index| rows[index].started == start)
        });
        let mut parents: Vec<_> = rows
            .iter()
            .map(|row| {
                let parent = *by_pid.get(&row.parent_pid?)?;
                (rows[parent].pid != row.pid && rows[parent].started <= row.started)
                    .then_some(parent)
            })
            .collect();
        break_cycles(&mut parents);

        let mut included = vec![!filtered; rows.len()];
        for &index in matches {
            let mut at = Some(index);
            while let Some(index) = at {
                if std::mem::replace(&mut included[index], true) {
                    break;
                }
                at = parents[index];
            }
        }

        let mut children = vec![Vec::new(); rows.len()];
        let mut stack = Vec::new();
        for &index in ordered.iter().filter(|&&index| included[index]) {
            if let Some(parent) = parents[index] {
                children[parent].push(index);
            } else {
                stack.push((index, 0));
            }
        }
        stack.reverse();
        self.visible.clear();
        while let Some((index, depth)) = stack.pop() {
            let row = &rows[index];
            let expanded = filtered || !self.collapsed.contains(&(row.pid, row.started));
            self.visible.push(Position {
                index,
                depth,
                expanded: (!children[index].is_empty()).then_some(expanded),
            });
            if expanded {
                stack.extend(
                    children[index]
                        .iter()
                        .rev()
                        .map(|&child| (child, depth + 1)),
                );
            }
        }
    }
}

fn break_cycles(parents: &mut [Option<usize>]) {
    #[derive(Clone, Copy)]
    enum Mark {
        Unseen,
        Visiting,
        Done,
    }
    let mut marks = vec![Mark::Unseen; parents.len()];
    let mut chain = Vec::new();
    for start in 0..parents.len() {
        let mut at = Some(start);
        while let Some(index) = at {
            match marks[index] {
                Mark::Done => break,
                Mark::Visiting => {
                    parents[index] = None;
                    break;
                }
                Mark::Unseen => {
                    marks[index] = Mark::Visiting;
                    chain.push(index);
                    at = parents[index];
                }
            }
        }
        for index in chain.drain(..) {
            marks[index] = Mark::Done;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, parent_pid: u32, started: u64) -> Row {
        Row {
            pid,
            parent_pid: Some(parent_pid),
            started,
            name: String::new(),
            folded: String::new(),
            cpu: None,
            resident: 0,
            storage: None,
            major_millifaults_per_second: None,
            state: None,
            threads: None,
            age_seconds: None,
        }
    }

    fn layout(tree: &Tree) -> Vec<(usize, usize, Option<bool>)> {
        tree.visible
            .iter()
            .map(|row| (row.index, row.depth, row.expanded))
            .collect()
    }

    #[test]
    fn sorts_siblings_and_expands_match_paths_without_losing_collapsed_state() {
        let mut rows = [
            row(42, 0, 7),
            row(43, 42, 8),
            row(44, 43, 9),
            row(45, 42, 10),
        ];
        let order = [3, 2, 1, 0];
        let mut tree = Tree::default();
        tree.rebuild(&rows, &order, &order, false);
        assert_eq!(
            layout(&tree),
            [
                (0, 0, Some(true)),
                (3, 1, None),
                (1, 1, Some(true)),
                (2, 2, None)
            ]
        );
        tree.set_expanded((42, 7), false);
        tree.rebuild(&rows, &order, &order, false);
        assert_eq!(layout(&tree), [(0, 0, Some(false))]);
        tree.rebuild(&rows, &order, &[2], true);
        assert_eq!(
            layout(&tree),
            [(0, 0, Some(true)), (1, 1, Some(true)), (2, 2, None)]
        );
        tree.rebuild(&rows, &order, &order, false);
        assert_eq!(layout(&tree), [(0, 0, Some(false))]);
        rows[0].started = 8;
        tree.rebuild(&rows, &order, &order, false);
        assert_eq!(layout(&tree)[0], (0, 0, Some(true)));
        assert_eq!(tree.visible.len(), 4);
    }

    #[test]
    fn keeps_orphans_and_processes_in_a_cycle_visible() {
        let rows = [
            row(1, 2, 10),
            row(2, 1, 10),
            row(3, 99, 5),
            row(4, 1, 5),
            row(5, 5, 1),
        ];
        let order = [0, 1, 2, 3, 4];
        let mut tree = Tree::default();
        tree.rebuild(&rows, &order, &order, false);
        assert_eq!(
            layout(&tree),
            [
                (0, 0, Some(true)),
                (1, 1, None),
                (2, 0, None),
                (3, 0, None),
                (4, 0, None)
            ]
        );
    }
}
