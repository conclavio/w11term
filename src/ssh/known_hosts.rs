//! Host-key policy including OpenSSH patterns, hashed names and revocation.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hmac::{Hmac, KeyInit, Mac};
use russh::keys::{
    Algorithm, Certificate, HashAlg, PublicKey, PublicKeyOrCertificate,
    ssh_key::certificate::CertType,
};
use sha1::Sha1;
use std::{path::Path, time::SystemTime};

mod storage;
pub(super) use storage::learn;

fn glob(pattern: &str, value: &str) -> bool {
    let pattern = pattern.as_bytes();
    let value = value.as_bytes();
    let (mut p, mut v, mut star, mut saved) = (0, 0, None, 0);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == b'?' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == b'*' {
            star = Some(p);
            p += 1;
            saved = v;
        } else if let Some(s) = star {
            saved += 1;
            v = saved;
            p = s + 1;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == b'*' {
        p += 1;
    }
    p == pattern.len()
}
fn matches_pattern(pattern: &[u8], host: &str) -> Result<bool> {
    let pattern = str::from_utf8(pattern).context("host pattern is not UTF-8")?;
    ensure!(
        !pattern.is_empty() && !pattern.contains('\0'),
        "empty or invalid host pattern"
    );
    let Some(hash) = pattern.strip_prefix('|') else {
        return Ok(glob(&pattern.to_ascii_lowercase(), host));
    };
    let Some(("1", encoded)) = hash.split_once('|') else {
        bail!("unsupported hashed host entry");
    };
    let (salt, hash) = encoded
        .split_once('|')
        .context("incomplete hashed host entry")?;
    let salt = STANDARD.decode(salt).context("invalid hashed host salt")?;
    let hash = STANDARD
        .decode(hash)
        .context("invalid hashed host digest")?;
    ensure!(
        !salt.is_empty() && hash.len() == 20,
        "invalid hashed host entry length"
    );
    let hmac = Hmac::<Sha1>::new_from_slice(&salt)?;
    Ok(hmac.chain_update(host).verify_slice(&hash).is_ok())
}

fn matches(patterns: &[u8], host: &str, line: usize) -> Result<bool> {
    let mut positive = false;
    let mut malformed = None;
    for entry in patterns.split(|byte| *byte == b',') {
        let (negated, entry) = entry
            .strip_prefix(b"!")
            .map_or((false, entry), |s| (true, s));
        match matches_pattern(entry, host) {
            Ok(true) if negated => return Ok(false),
            Ok(matched) => positive |= matched,
            Err(error) => {
                malformed.get_or_insert(error);
            }
        }
    }
    if let Some(error) = malformed {
        if positive {
            // A damaged companion selector may have excluded this host.
            return Err(error).with_context(|| format!("known_hosts line {line}"));
        }
        log::warn!("Skipping unusable known_hosts selector at line {line}: {error:#}");
    }
    Ok(positive)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Host,
    Authority,
    Revoked,
}

fn matching_key<'a>(
    marker: Option<&[u8]>,
    mut fields: impl Iterator<Item = &'a [u8]>,
) -> Result<(Marker, PublicKey)> {
    let marker = match marker {
        None => Marker::Host,
        Some(b"@revoked") => Marker::Revoked,
        Some(b"@cert-authority") => Marker::Authority,
        Some(_) => bail!("unsupported known_hosts marker on matching host"),
    };
    let algorithm = str::from_utf8(fields.next().context("missing known_hosts key algorithm")?)?;
    let encoded = str::from_utf8(fields.next().context("missing known_hosts public key")?)?;
    let recorded = PublicKey::from_openssh(&format!("{algorithm} {encoded}"))?;
    Ok((marker, recorded))
}

fn lookup_name(host: &str, port: u16) -> String {
    let host = host.to_ascii_lowercase();
    if port == 22 {
        host
    } else {
        format!("[{host}]:{port}")
    }
}

