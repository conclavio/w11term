use super::*;
use w11term::ssh::health::process_memory::history::History;

impl State {
    pub(in crate::app::health) fn sample_journal(
        &self,
        session: &Session,
        index: usize,
    ) -> Option<(&Arc<()>, Vec<saved_logs::Peak>)> {
        let Self::Ready { loaded, .. } = self else {
            return None;
        };
        let Loaded::History(review) = loaded.as_ref() else {
            return None;
        };
        if !review.baseline.idle() || review.selected != index {
            return None;
        }
        let sample = review.history.buckets().get(index)?.as_ref()?;
        let target = saved_logs::Peak {
            label: "Selected sample",
            source: saved_logs::connection(session, sample.endpoint())?,
            range: saved_logs::range_around(sample.sampled_at)?,
        };
        Some((&review.log_visit, vec![target]))
    }

    pub(super) fn journal_menu(&self) -> &'static str {
        if matches!(self, Self::Ready { loaded, .. } if matches!(loaded.as_ref(), Loaded::Pair(_)))
        {
            "Journal between memory samples…"
        } else {
            "Journal around memory peak…"
        }
    }

    pub(in crate::app::health) fn journal_peaks(
        &self,
        session: &Session,
    ) -> Option<(&Arc<()>, Vec<saved_logs::Peak>)> {
        let Self::Ready { loaded, .. } = self else {
            return None;
        };
        let mut peaks = Vec::new();
        let visit = match loaded.as_ref() {
            Loaded::History(review) if review.baseline.idle() => {
                peaks.extend(choices(
                    session,
                    &review.history,
                    review.peak_times,
                    ["RSS peak", "PSS peak", "Private swap peak"],
                ));
                &review.log_visit
            }
            Loaded::Pair(pair) => {
                // Only a pair drawn from the same recording has a known
                // sample order. Swapping displayed sides does not change it.
                let compare::Source::Samples(original) = &pair.source else {
                    return None;
                };
                let review = &original.review;
                let mut slots = review.comparison_positions()?;
                slots.sort_unstable();
                let [first, last] = slots.map(|index| review.history.buckets()[index].as_ref());
                let first = first?;
                peaks.push(saved_logs::Peak {
                    label: "Compared range",
                    source: saved_logs::connection(session, first.endpoint())?,
                    range: saved_logs::range_between(first.sampled_at, last?.sampled_at)?,
                });
                &review.log_visit
            }
            Loaded::HistoryPair(pair) => {
                let labels = [
                    [
                        "Before RSS peak",
                        "Before PSS peak",
                        "Before private swap peak",
                    ],
                    [
                        "After RSS peak",
                        "After PSS peak",
                        "After private swap peak",
                    ],
                ];
                for ((history, times), labels) in pair
                    .comparison
                    .histories()
                    .into_iter()
                    .zip(pair.comparison.peak_sample_times())
                    .zip(labels)
                {
                    peaks.extend(choices(session, history, times, labels));
                }
                &pair.log_visit
            }
            _ => return None,
        };
        Some((visit, peaks))
    }

    pub(in crate::app::health) fn renew_log_visit(&mut self) {
        if let Self::Ready { loaded, .. } = self {
            match loaded.as_mut() {
                Loaded::History(review) => review.log_visit = Arc::new(()),
                Loaded::HistoryPair(pair) => pair.log_visit = Arc::new(()),
                Loaded::Pair(pair) => {
                    if let compare::Source::Samples(original) = &mut pair.source {
                        original.review.log_visit = Arc::new(());
                    }
                }
                _ => {}
            }
        }
    }
}

fn choices(
    session: &Session,
    history: &History,
    times: [Option<DateTime<FixedOffset>>; 3],
    labels: [&'static str; 3],
) -> impl Iterator<Item = saved_logs::Peak> {
    let source = saved_logs::connection(session, history.first_reading().endpoint());
    times
        .into_iter()
        .zip(labels)
        .filter_map(move |(time, label)| {
            Some(saved_logs::Peak {
                label,
                source: source?,
                range: saved_logs::range_around(time?)?,
            })
        })
}
