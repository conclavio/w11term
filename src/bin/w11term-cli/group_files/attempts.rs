use super::*;

#[derive(Default)]
pub(super) struct Attempts {
    count: Option<u32>,
    interval: Option<u64>,
}

impl Attempts {
    pub(super) fn parse(&mut self, flag: &str, value: &str) -> Result<()> {
        match flag {
            "--attempts" if self.count.is_none() => {
                self.count = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|n| (1..=20).contains(n))
                        .context("--attempts must be 1..=20")?,
                );
            }
            "--interval" if self.interval.is_none() => {
                self.interval = Some(
                    value
                        .parse()
                        .ok()
                        .filter(|n| (1..=300).contains(n))
                        .context("--interval must be 1..=300 seconds")?,
                );
            }
            _ => bail!("Unknown or repeated option {flag}"),
        }
        Ok(())
    }

    pub(super) fn validate(&self, options: &Options<'_>, expected: &Expectation) -> Result<()> {
        if self.limit() == 1 {
            ensure!(
                self.interval.is_none(),
                "--interval needs at least two attempts"
            );
            return Ok(());
        }
        match expected {
            Expectation::Agreement => {
                bail!("Repeated checks need --expected-sha256, --local-file or --baseline")
            }
            Expectation::Digest(..) => ensure!(
                options.exact_roster,
                "Repeated checks against a build need --exact-roster"
            ),
            Expectation::Baseline(saved) => {
                ensure!(
                    saved.hosts.iter().all(|host| host.current.is_some()),
                    "Repeated checks need a readable baseline for each SSH address"
                );
                ensure!(
                    options
                        .required
                        .iter()
                        .all(|address| saved.hosts.iter().any(|host| host.address == *address)),
                    "Required address is missing from the baseline"
                );
            }
        }
        Ok(())
    }

    fn limit(&self) -> u32 {
        self.count.unwrap_or(1)
    }

    pub(super) async fn run<F, Fut>(&self, mut check: F) -> Result<(Value, ExitCode)>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<(Value, ExitCode)>>,
    {
        let mut attempts = Vec::new();
        let interval = self.interval.unwrap_or(5);
        loop {
            let (mut verdict, code) = check().await?;
            if self.limit() == 1 {
                return Ok((verdict, code));
            }
            attempts.push(json!({
                "completed_at": verdict["completed_at"],
                "status": verdict["status"],
                "complete": verdict["complete"],
                "versions": verdict["versions"],
            }));
            if code == ExitCode::SUCCESS || attempts.len() == self.limit() as usize {
                verdict["attempt_limit"] = json!(self.limit());
                verdict["interval_seconds"] = json!(interval);
                verdict["attempts"] = Value::Array(attempts);
                return Ok((verdict, code));
            }
            tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{Duration, Instant};

    #[tokio::test(start_paused = true)]
    async fn waits_between_rounds_stops_at_first_success_and_records_the_history() {
        let checks = Attempts {
            count: Some(5),
            interval: Some(3),
        };
        let start = Instant::now();
        let mut rounds = [
            ("failed", ExitCode::from(2)),
            ("inconclusive", ExitCode::FAILURE),
            ("passed", ExitCode::SUCCESS),
        ]
        .into_iter();
        let (verdict, code) = checks
            .run(|| {
                let (status, exit) = rounds.next().unwrap();
                std::future::ready(Ok((
                    json!({"status":status, "hosts":[{"address":"example"}]}),
                    exit,
                )))
            })
            .await
            .unwrap();
        assert_eq!(code, ExitCode::SUCCESS);
        assert_eq!(Instant::now() - start, Duration::from_secs(6));
        assert_eq!(verdict["status"], "passed");
        assert_eq!(verdict["attempt_limit"], 5);
        assert_eq!(verdict["interval_seconds"], 3);
        let history = verdict["attempts"].as_array().unwrap();
        assert_eq!(history.len(), 3);
        assert_eq!(history[0]["status"], "failed");
        assert_eq!(history[1]["status"], "inconclusive");
        assert_eq!(history[2]["status"], "passed");
        assert!(history.iter().all(|entry| entry.get("hosts").is_none()));
    }

    #[tokio::test(start_paused = true)]
    async fn stop_on_request_error_and_keep_single_checks_unchanged() {
        let checks = Attempts {
            count: Some(3),
            interval: None,
        };
        let start = Instant::now();
        let mut calls = 0;
        let error = checks
            .run(|| {
                calls += 1;
                std::future::ready(match calls {
                    1 => Ok((json!({"status":"failed"}), ExitCode::from(2))),
                    2 => Err(anyhow::anyhow!("roster changed")),
                    _ => panic!("retried after an error"),
                })
            })
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "roster changed");
        assert_eq!(Instant::now() - start, Duration::from_secs(5));
        let single = json!({"status":"inconclusive"});
        let (report, code) = Attempts::default()
            .run(|| std::future::ready(Ok((single.clone(), ExitCode::FAILURE))))
            .await
            .unwrap();
        assert_eq!(report, single);
        assert_eq!(code, ExitCode::FAILURE);
    }
}
