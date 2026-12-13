use super::{
    super::{Budget, Endpoint, Sort, archive::source_name},
    ObservedPeak, Recording, RecordingArchive, RecordingComparisonOptions, RecordingMatchKind,
};
use crate::ssh::health::{
    ContainerId, LogRange,
    log_snapshot::{DockerBudgetVerdict, DockerSampleContext, DockerSampleKind},
};
use anyhow::{Context, Result};
use chrono::DateTime;
use std::path::Path;

pub struct DockerPeakEvidencePlan {
    pub endpoint: Endpoint,
    pub samples: [DockerPeakEvidenceSample; 2],
    pub verdict: DockerBudgetVerdict,
}

pub struct DockerPeakEvidenceSample {
    pub id: ContainerId,
    pub range: LogRange,
    pub sample: DockerSampleContext,
}

impl DockerPeakEvidencePlan {
    /// Read bounded local files and derive the two windows without contacting SSH.
    pub fn open(
        before: &Path,
        after: Option<&Path>,
        ids: [&ContainerId; 2],
        budget: Budget,
    ) -> Result<Self> {
        let (paths, [before, after]) = match after {
            Some(after) => (
                [before.to_owned(), after.to_owned()],
                [
                    Recording::open(before).context("Opening the Before Docker usage recording")?,
                    Recording::open(after).context("Opening the After Docker usage recording")?,
                ],
            ),
            None => {
                let (names, recordings, _) = RecordingArchive::open(before)?.into_parts();
                (names, recordings)
            }
        };

        // Let the usual matcher consider all recorded IDs and name aliases before filtering.
        let replacement = ids[0] != ids[1];
        let comparison = before.compare_peaks(
            &after,
            paths.each_ref().map(|path| path.as_path()),
            RecordingComparisonOptions {
                filter: ids[0].full(),
                sort: budget.metric,
                match_replacements_by_name: replacement,
            },
        )?;
        let index =
            comparison
                .containers
                .iter()
                .position(|row| {
                    matches!(
                        (replacement, row.matched_by),
                        (false, RecordingMatchKind::Id) | (true, RecordingMatchKind::Name)
                    ) && row.before.as_ref().zip(row.after.as_ref()).is_some_and(
                        |(before, after)| [before.id, after.id] == ids.map(ContainerId::full),
                    )
                })
                .context(
                    "The selected full Docker container IDs do not form a matched recording pair",
                )?;

        let report = comparison.check_increases(&[budget])?;
        let metric_index = Sort::OPTIONS
            .iter()
            .position(|(metric, _)| *metric == budget.metric)
            .expect("recordings summarize every Docker usage metric");
        let readings = &report.comparison.containers[index].metrics[metric_index];
        let [before_peak, after_peak] = [&readings.before, &readings.after]
            .map(|reading| reading.as_ref().and_then(|reading| reading.peak.as_ref()));
        let mut samples = [
            DockerPeakEvidenceSample::new(
                &paths[0],
                ids[0],
                before_peak.context("The Before recording has no observed peak for this metric")?,
                budget.metric,
            )?,
            DockerPeakEvidenceSample::new(
                &paths[1],
                ids[1],
                after_peak.context("The After recording has no observed peak for this metric")?,
                budget.metric,
            )?,
        ];
        let result = &report.checks[0].containers[index];
        let verdict = DockerBudgetVerdict {
            maximum: budget.maximum,
            outcome: result.outcome,
            observed_increase: result
                .observed_increase
                .context("The selected Docker peaks cannot be compared")?,
            reason: result.reason,
        };
        DockerSampleContext::attach_peak_verdict(
            samples
                .each_mut()
                .map(|sample| (&sample.id, &mut sample.sample)),
            verdict.clone(),
        )?;
        Ok(Self {
            endpoint: before.endpoint().clone(),
            samples,
            verdict,
        })
    }
}

