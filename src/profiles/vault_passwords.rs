use super::{ProfileSnapshot, ProfileStore};
use crate::{credential_vault::CredentialRef, options::Authentication};
use anyhow::{Result, ensure};

#[derive(Clone, PartialEq, Eq)]
pub struct SavedVaultPassword {
    jump_number: Option<usize>,
    reference: CredentialRef,
    host: String,
    user: String,
    port: u16,
}

impl SavedVaultPassword {
    fn from_authentication(
        jump_number: Option<usize>,
        host: &str,
        user: &str,
        port: u16,
        authentication: &Authentication,
    ) -> Option<Self> {
        let Authentication::WindowsVault { credential_ref } = authentication else {
            return None;
        };
        Some(Self {
            jump_number,
            reference: credential_ref.clone(),
            host: host.to_owned(),
            user: user.to_owned(),
            port,
        })
    }

    pub fn jump_number(&self) -> Option<usize> {
        self.jump_number
    }

    pub fn endpoint(&self) -> (&str, &str, u16) {
        (&self.host, &self.user, self.port)
    }
}

impl ProfileSnapshot {
    pub fn saved_vault_passwords(&self) -> Vec<SavedVaultPassword> {
        let options = &self.options;
        let destination = SavedVaultPassword::from_authentication(
            None,
            &options.host,
            &options.user,
            options.port,
            &options.authentication,
        );
        let jumps = options
            .proxy_jump
            .iter()
            .enumerate()
            .filter_map(|(index, jump)| {
                SavedVaultPassword::from_authentication(
                    Some(index + 1),
                    &jump.host,
                    &jump.user,
                    jump.port,
                    &jump.authentication,
                )
            });
        destination.into_iter().chain(jumps).collect()
    }
}

impl ProfileStore {
    pub fn forget_saved_vault_password(
        &self,
        base: &ProfileSnapshot,
        password: &SavedVaultPassword,
    ) -> Result<usize> {
        let _lock = self.lock()?;
        let (_, current) = self.inspect_catalog(&base.name)?;
        ensure!(
            current.catalog_path == base.catalog_path
                && base.saved_vault_passwords().contains(password)
                && current.saved_vault_passwords().contains(password),
            "The saved credential changed. Reopen the profile and review it."
        );
        password.reference.forget_saved_passwords()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn saved_passwords_identify_the_destination_and_vault_jump_before_revalidation() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("profiles.json");
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({
                "profiles": {
                    "saved": {
                        "host": "destination.example",
                        "user": "pilot",
                        "auth": "windows-vault",
                        "credential_ref": CredentialRef::generate(),
                        "proxy_jump": [
                            {"host": "edge.example", "user": "edge", "auth": "agent"},
                            {
                                "host": "bastion.example", "port": 2222, "user": "ops",
                                "auth": "windows-vault", "credential_ref": CredentialRef::generate()
                            }
                        ]
                    }
                }
            }))?,
        )?;
        let store = ProfileStore::new(path)?;
        let (_, base) = store.inspect_catalog("saved")?;
        let passwords = base.saved_vault_passwords();
        assert_eq!(passwords.len(), 2);
        assert_eq!(passwords[0].jump_number(), None);
        assert_eq!(
            passwords[0].endpoint(),
            ("destination.example", "pilot", 22)
        );
        assert_eq!(passwords[1].jump_number(), Some(2));
        assert_eq!(passwords[1].endpoint(), ("bastion.example", "ops", 2222));

        // The old confirmation must stop before accessing the Windows vault.
        let mut edited = base.options.clone();
        edited.proxy_jump[1].host = "replacement.example".into();
        store.update("saved", &edited)?;
        let error = store
            .forget_saved_vault_password(&base, &passwords[1])
            .unwrap_err();
        assert!(error.to_string().contains("saved credential changed"));
        Ok(())
    }
}
