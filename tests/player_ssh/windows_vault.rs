use super::{Seen, drive_gui, fixture, key, options};
use anyhow::Result;
use russh::keys::HashAlg;
use w11term::options::Authentication;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "uses the native profile editor, a masked prompt, and Windows Credential Manager"]
async fn native_vault_persists_only_verified_passwords_and_scopes_to_the_host_key() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let first = key();
    let replacement = key();
    let first_pin = first.public_key().fingerprint(HashAlg::Sha256).to_string();
    let replacement_pin = replacement
        .public_key()
        .fingerprint(HashAlg::Sha256)
        .to_string();
    let (port, mut seen, server) = fixture(vec![first.clone(), first, replacement]).await;
    std::fs::write(directory.path().join("replacement-pin"), replacement_pin)?;
    drive_gui::drive_mixed_gui(
        "ssh-windows-vault-ui.ps1",
        &options(port, Authentication::Password, Some(first_pin)),
        directory.path(),
    );
    let mut attempts = 0;
    while let Ok(event) = seen.try_recv() {
        if event == Seen::Password {
            attempts += 1;
        }
    }
    assert_eq!(
        attempts, 3,
        "wrong password, successful password, and saved password"
    );
    server.abort();
    Ok(())
}
