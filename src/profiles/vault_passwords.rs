use super::{ProfileSnapshot, ProfileStore, SshOptions};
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
    /// A draft can be tested before saving, so isolate its vault references
    /// as soon as it is copied. Keep the original snapshot for conflict checks.
    pub fn copy_options(&self) -> SshOptions {
        self.isolated_copy(&self.options)
    }

    pub(super) fn isolated_copy(&self, options: &SshOptions) -> SshOptions {
        let mut copy = options.clone();
        let source = self.saved_vault_passwords();
        // Check all source references, including hops moved to a different
        // position. A new reference already assigned by the editor stays put.
        for auth in std::iter::once(&mut copy.authentication).chain(
            copy.proxy_jump
                .iter_mut()
                .map(|jump| &mut jump.authentication),
        ) {
            if let Authentication::WindowsVault { credential_ref } = auth
                && source.iter().any(|old| old.reference == *credential_ref)
            {
                *credential_ref = CredentialRef::generate();
            }
        }
        copy
    }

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
        let (catalog, current) = self.inspect_catalog(&base.name)?;
        ensure!(
            current.catalog_path == base.catalog_path
                && base.saved_vault_passwords().contains(password)
                && current.saved_vault_passwords().contains(password),
            "The saved credential changed. Reopen the profile and review it."
        );
        // Older copies can still share a reference. Forget removes every
        // endpoint for the reference, even when the two hostnames differ.
        let uses = catalog
            .profiles
            .values()
            .flat_map(|options| {
                std::iter::once(&options.authentication)
                    .chain(options.proxy_jump.iter().map(|jump| &jump.authentication))
            })
            .filter(|auth| {
                matches!(auth, Authentication::WindowsVault { credential_ref }
                if *credential_ref == password.reference)
            })
            .count();
        ensure!(
            uses == 1,
            "Another profile or jump host shares this saved password. Change its authentication before forgetting the password."
        );
        password.reference.forget_saved_passwords()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn duplicate_keeps_the_auth_method_but_never_inherits_vault_passwords() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("profiles.json");
        let original: SshOptions = serde_json::from_value(json!({
            "host":"production.example", "user":"pilot", "auth":"windows-vault",
            "credential_ref":CredentialRef::generate(),
            "proxy_jump":[{
                "host":"jump.example", "user":"ops", "auth":"windows-vault",
                "credential_ref":CredentialRef::generate()
            }]
        }))?;
        let store = ProfileStore::new(path.clone())?;
        store.add("production", &original)?;
        let (_, base) = store.inspect("production")?;
        let mut draft = base.copy_options();
        assert_ne!(draft.authentication, base.options.authentication);
        assert_ne!(
            draft.proxy_jump[0].authentication,
            base.options.proxy_jump[0].authentication
        );
        draft.host = "staging.example".into();
        store.duplicate(&base, "staging", &draft)?;
        assert_eq!(store.inspect("staging")?.1.options, draft);
        // A caller bypassing the editor and cloning the source directly
        // cannot reuse the destination or jump passwords, even on the same host.
        store.duplicate(&base, "same", &base.options)?;
        let (_, copy) = store.inspect("same")?;
        let source = base.saved_vault_passwords();
        let passwords = copy.saved_vault_passwords();
        assert_eq!(passwords.len(), 2);
        assert!(
            passwords
                .iter()
                .all(|new| source.iter().all(|old| old.reference != new.reference))
        );
        let mut changed = copy.options;
        changed.authentication = Authentication::Password;
        changed.proxy_jump[0].authentication = Authentication::Agent;
        store.update("same", &changed)?;
        let file: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let saved = &file["profiles"]["same"];
        assert!(saved.get("credential_ref").is_none());
        assert!(saved["proxy_jump"][0].get("credential_ref").is_none());
        assert_eq!(store.inspect("production")?.1.options, base.options);
        Ok(())
    }

    #[test]
    fn legacy_shared_password_cannot_be_forgotten_from_a_copy() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("profiles.json");
        let shared = CredentialRef::generate();
        std::fs::write(
            &path,
            serde_json::to_vec(&json!({"profiles": {
                "one": {"host":"one.example","user":"ops","auth":"windows-vault","credential_ref":shared},
                "two": {"host":"two.example","user":"ops","auth":"windows-vault","credential_ref":shared}
            }}))?,
        )?;
        let store = ProfileStore::new(path)?;
        let (_, base) = store.inspect_catalog("two")?;
        let error = store
            .forget_saved_vault_password(&base, &base.saved_vault_passwords()[0])
            .unwrap_err();
        assert!(error.to_string().contains("shares this saved password"));
        Ok(())
    }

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
