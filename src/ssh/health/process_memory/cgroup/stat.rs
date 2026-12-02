const BYTES: [(&str, &str); 14] = [
    ("anon", "Anonymous memory"),
    ("file", "File cache including shared memory"),
    ("kernel", "Kernel memory"),
    ("shmem", "Shared memory and tmpfs"),
    ("file_dirty", "Dirty file cache"),
    ("file_writeback", "File cache in writeback"),
    ("kernel_stack", "Kernel stacks"),
    ("pagetables", "Page tables"),
    ("sock", "Network buffers"),
    ("slab_reclaimable", "Reclaimable slab"),
    ("slab_unreclaimable", "Unreclaimable slab"),
    ("swapcached", "Swap cache"),
    ("zswap", "Zswap memory used"),
    ("zswapped", "Application memory swapped to zswap"),
];

const EVENTS: [(&str, &str); 6] = [
    ("pgfault", "Page faults"),
    ("pgmajfault", "Major page faults"),
    ("pgscan", "Pages scanned for reclaim"),
    ("pgsteal", "Pages reclaimed"),
    ("workingset_refault_anon", "Anonymous page refaults"),
    ("workingset_refault_file", "File page refaults"),
];

#[derive(Debug, Default)]
pub(super) struct MemoryStat {
    breakdown: [Option<u64>; BYTES.len()],
    reclaim: [Option<u64>; EVENTS.len()],
}

impl MemoryStat {
    pub(super) fn record(&mut self, field: &str, value: &str) {
        // Older kernels can omit fields and newer kernels can add fields.
        let slot = BYTES
            .iter()
            .zip(&mut self.breakdown)
            .chain(EVENTS.iter().zip(&mut self.reclaim))
            .find_map(|((name, _), slot)| (*name == field).then_some(slot));
        if let Some(slot) = slot
            && slot.is_none()
        {
            *slot = value.parse().ok();
        }
    }

    pub(super) fn breakdown(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        super::super::counters(&BYTES, &self.breakdown)
    }

    pub(super) fn reclaim(&self) -> impl Iterator<Item = (&'static str, u64)> + '_ {
        super::super::counters(&EVENTS, &self.reclaim)
    }
}