fn matching_keys(
    text: &[u8],
    host: &str,
    port: u16,
    mut visit: impl FnMut(Marker, PublicKey, usize) -> Result<()>,
) -> Result<()> {
    ensure!(
        ![b"\xff\xfe".as_slice(), b"\xfe\xff", b"\0\0\xfe\xff"]
            .iter()
            .any(|bom| text.starts_with(bom)),
        "known_hosts must be a UTF-8 or OpenSSH text file"
    );
    let text = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text);
    let host = lookup_name(host, port);
    for (index, line) in text.split(|byte| *byte == b'\n').enumerate() {
        let line_number = index + 1;
        // Only the selector, marker and key fields affect trust. Comments may
        // contain byte sequences from another local text encoding.
        let mut text_fields = str::from_utf8(line).ok().map(str::split_whitespace);
        let mut byte_fields = line
            .split(|byte| byte.is_ascii_whitespace())
            .filter(|field| !field.is_empty());
        let mut fields = std::iter::from_fn(|| match &mut text_fields {
            Some(fields) => fields.next().map(str::as_bytes),
            None => byte_fields.next(),
        });
        let Some(first) = fields.next() else {
            continue;
        };
        if first.starts_with(b"#") {
            continue;
        }
        let (marker, patterns) = if first.starts_with(b"@") {
            let Some(patterns) = fields.next() else {
                log::warn!("Skipping known_hosts line {line_number} with no host pattern");
                continue;
            };
            (Some(first), patterns)
        } else {
            (None, first)
        };
        if !matches(patterns, &host, line_number)? {
            continue;
        }
        let (marker, recorded) = matching_key(marker, fields)
            .with_context(|| format!("known_hosts line {line_number}"))?;
        visit(marker, recorded, line_number)?;
    }
    Ok(())
}

/// Whether a host has a certificate authority, and key algorithms in file order.
///
/// OpenSSH asks for these first so a host known by one key type is not judged
/// against a different key the server also holds.
pub(super) fn preferences(path: &Path, host: &str, port: u16) -> Result<(bool, Vec<Algorithm>)> {
    let mut authority = false;
    let mut found = Vec::new();
    matching_keys(&storage::read(path)?, host, port, |marker, key, _| {
        authority |= marker == Marker::Authority;
        let algorithm = key.algorithm();
        if marker == Marker::Host && !found.contains(&algorithm) {
            found.push(algorithm);
        }
        Ok(())
    })?;
    Ok((authority, found))
}

fn allowed_ca_signature(algorithm: Algorithm) -> bool {
    matches!(
        algorithm,
        Algorithm::Ed25519
            | Algorithm::Ecdsa { .. }
            | Algorithm::Rsa {
                hash: Some(HashAlg::Sha256 | HashAlg::Sha512)
            }
            | Algorithm::SkEd25519
            | Algorithm::SkEcdsaSha2NistP256
    )
}

fn verify_certificate(cert: &Certificate, host: &str, now: u64) -> Result<()> {
    ensure!(
        cert.cert_type() == CertType::Host,
        "server presented an SSH user certificate"
    );
    ensure!(
        cert.valid_after() <= now,
        "SSH host certificate is not yet valid"
    );
    ensure!(
        now < cert.valid_before(),
        "SSH host certificate has expired"
    );
    // OpenSSH requires a nonempty principal list for host certificates and
    // matches each principal as a case-sensitive pattern against the hostname.
    let host = host.to_ascii_lowercase();
    ensure!(
        !cert.valid_principals().is_empty(),
        "SSH host certificate has no principals"
    );
    ensure!(
        cert.valid_principals()
            .iter()
            .any(|principal| glob(principal, &host)),
        "SSH host certificate has no matching principal for {host}"
    );
    ensure!(
        cert.critical_options().is_empty(),
        "SSH host certificate contains unsupported critical options"
    );
    let algorithm = cert.signature().algorithm();
    ensure!(
        allowed_ca_signature(algorithm.clone()),
        "disallowed SSH host certificate signature algorithm {algorithm}"
    );
    // The signature check proves the certificate was signed by its embedded
    // key. The caller separately establishes trust in that signer or the leaf.
    cert.verify_signature()
        .context("invalid SSH host certificate signature")
}

