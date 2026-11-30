//! Machine-local SSH passwords stored as generic Windows credentials.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Security::Credentials::{
            CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
            CREDENTIALW, CredFree, CredReadW, CredWriteW,
        },
    },
    core::{PCWSTR, PWSTR},
};
use zeroize::{Zeroize, Zeroizing};

/// An opaque profile reference. The actual vault entry also requires the
/// destination account and the fingerprint obtained by verifying its host key.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct CredentialRef(Box<str>);

impl CredentialRef {
    pub fn generate() -> Self {
        Self(format!("{:032x}", rand::random::<u128>()).into_boxed_str())
    }
}

impl TryFrom<String> for CredentialRef {
    type Error = anyhow::Error;

    fn try_from(reference: String) -> Result<Self> {
        ensure!(
            reference.len() == 32
                && reference
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
            "A Windows vault reference must contain 32 lowercase hexadecimal digits"
        );
        Ok(Self(reference.into_boxed_str()))
    }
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
        let target = format!("w11term:ssh-password:v1:{}:{scope}", reference.0);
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
        let native = std::ptr::NonNull::new(native).context("Missing Windows credential")?;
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

struct CredentialAllocation(std::ptr::NonNull<CREDENTIALW>);

impl CredentialAllocation {
    fn blob(&mut self) -> Result<&mut [u8]> {
        // CredReadW guarantees that the blob, if present, belongs to this
        // exclusively owned allocation and is accessible for CredentialBlobSize bytes.
        let native = unsafe { self.0.as_ref() };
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

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
