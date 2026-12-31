//! Wait for a typed field in a RustMUSH snapshot without reading the terminal.
use super::*;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaitForRustmushTui {
    pub pane: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
    pub pointer: String,
    pub equals: Value,
    #[serde(default = "super::default_wait_timeout")]
    pub timeout_seconds: u64,
}

impl WaitForRustmushTui {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.pane > 0, "provide a positive pane ID");
        ensure!(
            (1..=3600).contains(&self.timeout_seconds),
            "wait timeout must be 1..=3600 seconds"
        );
        // Value::pointer would treat malformed escapes as literal key text.
        ensure!(
            self.pointer.len() <= 1024
                && self.pointer.starts_with('/')
                && self
                    .pointer
                    .split('~')
                    .skip(1)
                    .all(|s| s.starts_with(['0', '1'])),
            "provide a JSON pointer beginning with / (up to 1024 bytes, escape ~ as ~0 and / as ~1)"
        );
        ensure!(
            !self.equals.is_array() && !self.equals.is_object(),
            "expected a JSON string, number, boolean or null"
        );
        Ok(())
    }

    fn matches(&self, snapshot: &Value) -> bool {
        // A missing field never matches, even when waiting for an explicit null.
        snapshot.pointer(&self.pointer) == Some(&self.equals)
    }
}

impl Registry {
    pub(super) async fn wait_for_rustmush_tui(&self, wait: WaitForRustmushTui) -> Result<Value> {
        wait.validate()?;
        let timeout = Duration::from_secs(wait.timeout_seconds);
        let observe = async {
            // Resolve exactly once, even when the caller omitted the generation.
            let target = self
                .rustmush_tui_target(wait.pane, wait.connection_generation)
                .await?;
            let (samples, snapshot) = target
                .wait_for_tui(timeout, |snapshot| wait.matches(snapshot))
                .await?;
            Ok(json!({
                "pane": wait.pane,
                "connection_generation": target.connection_generation(),
                "samples": samples,
                "snapshot": snapshot,
            }))
        };
        tokio::time::timeout(timeout, observe)
            .await
            .context("Timed out waiting for a matching RustMUSH TUI snapshot")?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rustmush_tui_wait_matches_typed_values_and_decodes_pointer_tokens() {
        let request = serde_json::from_value::<Request>(json!({
            "verb":"wait-for-rustmush-tui","pane":1,"pointer":"/~0a~1b/0","equals":null
        }))
        .unwrap();
        assert!(uses_wait_capacity(&request));
        let Request::WaitForRustmushTui(mut wait) = request else {
            panic!()
        };
        wait.validate().unwrap();
        assert_eq!(wait.timeout_seconds, 30);
        assert_eq!(wait.connection_generation, None);
        assert!(!wait.matches(&json!({})));
        assert!(!wait.matches(&json!({"~a/b":[]})));
        assert!(wait.matches(&json!({"~a/b":[null]})));
        wait.equals = json!(true);
        assert!(!wait.matches(&json!({"~a/b":["true"]})));
        assert!(wait.matches(&json!({"~a/b":[true]})));
    }

    #[test]
    fn rustmush_tui_wait_rejects_invalid_pipe_requests() {
        let mut input = json!({"verb":"wait-for-rustmush-tui","pane":1,"pointer":"/x","equals":1});
        for (field, value) in [
            ("pointer", json!("x")),
            ("pointer", json!("/bad~")),
            ("pointer", json!("/bad~2")),
            ("pointer", json!(format!("/{}", "x".repeat(1024)))),
            ("equals", json!([])),
            ("equals", json!({})),
            ("pane", json!(0)),
            ("timeout_seconds", json!(0)),
            ("timeout_seconds", json!(3601)),
        ] {
            let mut bad = input.clone();
            bad[field] = value;
            let Request::WaitForRustmushTui(wait) = serde_json::from_value(bad).unwrap() else {
                panic!()
            };
            assert!(wait.validate().is_err());
        }
        input.as_object_mut().unwrap().remove("equals");
        assert!(serde_json::from_value::<Request>(input).is_err());
    }
}
