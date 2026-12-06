use super::{ArchiveSide, Comparison, Host};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HostEvidenceFilter {
    #[default]
    All,
    AnyBreach,
    AfterOnly,
    BeforeOnly,
    BothBreached,
    NoBreach,
    EitherGap,
    AfterGap,
    BeforeGap,
}

impl HostEvidenceFilter {
    pub const OPTIONS: [Self; 9] = [
        Self::All,
        Self::AnyBreach,
        Self::AfterOnly,
        Self::BeforeOnly,
        Self::BothBreached,
        Self::NoBreach,
        Self::EitherGap,
        Self::AfterGap,
        Self::BeforeGap,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All hosts",
            Self::AnyBreach => "Any observed breach",
            Self::AfterOnly => "Breaches in After only",
            Self::BeforeOnly => "Breaches in Before only",
            Self::BothBreached => "Breaches in both watches",
            Self::NoBreach => "No observed breach",
            Self::EitherGap => "Gaps in either watch",
            Self::AfterGap => "Gaps in After",
            Self::BeforeGap => "Gaps in Before",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::AnyBreach => "any-breach",
            Self::AfterOnly => "after-only",
            Self::BeforeOnly => "before-only",
            Self::BothBreached => "both-breached",
            Self::NoBreach => "no-breach",
            Self::EitherGap => "either-gap",
            Self::AfterGap => "after-gap",
            Self::BeforeGap => "before-gap",
        }
    }

    fn includes(self, [before, after]: [bool; 2], [before_gap, after_gap]: [bool; 2]) -> bool {
        match self {
            Self::All => true,
            Self::AnyBreach => before || after,
            Self::AfterOnly => !before && after,
            Self::BeforeOnly => before && !after,
            Self::BothBreached => before && after,
            Self::NoBreach => !before && !after,
            Self::EitherGap => before_gap || after_gap,
            Self::AfterGap => after_gap,
            Self::BeforeGap => before_gap,
        }
    }

    fn matches(self, host: &Host) -> bool {
        let sides = [ArchiveSide::Before, ArchiveSide::After];
        self.includes(
            sides.map(|side| host.breach_location(side).is_some()),
            sides.map(|side| host.has_outcome_gap(side)),
        )
    }
}

impl FromStr for HostEvidenceFilter {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::OPTIONS
            .into_iter()
            .find(|option| option.as_str() == value)
            .ok_or_else(|| anyhow::anyhow!("Unknown host evidence filter '{value}'"))
    }
}

impl Comparison {
    pub fn matching_host_indices<'a>(
        &'a self,
        query: &str,
        filter: HostEvidenceFilter,
    ) -> impl Iterator<Item = usize> + use<'a> {
        let query = query.trim().to_lowercase();
        self.hosts()
            .iter()
            .enumerate()
            .filter_map(move |(index, host)| {
                (filter.matches(host) && matches_query(&query, host)).then_some(index)
            })
    }
}

fn matches_query(query: &str, host: &Host) -> bool {
    if query.is_empty() {
        return true;
    }
    let name = host.name().to_lowercase();
    let endpoint = host.endpoint().to_lowercase();
    query
        .split_whitespace()
        .all(|term| name.contains(term) || endpoint.contains(term))
}

#[cfg(test)]
mod tests {
    use super::HostEvidenceFilter::{
        self, AfterGap, AfterOnly, All, AnyBreach, BeforeGap, BeforeOnly, BothBreached, EitherGap,
        NoBreach,
    };

    #[test]
    fn breach_filters_partition_the_two_sides_by_observed_results() {
        for (observed, expected) in [
            ([false, false], &[All, NoBreach][..]),
            ([true, false], &[All, AnyBreach, BeforeOnly][..]),
            ([false, true], &[All, AnyBreach, AfterOnly][..]),
            ([true, true], &[All, AnyBreach, BothBreached][..]),
        ] {
            let filters: Vec<_> = HostEvidenceFilter::OPTIONS
                .into_iter()
                .filter(|filter| filter.includes(observed, [false, false]))
                .collect();
            assert_eq!(filters.as_slice(), expected, "{observed:?}");
        }
    }

    #[test]
    fn gap_filters_follow_coverage_even_when_both_sides_breached() {
        for (gaps, expected) in [
            ([false, false], &[][..]),
            ([false, true], &[EitherGap, AfterGap][..]),
            ([true, false], &[EitherGap, BeforeGap][..]),
            ([true, true], &[EitherGap, AfterGap, BeforeGap][..]),
        ] {
            let filters: Vec<_> = [EitherGap, AfterGap, BeforeGap]
                .into_iter()
                .filter(|filter| filter.includes([true, true], gaps))
                .collect();
            assert_eq!(filters.as_slice(), expected, "{gaps:?}");
        }
    }
}
