//! Machine-local SSH passwords stored as generic Windows credentials.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ptr::NonNull,
    sync::{Arc, LazyLock},
};
use tokio::sync::{Semaphore, SemaphorePermit};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree, CredReadW, CredWriteW,
        },
    },
    core::{PCWSTR, PWSTR},
};
use zeroize::{Zeroize, Zeroizing};

// An in-flight CredWriteW cannot be canceled. SSH workers keep this permit
// until the call returns, even when the original sign-in has timed out.
pub(crate) static VAULT_SLOT: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(1)));

fn forget_permit(slot: &Semaphore) -> Result<SemaphorePermit<'_>> {
    // The profile editor already holds the catalog lock. Never wait for the
    // vault here or report a successful removal ahead of an unfinished write.
    slot.try_acquire().map_err(|_| {
        anyhow::anyhow!(
            "Windows Credential Manager is busy. Try forgetting the password again in a moment."
        )
    })
}

/// An opaque profile reference. The actual vault entry also requires the
/// destination account and the fingerprint obtained by verifying its host key.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct CredentialRef(Box<str>);

impl CredentialRef {
    pub fn generate() -> Self {
        Self(format!("{:032x}", rand::random::<u128>()).into_boxed_str())
    }

    /// Removes saved SSH passwords for this reference across all host-key scopes.
    pub fn forget_saved_passwords(&self) -> Result<usize> {
        let _permit = forget_permit(&VAULT_SLOT)?;
        let prefix = self.target_prefix();
        let filter = wide(&format!("{prefix}*"));
        let mut count = 0;
        let mut records = std::ptr::null_mut();
        // The terminating wildcard limits enumeration to this reference.
        let result =
            unsafe { CredEnumerateW(PCWSTR(filter.as_ptr()), None, &mut count, &mut records) };
        if let Err(error) = result {
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(0);
            }
            return Err(error).context("Finding saved SSH passwords in Windows Credential Manager");
        }
        let Some(records) = NonNull::new(records) else {
            ensure!(count == 0, "Windows Credential Manager returned no entries");
            return Ok(0);
        };
        let allocation = CredentialEnumeration {
            records,
            count: count as usize,
        };
        let prefix: Vec<u16> = prefix.encode_utf16().collect();
        let mut removed = 0;
        for &record in allocation.records() {
            // CredEnumerateW keeps each returned record alive until CredFree.
            let Some(record) = (unsafe { record.as_ref() }) else {
                continue;
            };
            if record.Type != CRED_TYPE_GENERIC || record.TargetName.is_null() {
                continue;
            }
            let target = PCWSTR(record.TargetName.0);
            // The returned target name is a null-terminated Windows string.
            if !matches_saved_target(&prefix, unsafe { target.as_wide() }) {
                continue;
            }
            match unsafe { CredDeleteW(target, CRED_TYPE_GENERIC, None) } {
                Ok(()) => removed += 1,
                Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => {}
                Err(error) => {
                    return Err(error).with_context(|| {
                        format!(
                            "Windows Credential Manager removed {removed} saved SSH password(s) before an error. Retry forgetting the remaining entries"
                        )
                    });
                }
            }
        }
        Ok(removed)
    }

    fn target_prefix(&self) -> String {
        format!("w11term:ssh-password:v1:{}:", self.0)
    }
}

impl TryFrom<String> for CredentialRef {
    type Error = anyhow::Error;

    fn try_from(reference: String) -> Result<Self> {
        ensure!(
            reference.len() == 32 && reference.bytes().all(is_lower_hex),
            "A Windows vault reference must contain 32 lowercase hexadecimal digits"
        );
        Ok(Self(reference.into_boxed_str()))
    }
}

fn is_lower_hex(byte: u8) -> bool {
    byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
}

fn matches_saved_target(prefix: &[u16], target: &[u16]) -> bool {
    target.strip_prefix(prefix).is_some_and(|scope| {
        scope.len() == 64
            && scope
                .iter()
                .all(|&unit| u8::try_from(unit).is_ok_and(is_lower_hex))
    })
}

pub(crate) struct Credential {
    target: Vec<u16>,
    comment: Vec<u16>,
}

