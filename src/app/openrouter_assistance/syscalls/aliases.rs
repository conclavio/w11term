//! Number only rows used in this conversation. The lookup tables store
//! indices, so neither the review nor these tables own the original strings.
use super::Comparison;
use std::fmt::Write as _;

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
    pub(super) fn identity(&mut self, compare: &Comparison, index: usize) -> String {
        let rows = compare.rows();
        let row = &rows[index];
        let mut fields = String::new();
        if !row.resource.is_empty() {
            let id = number(&mut self.resources, index, |i| {
                rows[i].resource == row.resource
            });
            let _ = write!(fields, " · Resource R{id}");
        }
        if !row.process.is_empty() && row.process.as_ref() != "Executable unavailable" {
            let id = number(&mut self.executables, index, |i| {
                rows[i].process == row.process
            });
            let _ = write!(fields, " · Executable E{id}");
        }
        for (side, label) in ["Working process W", "Failing process F"]
            .into_iter()
            .enumerate()
        {
            if row.pids[side].is_some() {
                let id = number(&mut self.pids[side], index, |i| {
                    rows[i].pids[side] == row.pids[side]
                });
                let _ = write!(fields, " · {label}{id}");
            }
        }
        fields
    }
}
