//! Shared parsing, summaries, comparison and export for saved folded CPU stacks.

mod compare;
pub mod flame_graph;
mod hotspots;
mod profile;
mod review;

pub use compare::{
    CallPathChange, CallPathComparison, Change, Comparison, FilteredComparison, SymbolChange,
    SymbolComparison,
};
pub use hotspots::{Hotspot, HotspotSort, HotspotSummary, SymbolCallPath, SymbolCallPaths};
pub use profile::{Frame, Profile, Search};
pub(crate) use profile::{MAX_DEPTH, MAX_FILE_BYTES, MAX_FRAMES};

pub fn sample_share(samples: u64, total: u64) -> f64 {
    100.0 * samples as f64 / total as f64
}
