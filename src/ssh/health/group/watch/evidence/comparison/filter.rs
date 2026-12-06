use super::{ArchiveSide, Comparison, Host, VerdictChange};
use std::{cmp::Reverse, str::FromStr};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HostEvidenceFilter {
    #[default]
    All,
    AnyBreach,
    AfterOnly,
    BeforeOnly,
    BothBreached,
    NoBreach,
    Regressed,
    Recovered,
    EitherGap,
    AfterGap,
    BeforeGap,
}

impl HostEvidenceFilter {
    pub const OPTIONS: [Self; 11] = [
        Self::All,
        Self::AnyBreach,
        Self::AfterOnly,
        Self::BeforeOnly,
        Self::BothBreached,
        Self::NoBreach,
        Self::Regressed,
        Self::Recovered,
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
            Self::Regressed => "Regressed",
            Self::Recovered => "Recovered",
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
            Self::Regressed => "regressed",
            Self::Recovered => "recovered",
            Self::EitherGap => "either-gap",
            Self::AfterGap => "after-gap",
            Self::BeforeGap => "before-gap",
        }
    }

    fn includes(
        self,
        [before, after]: [bool; 2],
        [before_gap, after_gap]: [bool; 2],
        change: VerdictChange,
    ) -> bool {
        match self {
            Self::All => true,
            Self::AnyBreach => before || after,
            Self::AfterOnly => !before && after,
            Self::BeforeOnly => before && !after,
            Self::BothBreached => before && after,
            Self::NoBreach => !before && !after,
            Self::Regressed => change == VerdictChange::Regressed,
            Self::Recovered => change == VerdictChange::Recovered,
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
            host.verdicts.change,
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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum HostSort {
    #[default]
    SshAddress,
    HostName,
    AfterBreaches,
    AfterGaps,
}

impl HostSort {
    pub const OPTIONS: [Self; 4] = [
        Self::SshAddress,
        Self::HostName,
        Self::AfterBreaches,
        Self::AfterGaps,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::SshAddress => "SSH address",
            Self::HostName => "Host name",
            Self::AfterBreaches => "Most After breaches",
            Self::AfterGaps => "Most After gaps",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SshAddress => "ssh-address",
            Self::HostName => "host-name",
            Self::AfterBreaches => "after-breaches",
            Self::AfterGaps => "after-gaps",
        }
    }
}

impl FromStr for HostSort {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::OPTIONS
            .into_iter()
            .find(|sort| sort.as_str() == value)
            .ok_or_else(|| anyhow::anyhow!("Unknown watch host sort '{value}'"))
    }
}

impl Comparison {
    pub fn selected_host_indices(
        &self,
        query: &str,
        filter: HostEvidenceFilter,
        sort: HostSort,
    ) -> Vec<usize> {
        let mut rows: Vec<_> = self.matching_host_indices(query, filter).collect();
        match sort {
            HostSort::SshAddress => {}
            HostSort::HostName => {
                rows.sort_by_cached_key(|&index| self.hosts()[index].name().to_lowercase());
            }
            HostSort::AfterBreaches => {
                rows.sort_by_key(|&index| Reverse(self.hosts()[index].after.exceeded));
            }
            HostSort::AfterGaps => {
                rows.sort_by_key(|&index| {
                    let after = &self.hosts()[index].after;
                    Reverse(after.inconclusive + after.absent)
                });
            }
        }
        rows
    }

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
    use super::VerdictChange;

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
                .filter(|filter| {
                    filter.includes(observed, [false, false], VerdictChange::Unchanged)
                })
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
                .filter(|filter| filter.includes([true, true], gaps, VerdictChange::Unchanged))
                .collect();
            assert_eq!(filters.as_slice(), expected, "{gaps:?}");
        }
    }
}
