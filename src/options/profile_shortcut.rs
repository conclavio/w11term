use super::Source;
use anyhow::{Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

impl Source {
    /// Detect a reused name or retargeted profile. This is a stale reference
    /// check, not an authentication mechanism. Keep the v1 tuple order stable.
    pub fn profile_shortcut_key(&self, name: &str) -> Result<String> {
        let bytes = match self {
            Self::Ssh(ssh) => {
                let jumps: Vec<_> = ssh
                    .proxy_jump
                    .iter()
                    .map(|jump| {
                        (
                            &jump.user,
                            &jump.host,
                            jump.port,
                            &jump.host_key_alias,
                            &jump.host_key,
                        )
                    })
                    .collect();
                serde_json::to_vec(&(
                    "ssh-v1",
                    name,
                    &ssh.user,
                    &ssh.host,
                    ssh.port,
                    &ssh.host_key_alias,
                    &ssh.host_key,
                    jumps,
                    ssh.durable,
                    ssh.player.rustmush,
                ))?
            }
            Self::Local(shell) => {
                serde_json::to_vec(&("local-v1", name, &shell.executable, &shell.args, &shell.cwd))?
            }
            _ => bail!("Choose a saved SSH or local profile"),
        };
        Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(bytes)))
    }

    pub fn check_profile_shortcut(&self, name: &str, expected: &str) -> Result<()> {
        ensure!(
            self.profile_shortcut_key(name)? == expected,
            "The destination for profile “{name}” has changed. Review it and save a new Windows shortcut."
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::options::Options;

    #[test]
    fn shortcuts_follow_display_changes_but_refuse_changed_routes_or_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profiles.json");
        let mut profile = serde_json::json!({
            "user":"dev","host":"host.test","auth":"none",
            "proxy_jump":[{"user":"relay","host":"bastion.test","auth":"none"}]
        });
        let parse = |profile: &serde_json::Value, extra: &[&str]| {
            let catalog = serde_json::json!({"profiles":{"Ops":profile,"Other":profile}});
            std::fs::write(&path, catalog.to_string()).unwrap();
            Options::parse_from(
                ["--profiles", path.to_str().unwrap()]
                    .into_iter()
                    .chain(extra.iter().copied())
                    .map(str::to_owned),
            )
        };
        let original = parse(&profile, &["--profile", "Ops"]).unwrap().unwrap();
        let key = original.source.profile_shortcut_key("Ops").unwrap();
        let args = ["--expected-profile-key", &key, "--profile", "Ops"];
        profile["scrollback_lines"] = 5500.into();
        profile["auth"] = "password".into();
        assert!(parse(&profile, &args).is_ok());
        for other in [
            vec!["--expected-profile-key", &key],
            vec!["--expected-profile-key", &key, "--profile", "Other"],
            vec![
                "--expected-profile-key",
                &key,
                "--profile",
                "Ops",
                "--port",
                "42",
            ],
            vec![
                "--expected-profile-key",
                &key,
                "--profile",
                "Ops",
                "--tab",
                "Other",
            ],
            vec![
                "--expected-profile-key",
                &key,
                "--profile",
                "Ops",
                "--expected-profile-key",
                &key,
            ],
        ] {
            assert!(parse(&profile, &other).is_err());
        }
        for field in ["host", "user", "host_key_alias"] {
            let mut changed = profile.clone();
            changed[field] = "another".into();
            assert!(parse(&changed, &args).is_err());
        }
        profile["proxy_jump"][0]["port"] = 2222.into();
        assert!(parse(&profile, &args).is_err());
        let mut local = serde_json::json!({"backend":"local","executable":"pwsh.exe"});
        assert!(parse(&local, &args).is_err());
        let source = parse(&local, &["--profile", "Ops"])
            .unwrap()
            .unwrap()
            .source;
        let key = source.profile_shortcut_key("Ops").unwrap();
        local["args"] = serde_json::json!(["-File", "run.ps1"]);
        assert!(
            parse(
                &local,
                &["--expected-profile-key", &key, "--profile", "Ops"]
            )
            .is_err()
        );
    }
}
