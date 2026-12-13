use super::{DockerSampleContext, DockerSampleKind, Header, write_sample_time};
use crate::{
    sftp::digest_hex,
    ssh::health::{
        ContainerId,
        saved::{
            Outcome,
            docker_usage::{PeakRegressionReason, Sort},
        },
    },
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DockerBudgetVerdict {
    pub maximum: u64,
    pub outcome: Outcome,
    pub observed_increase: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<PeakRegressionReason>,
}

impl DockerBudgetVerdict {
    fn validate(&self) -> Result<()> {
        use PeakRegressionReason::{
            DifferentCaptureScopes, DifferentSamplingSchedules, IncompleteAfter, IncompleteBefore,
        };
        let exceeded = self.observed_increase > self.maximum;
        let valid = match (self.outcome, self.reason) {
            (Outcome::Passed, None) => !exceeded,
            (Outcome::Exceeded, None) => exceeded,
            (Outcome::Inconclusive, Some(IncompleteAfter)) => !exceeded,
            (
                Outcome::Inconclusive,
                Some(DifferentCaptureScopes | DifferentSamplingSchedules | IncompleteBefore),
            ) => true,
            _ => false,
        };
        ensure!(valid, "Invalid recorded Docker peak verdict");
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum OriginalSide {
    Before,
    After,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SampleVerdict {
    original_side: OriginalSide,
    binding_sha256: String,
    verdict: DockerBudgetVerdict,
}

impl SampleVerdict {
    pub(super) fn validate_sample(&self, kind: DockerSampleKind) -> Result<()> {
        ensure!(
            kind == DockerSampleKind::ObservedPeak,
            "A recorded Docker verdict requires an observed peak"
        );
        ensure!(
            self.binding_sha256.len() == 64
                && self
                    .binding_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Invalid recorded Docker verdict binding"
        );
        self.verdict.validate()
    }
}

pub struct RecordedDockerVerdict<'a> {
    pub metric: Sort,
    pub verdict: &'a DockerBudgetVerdict,
    /// Original regression Before side, regardless of the current capture order.
    pub original_before: usize,
}

impl DockerSampleContext {
    /// Attach one recorded verdict to its exact Before and After peak samples.
    pub fn attach_peak_verdict(
        [(before_id, before), (after_id, after)]: [(&ContainerId, &mut Self); 2],
        verdict: DockerBudgetVerdict,
    ) -> Result<()> {
        ensure!(
            before.recorded_verdict.is_none() && after.recorded_verdict.is_none(),
            "The Docker peak samples already have recorded verdict metadata"
        );
        before.window()?;
        after.window()?;
        let binding_sha256 = binding(
            [(before_id.full(), before), (after_id.full(), after)],
            &verdict,
        )?;
        before.recorded_verdict = Some(SampleVerdict {
            original_side: OriginalSide::Before,
            binding_sha256: binding_sha256.clone(),
            verdict: verdict.clone(),
        });
        after.recorded_verdict = Some(SampleVerdict {
            original_side: OriginalSide::After,
            binding_sha256,
            verdict,
        });
        Ok(())
    }
}

pub(super) fn recorded_verdict(headers: [&Header; 2]) -> Option<RecordedDockerVerdict<'_>> {
    let [first, second] = headers;
    if first.endpoint.is_empty()
        || first.endpoint != second.endpoint
        || first.is_docker_events() != second.is_docker_events()
    {
        return None;
    }
    let (first_id, first_sample, first_recorded) = sample_identity(first)?;
    let (second_id, second_sample, second_recorded) = sample_identity(second)?;
    if first_recorded.binding_sha256 != second_recorded.binding_sha256
        || first_recorded.verdict != second_recorded.verdict
    {
        return None;
    }
    let (original_before, ordered) =
        match (first_recorded.original_side, second_recorded.original_side) {
            (OriginalSide::Before, OriginalSide::After) => {
                (0, [(first_id, first_sample), (second_id, second_sample)])
            }
            (OriginalSide::After, OriginalSide::Before) => {
                (1, [(second_id, second_sample), (first_id, first_sample)])
            }
            _ => return None,
        };
    let verdict = &first_recorded.verdict;
    let bound = binding(ordered, verdict).ok()?;
    (bound == first_recorded.binding_sha256).then_some(RecordedDockerVerdict {
        metric: first_sample.metric,
        verdict,
        original_before,
    })
}

fn sample_identity(header: &Header) -> Option<(&str, &DockerSampleContext, &SampleVerdict)> {
    let id = header.container_id.as_deref()?;
    let sample = header.docker_sample.as_ref()?;
    sample
        .validate_header(&header.source, Some(id), header.scope)
        .ok()?;
    Some((id, sample, sample.recorded_verdict.as_ref()?))
}

// The hash only ties the recorded claim to the two sample identities. It does not
// establish coverage of the original recordings or authenticate the captured bytes.
fn binding(
    [before, after]: [(&str, &DockerSampleContext); 2],
    verdict: &DockerBudgetVerdict,
) -> Result<String> {
    let [before_sample, after_sample] = [before, after].map(|(_, sample)| sample);
    ensure!(
        before_sample.kind == DockerSampleKind::ObservedPeak
            && after_sample.kind == DockerSampleKind::ObservedPeak
            && before_sample.metric == after_sample.metric,
        "A recorded Docker verdict requires two observed peaks of the same metric"
    );
    let before_value = before_sample
        .value
        .context("Before peak value is missing")?;
    let after_value = after_sample.value.context("After peak value is missing")?;
    ensure!(
        after_value.saturating_sub(before_value) == verdict.observed_increase,
        "Recorded Docker increase does not match the observed peaks"
    );
    verdict.validate()?;
    // The ordered fields of this versioned representation exclude the nested verdict.
    #[derive(Serialize)]
    struct BoundSample<'a> {
        id: &'a str,
        recording_name: &'a str,
        kind: DockerSampleKind,
        offset_seconds: u64,
        #[serde(serialize_with = "write_sample_time")]
        sampled_at: DateTime<Utc>,
        metric: Sort,
        value: Option<u64>,
    }
    let samples = [before, after].map(|(id, sample)| BoundSample {
        id,
        recording_name: &sample.recording_name,
        kind: sample.kind,
        offset_seconds: sample.offset_seconds,
        sampled_at: sample.sampled_at,
        metric: sample.metric,
        value: sample.value,
    });
    let mut digest = Sha256::new_with_prefix(b"w11term-docker-peak-verdict-v1\0");
    digest.update(serde_json::to_vec(&(samples, verdict))?);
    Ok(digest_hex(digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::TransferCancel;
    use crate::ssh::health::{
        JournalSeverity, LogRange,
        log_snapshot::{
            Clock, DOCKER_EVENTS_SOURCE_PREFIX, MAGIC, Scope, archive,
            comparison::{Comparison, JsonRows},
        },
    };
    use std::{fs::File, io::Write};

    fn exceeded() -> DockerBudgetVerdict {
        DockerBudgetVerdict {
            maximum: 3499,
            outcome: Outcome::Exceeded,
            observed_increase: 3500,
            reason: None,
        }
    }

    fn peaks() -> Result<[(ContainerId, DockerSampleContext); 2]> {
        let make_peak = |id: char, name, time, offset, value| {
            let id = ContainerId::parse(id.to_string().repeat(64))?;
            let time = DateTime::parse_from_rfc3339(time)?.to_utc();
            let sample = DockerSampleContext::new(
                name,
                DockerSampleKind::ObservedPeak,
                offset,
                time,
                Sort::Cpu,
                Some(value),
            )?;
            Ok::<_, anyhow::Error>((id, sample))
        };
        Ok([
            make_peak('a', "before.json", "2026-07-01T12:21:00.125-07:00", 5, 2500)?,
            make_peak(
                'b',
                "after.json",
                "2026-11-01T01:30:05.240889001-08:00",
                0,
                6000,
            )?,
        ])
    }

    fn headers(verdict: DockerBudgetVerdict) -> Result<[Header; 2]> {
        let mut peaks = peaks()?;
        DockerSampleContext::attach_peak_verdict(
            peaks.each_mut().map(|(id, sample)| (&*id, sample)),
            verdict,
        )?;
        Ok(peaks.map(|(id, sample)| Header {
            endpoint: "operator@example:22".into(),
            source: format!("{DOCKER_EVENTS_SOURCE_PREFIX}{}", id.full()),
            container_id: Some(id.full().into()),
            severity: JournalSeverity::All,
            boot: None,
            watch_round: None,
            scope: Scope::Range(LogRange::around_sample(sample.sampled_at).unwrap()),
            docker_sample: Some(sample),
            clock: Clock::Original,
            dropped: 0,
            shortened: false,
            body_offset: 0,
        }))
    }

    #[test]
    fn recorded_verdict_rejects_inconsistent_outcomes_and_peak_pairs() -> Result<()> {
        assert!(
            headers(DockerBudgetVerdict {
                outcome: Outcome::Passed,
                ..exceeded()
            })
            .is_err()
        );
        assert!(
            headers(DockerBudgetVerdict {
                observed_increase: 3501,
                ..exceeded()
            })
            .is_err()
        );
        let mut incomplete = DockerBudgetVerdict {
            outcome: Outcome::Inconclusive,
            reason: Some(PeakRegressionReason::IncompleteAfter),
            ..exceeded()
        };
        assert!(headers(incomplete.clone()).is_err());
        incomplete.maximum = 3500;
        let complete = headers(incomplete.clone())?;
        let [before, after] = &complete;
        assert_eq!(
            recorded_verdict([before, after]).unwrap().verdict,
            &incomplete
        );
        assert!(recorded_verdict([before, before]).is_none());

        let [_, different_after] = headers(exceeded())?;
        assert!(recorded_verdict([before, &different_after]).is_none());
        let mut legacy = after.clone();
        legacy.docker_sample.as_mut().unwrap().recorded_verdict = None;
        assert!(recorded_verdict([before, &legacy]).is_none());
        let mut moved = after.clone();
        moved.docker_sample.as_mut().unwrap().offset_seconds += 5;
        assert!(recorded_verdict([before, &moved]).is_none());
        let mut wrong_id = after.clone();
        let id = "c".repeat(64);
        wrong_id.source = format!("{DOCKER_EVENTS_SOURCE_PREFIX}{id}");
        wrong_id.container_id = Some(id);
        assert!(recorded_verdict([before, &wrong_id]).is_none());
        let mut wrong_endpoint = after.clone();
        wrong_endpoint.endpoint = "operator@another.example:22".into();
        assert!(recorded_verdict([before, &wrong_endpoint]).is_none());
        Ok(())
    }

    #[test]
    fn recorded_verdict_survives_archive_reorder_regroup_and_repack() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = ["before.txt", "after.txt"].map(|name| directory.path().join(name));
        for (path, header) in paths.iter().zip(headers(exceeded())?) {
            let mut file = File::create(path)?;
            writeln!(file, "{MAGIC}")?;
            header.write_metadata(&mut file, header.clock.label())?;
            writeln!(file, "\nrestart")?;
        }
        let cancel = TransferCancel::default();
        let comparison = Comparison::open(paths, &cancel)?;
        assert_eq!(comparison.docker_peak_verdict().unwrap().original_before, 0);
        let path = directory.path().join("swap.w11logs");
        comparison.write_archive(&mut File::create(&path)?, [1, 0])?;
        let swapped = Comparison::open_archive(path.clone(), &cancel)?;
        assert_eq!(swapped.docker_peak_verdict().unwrap().original_before, 1);
        let regrouped = swapped.regroup(Some("restart".into()), &cancel)?;
        let shown = regrouped.docker_peak_verdict().unwrap();
        assert_eq!(shown.metric, Sort::Cpu);
        assert_eq!(shown.original_before, 1);
        assert_eq!(shown.verdict, &exceeded());

        let mut report = Vec::new();
        regrouped.write_json(&mut report, false, JsonRows::All)?;
        let report: serde_json::Value = serde_json::from_slice(&report)?;
        let before = &report["metadata"]["before"]["docker_sample"]["recorded_verdict"];
        let after = &report["metadata"]["after"]["docker_sample"]["recorded_verdict"];
        assert_eq!(before["original_side"], "after");
        assert_eq!(after["original_side"], "before");
        assert_eq!(before["binding_sha256"], after["binding_sha256"]);
        assert_eq!(before["verdict"]["maximum"], 3499);
        let verdict = &report["metadata"]["docker_peak_verdict"];
        assert_eq!(verdict["metric"], "cpu");
        assert_eq!(verdict["original_before"], "after");
        assert_eq!(verdict["verdict"]["observed_increase"], 3500);

        let repacked = directory.path().join("repacked.w11logs");
        archive::pack(
            &mut File::create(&repacked)?,
            archive::PackInput::Bundle(&path),
            archive::Grouping::Keep,
            true,
            &cancel,
        )?;
        let mut restored = Comparison::open_archive(repacked, &cancel)?;
        assert_eq!(restored.docker_peak_verdict().unwrap().original_before, 0);

        let mut report = Vec::new();
        restored.write_json(&mut report, true, JsonRows::All)?;
        let report: serde_json::Value = serde_json::from_slice(&report)?;
        assert_eq!(
            report["metadata"]["docker_peak_verdict"]["original_before"],
            "after"
        );

        restored.captures[1]
            .header
            .docker_sample
            .as_mut()
            .unwrap()
            .recorded_verdict = None;
        let mut report = Vec::new();
        restored.write_json(&mut report, false, JsonRows::All)?;
        let report: serde_json::Value = serde_json::from_slice(&report)?;
        assert!(report["metadata"].get("docker_peak_verdict").is_none());
        assert!(
            report["metadata"]["before"]["docker_sample"]
                .get("recorded_verdict")
                .is_some()
        );
        Ok(())
    }
}