impl Credential {
    pub(crate) fn for_endpoint(
        reference: &CredentialRef,
        host: &str,
        user: &str,
        port: u16,
        verified_fingerprint: &str,
    ) -> Self {
        let mut scope = Sha256::new();
        scope.update(port.to_be_bytes());
        let host = host.to_ascii_lowercase();
        for value in [host.as_str(), user, verified_fingerprint] {
            scope.update((value.len() as u64).to_be_bytes());
            scope.update(value);
        }
        let scope: String = scope
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let target = format!("{}{scope}", reference.target_prefix());
        let description = crate::prompts::sanitize_single_line(
            &format!("w11term SSH password for {user}@{host}:{port}"),
            120,
        );
        Self {
            target: wide(&target),
            comment: wide(&description),
        }
    }

    pub(crate) fn read(&self) -> Result<Option<Zeroizing<String>>> {
        let mut native = std::ptr::null_mut();
        // CredReadW returns an owned allocation that must be released by CredFree.
        let result = unsafe {
            CredReadW(
                PCWSTR(self.target.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut native,
            )
        };
        if let Err(error) = result {
            if error.code() == ERROR_NOT_FOUND.to_hresult() {
                return Ok(None);
            }
            return Err(error).context("Reading the SSH password from Windows Credential Manager");
        }
        let native = NonNull::new(native).context("Missing Windows credential")?;
        let mut allocation = CredentialAllocation(native);
        let secret = allocation.blob()?;
        Ok(Some(Zeroizing::new(
            std::str::from_utf8(secret)
                .context("The Windows SSH credential is not UTF-8")?
                .to_owned(),
        )))
    }

    pub(crate) fn write(&self, password: &str) -> Result<()> {
        ensure!(
            password.len() <= CRED_MAX_CREDENTIAL_BLOB_SIZE as usize,
            "Windows Credential Manager supports SSH passwords up to 2560 UTF-8 bytes"
        );
        let mut blob = Zeroizing::new(password.as_bytes().to_vec());
        let native = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(self.target.as_ptr().cast_mut()),
            Comment: PWSTR(self.comment.as_ptr().cast_mut()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: if blob.is_empty() {
                std::ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // The strings and blob remain alive for this synchronous call.
        unsafe { CredWriteW(&native, 0) }
            .context("Saving the SSH password in Windows Credential Manager")
    }
}

struct CredentialAllocation(NonNull<CREDENTIALW>);

impl CredentialAllocation {
    fn blob(&mut self) -> Result<&mut [u8]> {
        // CredReadW guarantees that the blob, if present, belongs to this
        // exclusively owned allocation and is accessible for CredentialBlobSize bytes.
        unsafe { credential_blob(self.0.as_mut()) }
    }
}

impl Drop for CredentialAllocation {
    fn drop(&mut self) {
        if let Ok(blob) = self.blob() {
            blob.zeroize();
        }
        // This is the single allocation returned by CredReadW.
        unsafe { CredFree(self.0.as_ptr().cast()) };
    }
}

struct CredentialEnumeration {
    records: NonNull<*mut CREDENTIALW>,
    count: usize,
}

impl CredentialEnumeration {
    fn records(&self) -> &[*mut CREDENTIALW] {
        // CredEnumerateW returns an array of count pointers in one allocation.
        unsafe { std::slice::from_raw_parts(self.records.as_ptr(), self.count) }
    }
}

impl Drop for CredentialEnumeration {
    fn drop(&mut self) {
        for &record in self.records() {
            // Each record and its blob belong to the enumeration allocation.
            if let Some(record) = unsafe { record.as_mut() }
                && let Ok(blob) = unsafe { credential_blob(record) }
            {
                blob.zeroize();
            }
        }
        unsafe { CredFree(self.records.as_ptr().cast()) };
    }
}

// The caller must exclusively own the Windows allocation supplying this record and its blob.
unsafe fn credential_blob(native: &mut CREDENTIALW) -> Result<&mut [u8]> {
    let size = native.CredentialBlobSize;
    if size == 0 {
        return Ok(&mut []);
    }
    ensure!(
        size <= CRED_MAX_CREDENTIAL_BLOB_SIZE && !native.CredentialBlob.is_null(),
        "Invalid Windows credential size"
    );
    Ok(unsafe { std::slice::from_raw_parts_mut(native.CredentialBlob, size as usize) })
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forget_cannot_overtake_a_pending_vault_write() -> Result<()> {
        let slot = Arc::new(Semaphore::new(1));
        let writer = Arc::clone(&slot).try_acquire_owned()?;
        let error = forget_permit(&slot).unwrap_err().to_string();
        assert!(error.contains("busy") && error.contains("Try forgetting"));
        drop(writer);
        let removal = forget_permit(&slot)?;
        assert!(slot.try_acquire().is_err());
        drop(removal);
        assert_eq!(slot.available_permits(), 1);
        Ok(())
    }

    #[test]
    fn reference_roundtrips_and_cannot_name_an_external_credential() {
        let reference = CredentialRef::generate();
        let json = serde_json::to_value(&reference).unwrap();
        assert_eq!(json.as_str().unwrap().len(), 32);
        assert_eq!(
            serde_json::from_value::<CredentialRef>(json).unwrap(),
            reference
        );
        for invalid in ["ExternalCredential", "0123456789abcdef0123456789ABCDEF", ""] {
            assert!(serde_json::from_value::<CredentialRef>(serde_json::json!(invalid)).is_err());
        }
    }

    #[test]
    fn credential_target_includes_the_account_port_and_verified_host_key() {
        let reference = CredentialRef::generate();
        let address = |host, user, port, fingerprint| {
            Credential::for_endpoint(&reference, host, user, port, fingerprint).target
        };
        let original = address("bastion.example", "admin", 22, "SHA256:first");
        assert_eq!(
            original,
            address("Bastion.Example", "admin", 22, "SHA256:first")
        );
        for other in [
            address("other.example", "admin", 22, "SHA256:first"),
            address("bastion.example", "root", 22, "SHA256:first"),
            address("bastion.example", "admin", 2222, "SHA256:first"),
            address("bastion.example", "admin", 22, "SHA256:replacement"),
        ] {
            assert_ne!(original, other);
        }
    }

    #[test]
    fn saved_password_target_requires_an_exact_reference_and_lowercase_scope() {
        let reference = CredentialRef::try_from("a".repeat(32)).unwrap();
        let unrelated = CredentialRef::try_from("b".repeat(32)).unwrap();
        let prefix = reference.target_prefix();
        let prefix_units: Vec<u16> = prefix.encode_utf16().collect();
        let matches = |target: &str| {
            let target_units: Vec<u16> = target.encode_utf16().collect();
            matches_saved_target(&prefix_units, &target_units)
        };
        let scoped = Credential::for_endpoint(&reference, "fixture.example", "player", 22, "pin");
        assert!(matches_saved_target(
            &prefix_units,
            &scoped.target[..scoped.target.len() - 1]
        ));
        for suffix in [
            "a".repeat(63),
            "a".repeat(65),
            "A".repeat(64),
            "g".repeat(64),
            "é".repeat(64),
        ] {
            assert!(!matches(&format!("{prefix}{suffix}")));
        }
        assert!(!matches(&format!("{prefix}nested:{}", "a".repeat(64))));
        assert!(!matches(&format!("other:{prefix}{}", "a".repeat(64))));
        assert!(!matches(&format!(
            "{}{}",
            unrelated.target_prefix(),
            "a".repeat(64)
        )));
    }

    #[test]
    #[ignore = "writes synthetic entries to the current Windows Credential Manager"]
    fn forget_saved_passwords_clears_only_the_selected_reference() -> Result<()> {
        struct FixtureCredentials([Credential; 3]);

        impl Drop for FixtureCredentials {
            fn drop(&mut self) {
                for credential in &self.0 {
                    let _ = unsafe {
                        CredDeleteW(PCWSTR(credential.target.as_ptr()), CRED_TYPE_GENERIC, None)
                    };
                }
            }
        }

        let selected = CredentialRef::generate();
        let unrelated = CredentialRef::generate();
        let scope = |reference, pin| {
            Credential::for_endpoint(reference, "fixture.example", "player", 22, pin)
        };
        let credentials = [
            scope(&selected, "first-fixture-pin"),
            scope(&selected, "second-fixture-pin"),
            scope(&unrelated, "first-fixture-pin"),
        ];
        for credential in &credentials {
            assert!(credential.read()?.is_none());
        }
        let fixture = FixtureCredentials(credentials);
        let [first, second, other] = &fixture.0;
        let password = "synthetic fixture password";
        for credential in [first, second, other] {
            credential.write(password)?;
            assert_eq!(
                credential.read()?.as_deref().map(String::as_str),
                Some(password)
            );
        }
        assert_eq!(selected.forget_saved_passwords()?, 2);
        assert!(first.read()?.is_none());
        assert!(second.read()?.is_none());
        assert_eq!(other.read()?.as_deref().map(String::as_str), Some(password));
        assert_eq!(selected.forget_saved_passwords()?, 0);
        Ok(())
    }
}
