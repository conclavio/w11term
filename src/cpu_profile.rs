//! Shared parsing, summaries, comparison and export for saved folded CPU stacks.

mod compare;
pub mod flame_graph;
mod hotspots;
mod profile;

pub use compare::{
    CallPathChange, CallPathComparison, Change, Comparison, FilteredComparison, SymbolChange,
    SymbolComparison,
};
pub use hotspots::{Hotspot, HotspotSort, HotspotSummary, SymbolCallPath, SymbolCallPaths};
pub(crate) use profile::MAX_FILE_BYTES;
pub use profile::{Frame, Profile, Search};

pub fn sample_share(samples: u64, total: u64) -> f64 {
    100.0 * samples as f64 / total as f64
}