pub(super) fn verify(
    path: &Path,
    host: &str,
    port: u16,
    presented: &PublicKeyOrCertificate,
    pin: Option<&str>,
) -> Result<bool> {
    verify_bytes(&storage::read(path)?, host, port, presented, pin)
}

fn verify_bytes(
    text: &[u8],
    host: &str,
    port: u16,
    presented: &PublicKeyOrCertificate,
    pin: Option<&str>,
) -> Result<bool> {
    let key = presented.public_key();
    let certificate = presented.certificate();
    let (mut known, mut trusted, mut authority, mut trusted_signer) = (false, false, false, false);
    matching_keys(text, host, port, |marker, recorded, line| {
        let same_key = recorded.key_data() == key.key_data();
        let same_signer =
            certificate.is_some_and(|cert| cert.signature_key() == recorded.key_data());
        match marker {
            Marker::Revoked => ensure!(
                !same_key && !same_signer,
                "server key or certificate signer is revoked in known_hosts line {line}"
            ),
            Marker::Authority => {
                authority = true;
                trusted_signer |= same_signer;
            }
            Marker::Host => {
                known = true;
                trusted |= same_key;
            }
        }
        Ok(())
    })?;
    if let Some(pin) = pin {
        ensure!(
            key.fingerprint(HashAlg::Sha256).to_string() == pin,
            "host key mismatch against configured fingerprint"
        );
        trusted = true;
    }
    if let Some(cert) = certificate {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_secs();
        verify_certificate(cert, host, now)?;
        ensure!(
            trusted_signer || trusted,
            "untrusted SSH host certificate for {host}: no matching certificate authority or trusted host key"
        );
        return Ok(true);
    }
    if trusted {
        return Ok(true);
    }
    ensure!(
        !known,
        "host key mismatch: a different key is recorded for this host; verify the change outside this connection"
    );
    ensure!(
        !authority,
        "matching known_hosts certificate authority requires a trusted host certificate; refusing trust-on-first-use"
    );
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_first_trust_learns_the_same_host_once_without_replacing_a_key() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join(".ssh").join("known_hosts");
        let key = signing_key().public_key().clone();
        let accept = || learn(&path, "Fixture.Example", 2222, key.clone(), &|| Ok(()));
        std::thread::scope(|scope| -> Result<()> {
            let other = scope.spawn(accept);
            accept()?;
            other.join().unwrap()
        })?;
        let saved = std::fs::read(&path)?;
        assert_eq!(
            saved,
            format!("[fixture.example]:2222 {}\n", key.to_openssh()?).as_bytes()
        );
        let changed = signing_key().public_key().clone();
        assert!(learn(&path, "fixture.example", 2222, changed, &|| Ok(())).is_err());
        assert_eq!(std::fs::read(&path)?, saved);
        Ok(())
    }

    #[test]
    fn oversized_trust_store_is_never_treated_as_an_unknown_host() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("known_hosts");
        let oversize = 16 * 1024 * 1024 + 1;
        std::fs::File::create(&path)?.set_len(oversize)?;
        let key = signing_key().public_key().clone();
        let presented = PublicKeyOrCertificate::from(key.clone());
        assert!(
            preferences(&path, "host", 22)
                .unwrap_err()
                .to_string()
                .contains("16 MiB")
        );
        assert!(verify(&path, "host", 22, &presented, None).is_err());
        assert!(learn(&path, "host", 22, key, &|| Ok(())).is_err());
        assert_eq!(std::fs::metadata(&path)?.len(), oversize);
        Ok(())
    }

    #[test]
    fn first_trust_preserves_opaque_bytes_and_refuses_linked_files() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("known_hosts");
        let key = signing_key().public_key().clone();
        let initial = b"# old comment \xff";
        std::fs::write(&path, initial)?;
        let link = fixture.path().join("other");
        std::fs::hard_link(&path, &link)?;
        let accept = || learn(&path, "machine", 22, key.clone(), &|| Ok(()));
        assert!(accept().is_err());
        assert_eq!(std::fs::read(&link)?, initial);
        std::fs::remove_file(&link)?;
        accept()?;
        let mut expected = initial.to_vec();
        expected.extend_from_slice(format!("\nmachine {}\n", key.to_openssh()?).as_bytes());
        assert_eq!(std::fs::read(&path)?, expected);
        Ok(())
    }

    #[test]
    fn first_trust_refuses_a_directory_junction() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let target = fixture.path().join("target");
        std::fs::create_dir(&target)?;
        assert!(
            std::process::Command::new("cmd.exe")
                .current_dir(fixture.path())
                .args(["/d", "/c", "mklink", "/j", "alias", "target"])
                .output()?
                .status
                .success()
        );
        let path = fixture
            .path()
            .join("alias")
            .join(".ssh")
            .join("known_hosts");
        let key = signing_key().public_key().clone();
        assert!(learn(&path, "machine", 22, key, &|| Ok(())).is_err());
        assert!(!target.join(".ssh").try_exists()?);
        Ok(())
    }

    #[test]
    fn cancelled_confirmation_is_checked_after_locking_before_append() -> Result<()> {
        let fixture = tempfile::tempdir()?;
        let path = fixture.path().join("known_hosts");
        let initial = b"# unchanged\n";
        std::fs::write(&path, initial)?;
        let key = signing_key().public_key().clone();
        let error = learn(&path, "machine", 22, key, &|| {
            // A second reader is excluded only once the writer owns the file.
            if std::fs::File::open(&path).is_err() {
                bail!("confirmation withdrawn");
            }
            Ok(())
        })
        .unwrap_err();
        assert!(
            error.to_string().contains("confirmation withdrawn"),
            "{error:#}"
        );
        assert_eq!(std::fs::read(&path)?, initial);
        Ok(())
    }

    #[test]
    fn damaged_unrelated_records_and_opaque_comments_leave_valid_keys_in_order() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("known_hosts");
        let key = signing_key().public_key().clone();
        let stored = key.to_openssh().unwrap();
        let mut text = b"\xef\xbb\xbf# non-UTF-8 comment: \xff\r\n@unknown\r\n\
            |1|not-base64|nope ignored\r\nother.example,\xfe corrupted key\r\n\
            @revoked other.example corrupt key\r\n"
            .to_vec();
        text.extend_from_slice(format!("fixture.example\t{stored} ").as_bytes());
        text.extend_from_slice(b"\xff\r\n");
        text.extend_from_slice(format!("fixture.example\u{a0}{stored}\r\n").as_bytes());
        std::fs::write(&path, text).unwrap();
        assert_eq!(
            preferences(&path, "fixture.example", 22).unwrap(),
            (false, vec![Algorithm::Ed25519])
        );
        let key = PublicKeyOrCertificate::from(key);
        assert!(verify(&path, "fixture.example", 22, &key, None).unwrap());
        assert!(!verify(&path, "fresh.example", 22, &key, None).unwrap());
    }

    #[test]
    fn damaged_matching_records_fail_with_the_line_number_even_with_a_pin() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("known_hosts");
        let key = signing_key().public_key().clone();
        let stored = key.to_openssh().unwrap();
        let pin = key.fingerprint(HashAlg::Sha256).to_string();
        let key = PublicKeyOrCertificate::from(key);
        for bad in [
            b"fixture.example ssh-ed25519 invalid".as_slice(),
            b"@cert-authority fixture.example ssh-ed25519 invalid",
            b"@revoked fixture.example ssh-ed25519",
            b"@unsupported fixture.example ssh-ed25519 invalid",
            b"fixture.example,!|1|bad|hash ssh-ed25519 invalid",
        ] {
            let mut text = format!("fixture.example {stored}\n").into_bytes();
            text.extend_from_slice(bad);
            std::fs::write(&path, text).unwrap();
            for result in [
                preferences(&path, "fixture.example", 22).map(|_| ()),
                verify(&path, "fixture.example", 22, &key, Some(&pin)).map(|_| ()),
            ] {
                let error = result.unwrap_err();
                assert!(
                    format!("{error:#}").contains("known_hosts line 2"),
                    "{error:#}"
                );
            }
        }
    }

    #[test]
    fn a_known_negative_selector_still_excludes_a_damaged_record() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("known_hosts");
        std::fs::write(&path, b"*,\xff,!fixture.example corrupted key\n").unwrap();
        assert_eq!(
            preferences(&path, "fixture.example", 22).unwrap(),
            (false, Vec::new()),
        );
        assert!(preferences(&path, "other.example", 22).is_err());
    }

    #[test]
    fn a_utf16_trust_store_is_rejected_as_a_whole() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("known_hosts");
        std::fs::write(&path, b"\xff\xfef\0i\0x\0t\0u\0r\0e\0").unwrap();
        let error = preferences(&path, "fixture", 22).unwrap_err();
        assert!(error.to_string().contains("known_hosts must be"));
    }

    #[test]
    fn revocation_patterns_hashes_and_authorities_never_fall_back_to_tofu() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let key = PublicKey::from_openssh(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILIG2T/B0l0gaqj3puu510tu9N1OkQ4znY3LYuEm5zCF",
        )
        .unwrap();
        let line = key.to_openssh().unwrap();
        let pin = key.fingerprint(HashAlg::Sha256).to_string();
        let key = PublicKeyOrCertificate::from(key);
        std::fs::write(&path, format!("*.com,!excluded.com\t{line}\n")).unwrap();
        assert!(verify(&path, "EXAMPLE.COM", 22, &key, None).unwrap());
        assert!(!verify(&path, "excluded.com", 22, &key, None).unwrap());
        assert!(!verify(&path, "example.com", 2222, &key, None).unwrap());
        std::fs::write(
            &path,
            format!("|1|O33ESRMWPVkMYIwJ1Uw+n877jTo=|nuuC5vEqXlEZ/8BXQR7m619W6Ak= {line}\n"),
        )
        .unwrap();
        assert!(verify(&path, "example.com", 22, &key, None).unwrap());
        std::fs::write(
            &path,
            format!("example.com {line}\n@revoked *.com {line}\n"),
        )
        .unwrap();
        assert!(
            verify(&path, "example.com", 22, &key, None)
                .unwrap_err()
                .to_string()
                .contains("revoked")
        );
        assert!(verify(&path, "example.com", 22, &key, Some(&pin)).is_err());
        std::fs::write(
            &path,
            format!("@cert-authority [example.com]:2222 {line}\n"),
        )
        .unwrap();
        assert!(
            verify(&path, "example.com", 2222, &key, None)
                .unwrap_err()
                .to_string()
                .contains("certificate")
        );
        assert!(!verify(&path, "other.com", 2222, &key, None).unwrap());
    }

    use russh::keys::{PrivateKey, ssh_key::certificate::Builder};

    fn signing_key() -> PrivateKey {
        PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
    }

    fn certificate(
        ca: &PrivateKey,
        leaf: &PublicKey,
        kind: CertType,
        window: std::ops::Range<u64>,
        principals: &[&str],
        critical: bool,
    ) -> Certificate {
        let mut builder = Builder::new(
            vec![1; 32],
            leaf.key_data().clone(),
            window.start,
            window.end,
        )
        .unwrap();
        builder.cert_type(kind).unwrap();
        if principals.is_empty() {
            builder.all_principals_valid().unwrap();
        }
        for &principal in principals {
            builder.valid_principal(principal).unwrap();
        }
        if critical {
            builder
                .critical_option("source-address", "127.0.0.1")
                .unwrap();
        }
        builder.extension("unrecognized@example.org", "").unwrap();
        builder.sign(ca).unwrap()
    }

    #[test]
    fn certificate_type_principals_window_critical_options_and_signature() {
        let ca = signing_key();
        let leaf = signing_key();
        let make = |kind, principals: &[&str], critical| {
            certificate(&ca, leaf.public_key(), kind, 10..20, principals, critical)
        };
        let cert = make(CertType::Host, &["other", "g?te*.example.com"], false);
        assert!(verify_certificate(&cert, "GATE01.EXAMPLE.COM", 10).is_ok());
        assert!(verify_certificate(&cert, "gate01.example.com", 19).is_ok());
        assert!(verify_certificate(&cert, "gate01.example.com", 9).is_err());
        assert!(verify_certificate(&cert, "gate01.example.com", 20).is_err());
        assert!(verify_certificate(&cert, "gate01.example.com.bad", 11).is_err());
        for (kind, principals, critical) in [
            (CertType::User, vec!["*"], false),
            (CertType::Host, vec![], false),
            (CertType::Host, vec!["GATE*.example.com"], false),
            (CertType::Host, vec!["[gate01.example.com]:2222"], false),
            (CertType::Host, vec!["*"], true),
        ] {
            assert!(
                verify_certificate(&make(kind, &principals, critical), "gate01.example.com", 11)
                    .is_err()
            );
        }
        let mut tampered = cert.to_bytes().unwrap();
        *tampered.last_mut().unwrap() ^= 1;
        let tampered = Certificate::from_bytes(&tampered).unwrap();
        assert!(
            verify_certificate(&tampered, "gate01.example.com", 11)
                .unwrap_err()
                .to_string()
                .contains("signature")
        );
        assert!(!allowed_ca_signature(Algorithm::Rsa { hash: None }));
        assert!(allowed_ca_signature(Algorithm::Rsa {
            hash: Some(HashAlg::Sha256)
        }));
        assert!(allowed_ca_signature(Algorithm::Rsa {
            hash: Some(HashAlg::Sha512)
        }));
        assert!(!allowed_ca_signature(Algorithm::Dsa));
    }

    #[test]
    fn certificate_authorities_are_scoped_and_revocations_and_leaf_pins_take_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("known_hosts");
        let ca = signing_key();
        let leaf = signing_key();
        let cert = certificate(
            &ca,
            leaf.public_key(),
            CertType::Host,
            0..u64::MAX,
            &["*.example.com"],
            false,
        )
        .into();
        let ca_line = ca.public_key().to_openssh().unwrap();
        let leaf_line = leaf.public_key().to_openssh().unwrap();
        let unrelated = signing_key().public_key().to_openssh().unwrap();
        let rule =
            format!("@cert-authority [*.example.com]:2222,![blocked.example.com]:2222 {ca_line}\n");
        let leaf_pin = leaf.public_key().fingerprint(HashAlg::Sha256).to_string();
        let ca_pin = ca.public_key().fingerprint(HashAlg::Sha256).to_string();
        let host = "relay.example.com";
        let check = |pin: Option<&str>| verify(&path, host, 2222, &cert, pin);

        std::fs::write(&path, format!("{rule}[{host}]:2222 {unrelated}")).unwrap();
        assert!(preferences(&path, host, 2222).unwrap().0);
        assert!(!preferences(&path, host, 22).unwrap().0);
        assert!(!preferences(&path, "blocked.example.com", 2222).unwrap().0);
        assert!(check(None).unwrap());
        assert!(check(Some(&leaf_pin)).unwrap());
        assert!(check(Some(&ca_pin)).is_err());
        assert!(verify(&path, "blocked.example.com", 2222, &cert, None).is_err());
        assert!(verify(&path, host, 22, &cert, None).is_err());
        for revoked in [&ca_line, &leaf_line] {
            std::fs::write(
                &path,
                format!("{rule}[{host}]:2222 {leaf_line}\n@revoked [*.example.com]:2222 {revoked}"),
            )
            .unwrap();
            assert!(
                check(Some(&leaf_pin))
                    .unwrap_err()
                    .to_string()
                    .contains("revoked")
            );
        }

        // No authority is necessary when the leaf itself is already trusted.
        std::fs::write(&path, format!("[{host}]:2222 {leaf_line}")).unwrap();
        assert!(check(None).unwrap());
        std::fs::write(&path, format!("@cert-authority [{host}]:2222 {unrelated}")).unwrap();
        assert!(check(None).is_err());
        assert!(check(Some(&leaf_pin)).unwrap());
        std::fs::remove_file(&path).unwrap();
        assert!(check(None).is_err());
        assert!(check(Some(&leaf_pin)).unwrap());
        let invalid = certificate(
            &ca,
            leaf.public_key(),
            CertType::User,
            0..u64::MAX,
            &[host],
            false,
        )
        .into();
        assert!(verify(&path, host, 2222, &invalid, Some(&leaf_pin)).is_err());
    }
}