impl DockerPeakEvidenceSample {
    fn new(path: &Path, id: &ContainerId, peak: &ObservedPeak<'_>, metric: Sort) -> Result<Self> {
        let sampled_at = DateTime::parse_from_rfc3339(peak.sampled_at)
            .context("Invalid observed Docker peak time")?
            .to_utc();
        let range = LogRange::around_sample(sampled_at)
            .context("Docker peak time is outside the supported capture range")?;
        let sample = DockerSampleContext::new(
            &source_name(path)?,
            DockerSampleKind::ObservedPeak,
            peak.offset_seconds,
            sampled_at,
            metric,
            Some(peak.value),
        )?;
        Ok(Self {
            id: id.clone(),
            range,
            sample,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::saved::{
        Outcome,
        docker_usage::{GapReason, PeakRegressionReason, Reading, Row, Scope},
    };
    use chrono::TimeDelta;
    use std::fs::File;

    const CPU_BUDGET: Budget = Budget {
        metric: Sort::Cpu,
        maximum: 3499,
    };

    fn id(digit: char) -> ContainerId {
        ContainerId::parse(digit.to_string().repeat(64)).unwrap()
    }

    fn row(id: &ContainerId, name: &str, cpu: u64) -> Row {
        Row {
            id: id.full().into(),
            name: name.into(),
            usage: Some(Reading {
                cpu_basis_points: Some(cpu),
                memory_used_bytes: None,
                memory_limit_basis_points: None,
                memory_display: String::new(),
                network_display: String::new(),
                block_io_display: String::new(),
                tasks: Some(1),
            }),
        }
    }

    fn recording(
        start: &str,
        port: u16,
        initial: Vec<Row>,
        following: Option<Vec<Row>>,
    ) -> Result<Recording> {
        let started_at = DateTime::parse_from_rfc3339(start)?;
        let mut recording = Recording::new(
            Endpoint {
                host: "docker.example".into(),
                user: "ops".into(),
                port,
            },
            Scope::default(),
            Sort::Cpu,
            started_at,
            5,
        );
        recording.push_capture(started_at, initial);
        if let Some(following) = following {
            recording.push_capture(started_at + TimeDelta::seconds(11), following);
        } else {
            recording.push_gap(GapReason::CaptureFailed);
        }
        Ok(recording)
    }

    #[test]
    fn plans_exact_peak_windows_and_ignores_saved_archive_view() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let [before_path, after_path] =
            ["base.json", "candidate.json"].map(|name| directory.path().join(name));
        let [before_id, after_id] = [id('a'), id('b')];
        let before = recording(
            "2026-01-01T01:30:00.456-08:00",
            22,
            vec![row(&before_id, "web", 500)],
            Some(vec![row(&before_id, "web", 2500)]),
        )?;
        let after = recording(
            "2026-07-01T01:30:00.789-07:00",
            22,
            vec![row(&after_id, "web", 6000)],
            None,
        )?;
        before.write(File::create(&before_path)?)?;
        after.write(File::create(&after_path)?)?;
        let ids = [&before_id, &after_id];
        let loose = DockerPeakEvidencePlan::open(&before_path, Some(&after_path), ids, CPU_BUDGET)?;
        assert_eq!(loose.endpoint.host, "docker.example");
        assert_eq!(loose.endpoint.user, "ops");
        assert_eq!(loose.endpoint.port, 22);
        assert_eq!(loose.verdict.outcome, Outcome::Exceeded);
        assert_eq!(loose.verdict.observed_increase, 3500);
        for (side, (offset, time, value, name)) in [
            (5, "2026-01-01T09:30:11.456Z", 2500, "base.json"),
            (0, "2026-07-01T08:30:00.789Z", 6000, "candidate.json"),
        ]
        .into_iter()
        .enumerate()
        {
            let sampled_at = DateTime::parse_from_rfc3339(time)?.to_utc();
            let sample = &loose.samples[side];
            assert_eq!(&sample.id, ids[side]);
            assert_eq!(sample.sample.offset_seconds, offset);
            assert_eq!(sample.sample.sampled_at, sampled_at);
            assert_eq!(sample.sample.value, Some(value));
            assert_eq!(sample.sample.recording_name, name);
            assert_eq!(sample.range, LogRange::around_sample(sampled_at).unwrap());
        }

        let archive = directory.path().join("recordings.json");
        before.write_comparison_archive(
            &after,
            [&before_path, &after_path],
            RecordingComparisonOptions {
                filter: "hidden by the archived filter",
                sort: Sort::Memory,
                match_replacements_by_name: false,
            },
            File::create(&archive)?,
        )?;
        let packed = DockerPeakEvidencePlan::open(&archive, None, ids, CPU_BUDGET)?;
        assert_eq!(packed.verdict, loose.verdict);
        for (from_archive, from_file) in packed.samples.iter().zip(&loose.samples) {
            assert_eq!(from_archive.id, from_file.id);
            assert_eq!(from_archive.range, from_file.range);
            assert_eq!(from_archive.sample, from_file.sample);
        }

        let inclusive = Budget {
            maximum: 3500,
            ..CPU_BUDGET
        };
        let partial = DockerPeakEvidencePlan::open(&archive, None, ids, inclusive)?;
        assert_eq!(partial.verdict.outcome, Outcome::Inconclusive);
        assert_eq!(
            partial.verdict.reason,
            Some(PeakRegressionReason::IncompleteAfter)
        );
        let missing = Budget {
            metric: Sort::Memory,
            ..CPU_BUDGET
        };
        assert!(DockerPeakEvidencePlan::open(&archive, None, ids, missing).is_err());
        assert!(
            DockerPeakEvidencePlan::open(&archive, None, [ids[1], ids[0]], CPU_BUDGET).is_err()
        );
        Ok(())
    }

    #[test]
    fn rejects_ambiguous_replacements_crossed_ids_and_other_endpoints() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let [before_path, after_path] =
            ["before.json", "after.json"].map(|name| directory.path().join(name));
        let [before_id, after_id, historical_alias] = [id('a'), id('b'), id('c')];
        let start = "2026-01-01T00:00:00Z";
        let before = recording(
            start,
            22,
            vec![
                row(&before_id, "web-primary", 500),
                row(&historical_alias, "web", 100),
            ],
            Some(vec![
                row(&before_id, "web", 2500),
                row(&historical_alias, "other", 100),
            ]),
        )?;
        before.write(File::create(&before_path)?)?;
        let after = recording(
            start,
            22,
            vec![
                row(&after_id, "web", 6000),
                row(&historical_alias, "other", 100),
            ],
            None,
        )?;
        after.write(File::create(&after_path)?)?;

        assert!(
            DockerPeakEvidencePlan::open(
                &before_path,
                Some(&after_path),
                [&before_id, &after_id],
                CPU_BUDGET
            )
            .is_err()
        );
        assert!(
            DockerPeakEvidencePlan::open(
                &before_path,
                Some(&after_path),
                [&before_id, &historical_alias],
                CPU_BUDGET
            )
            .is_err()
        );
        let exact = DockerPeakEvidencePlan::open(
            &before_path,
            Some(&after_path),
            [&historical_alias, &historical_alias],
            CPU_BUDGET,
        )?;
        assert_eq!(exact.samples[0].id, exact.samples[1].id);

        let other_port = recording(
            start,
            2222,
            vec![row(&historical_alias, "other", 100)],
            None,
        )?;
        other_port.write(File::create(&after_path)?)?;
        let error = DockerPeakEvidencePlan::open(
            &before_path,
            Some(&after_path),
            [&historical_alias, &historical_alias],
            CPU_BUDGET,
        )
        .err()
        .context("Expected a different endpoint to be rejected")?;
        assert!(error.to_string().contains("same SSH endpoint"));
        Ok(())
    }
}
