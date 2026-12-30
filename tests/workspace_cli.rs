use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use w11term::{
    options::SshOptions,
    pane_layout::{Axis, Layout},
    workspace::{SavedSource, SshStartup, Workspace, WorkspaceFile, WorkspaceStore},
};

fn run(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env("W11TERM_DATA_DIR", directory)
        .env_remove("LOCALAPPDATA")
        .args(args)
        .output()
        .unwrap()
}

fn result(output: Output) -> Value {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    reply["result"].clone()
}

fn rejected(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(
        reply["error"].as_str().unwrap().contains(expected),
        "{reply}"
    );
}

fn review_token(preview: &Value) -> &str {
    assert_eq!(preview["applied"], false);
    let token = preview["review"].as_str().unwrap();
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    );
    token
}

fn apply_review(directory: &Path, args: &[&str], token: &str) -> Output {
    let mut confirmed = args.to_vec();
    confirmed.extend(["--review", token]);
    run(directory, &confirmed)
}

fn layout(local_argument: &str) -> Workspace {
    let mut split = Layout::Leaf(1);
    assert!(split.split(1, 2, Axis::Columns));
    let mut workspace = Workspace::capture([(&split, 2), (&Layout::Leaf(3), 3)], 1, |id| {
        Ok(match id {
            1 => SavedSource::SavedProfile("primary".into()),
            2 => SavedSource::SavedProfile("logs".into()),
            _ => SavedSource::Local {
                name: Some("Shell".into()),
                shell: serde_json::from_value(json!({
                    "executable": r"C:\fixture\unused-shell.exe",
                    "args": [local_argument],
                    "cwd": r"C:\fixture\shell working directory",
                }))?,
            },
        })
    })
    .unwrap();
    workspace.tabs[0].title = Some("Open logs".to_owned().try_into().unwrap());
    workspace.tabs[0].pinned = true;
    workspace
}

#[test]
fn round_trips_a_workspace_between_catalogs_and_checks_profiles_offline() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let source_store = WorkspaceStore::new(source.path().join("workspaces.json"));
    let destination_store = WorkspaceStore::new(destination.path().join("workspaces.json"));
    let layout = layout("private-local-argument");
    source_store.save("Fleet ops", &layout).unwrap();

    let export = [
        "export-workspace",
        "--name",
        "Fleet ops",
        "--output-file",
        "fleet ops.json",
    ];
    let exported = source.path().join("fleet ops.json");
    let receipt = json!({
        "name": "Fleet ops",
        "file_path": exported,
        "tab_count": 2,
        "pane_count": 3,
    });
    assert_eq!(result(run(source.path(), &export)), receipt);
    let bytes = fs::read(&exported).unwrap();
    rejected(run(source.path(), &export), "already exists");
    assert_eq!(fs::read(&exported).unwrap(), bytes);
    let input = destination.path().join("fleet ops.json");
    fs::write(&input, &bytes).unwrap();

    let preview = result(run(
        destination.path(),
        &["inspect-workspace-file", "fleet ops.json"],
    ));
    assert_eq!(preview["name"], "Fleet ops");
    assert_eq!(preview["active_tab"], 1);
    assert_eq!(preview["tabs"][0]["title"], "Open logs");
    assert_eq!(preview["tabs"][0]["pinned"], true);
    assert_eq!(preview["tabs"][0]["focused_slot"], 2);
    assert_eq!(preview["tabs"][0]["layout"][0]["axis"], "columns");
    assert_eq!(preview["required_ssh_profiles"], json!(["logs", "primary"]));
    assert!(preview["profile_check"].is_null());
    assert_eq!(preview["recipe"], json!(&layout));
    assert!(preview.get("resolved_ssh_profiles").is_none());
    assert!(!destination_store.path().exists());

    let profiles = destination.path().join("profiles.json");
    fs::write(
        &profiles,
        br#"{"profiles":{
            "primary":{"host":"test.example","user":"ops","auth":"none"},
            "logs":{"backend":"local","executable":"cmd.exe"}
        }}"#,
    )
    .unwrap();
    let checked = result(run(
        destination.path(),
        &[
            "inspect-workspace-file",
            "fleet ops.json",
            "--profiles",
            "profiles.json",
        ],
    ));
    assert_eq!(
        checked["profile_check"],
        json!({"profiles_path": profiles, "missing_ssh_profiles": ["logs"]})
    );
    assert_eq!(
        checked["resolved_ssh_profiles"]["primary"]["host"],
        "test.example"
    );
    assert!(!destination_store.path().exists());

    let import = ["import-workspace", "fleet ops.json"];
    let review = result(run(destination.path(), &import));
    let token = review_token(&review);
    assert_eq!(review["name"], "Fleet ops");
    assert_eq!(review["file_path"], json!(input));
    assert_eq!(
        review["workspace_catalog_path"],
        json!(destination_store.path())
    );
    assert_eq!(review["tab_count"], 2);
    assert_eq!(review["pane_count"], 3);
    assert_eq!(review["recipe"], preview["recipe"]);
    assert_eq!(
        review["recipe"]["tabs"][1]["layout"]["source"]["value"]["shell"],
        json!({
            "executable": r"C:\fixture\unused-shell.exe",
            "args": ["private-local-argument"],
            "cwd": r"C:\fixture\shell working directory",
        })
    );
    assert!(!destination_store.path().exists());
    let imported = result(apply_review(destination.path(), &import, token));
    assert_eq!(
        imported,
        json!({
            "applied": true,
            "name": "Fleet ops",
            "file_path": input,
            "workspace_catalog_path": destination_store.path(),
            "tab_count": 2,
            "pane_count": 3,
        })
    );
    let entry = destination_store.entry("Fleet ops").unwrap();
    assert_eq!(entry.layout, layout);
    assert_ne!(
        entry.identity,
        source_store.entry("Fleet ops").unwrap().identity
    );
    rejected(
        apply_review(destination.path(), &import, token),
        "already exists",
    );
    assert_eq!(destination_store.entry("Fleet ops").unwrap(), entry);

    let rename = [
        "import-workspace",
        "fleet ops.json",
        "--name",
        "Fleet copy",
        "--profiles",
        "profiles.json",
    ];
    let rename_review = result(run(destination.path(), &rename));
    assert_eq!(rename_review["name"], "Fleet copy");
    assert_eq!(rename_review["profile_check"], checked["profile_check"]);
    assert!(destination_store.entry("Fleet copy").is_err());
    let renamed = result(apply_review(
        destination.path(),
        &rename,
        review_token(&rename_review),
    ));
    assert_eq!(renamed["applied"], true);
    assert_eq!(renamed["name"], "Fleet copy");
    assert_eq!(renamed["profile_check"], checked["profile_check"]);
    assert!(renamed.get("profile_remap").is_none());
    assert_eq!(
        destination_store.entry("Fleet copy").unwrap().layout,
        layout
    );
    assert_eq!(fs::read(&input).unwrap(), bytes);
}

#[test]
fn previews_and_imports_explicit_profile_mappings_without_changing_the_source_file() {
    let dir = tempfile::tempdir().unwrap();
    let original_path = dir.path().join("shared desk.json");
    let profiles_path = dir.path().join("destination profiles.json");
    let store = WorkspaceStore::new(dir.path().join("workspaces.json"));
    let settings = json!({"host":"build.example.test","user":"build","auth":"none"});
    let ssh: SshOptions = serde_json::from_value(settings.clone()).unwrap();
    let startup = SshStartup::new(&ssh, "/work".into(), "private-startup-command".into()).unwrap();
    let mut split = Layout::Leaf(1);
    assert!(split.split(1, 2, Axis::Columns));
    let workspace = Workspace::capture(
        [(&split, 2), (&Layout::Leaf(3), 3), (&Layout::Leaf(4), 4)],
        1,
        |id| {
            Ok(match id {
                1 => SavedSource::Startup {
                    connection: Box::new(SavedSource::SavedProfile("Build old".into())),
                    launch: startup.clone(),
                },
                2 => SavedSource::SavedProfile("Logs old".into()),
                3 => SavedSource::SavedProfile("Build old".into()),
                _ => SavedSource::SavedProfile("Later".into()),
            })
        },
    )
    .unwrap();
    WorkspaceFile::new("Shared desk".into(), workspace)
        .export(&original_path)
        .unwrap();
    let original = fs::read(&original_path).unwrap();
    fs::write(
        &profiles_path,
        serde_json::to_vec(&json!({"profiles":{
            "Build old":{"host":"different.example.test","user":"other","auth":"none"},
            "Build here":settings,
            "Logs here":{"host":"logs.example.test","user":"ops","auth":"none"},
            "Local":{"backend":"local","executable":"cmd.exe"}
        }}))
        .unwrap(),
    )
    .unwrap();

    let profile_flags = ["--profiles", "destination profiles.json"];
    let mapping_flags = [
        "--replace",
        "Build old",
        "Build here",
        "--replace",
        "Logs old",
        "Logs here",
    ];
    for (flags, error) in [
        (
            vec!["--replace", "Build old", "Logs here"],
            "startup destination has changed",
        ),
        (
            vec!["--replace", "Logs old", "Local"],
            "Unknown workspace profile Local",
        ),
        (
            vec!["--replace", "Unused", "Build here"],
            "Unused is no longer in the layout",
        ),
        (
            vec![
                "--replace",
                "Build old",
                "Build here",
                "--replace",
                "Build old",
                "Logs here",
            ],
            "provide only one replacement for SSH profile Build old",
        ),
    ] {
        for verb in ["inspect-workspace-file", "import-workspace"] {
            let mut args = vec![verb, "shared desk.json"];
            args.extend(profile_flags);
            args.extend(&flags);
            rejected(run(dir.path(), &args), error);
            assert!(!store.path().exists());
        }
    }

    let mut inspect = vec!["inspect-workspace-file", "shared desk.json"];
    inspect.extend(profile_flags);
    inspect.extend(mapping_flags);
    let preview = result(run(dir.path(), &inspect));
    assert_eq!(preview["active_tab"], 1);
    assert_eq!(preview["tabs"][0]["focused_slot"], 2);
    let source = &preview["tabs"][0]["layout"][1]["source"];
    assert_eq!(source["startup"], true);
    assert_eq!(source["startup_command"], true);
    assert_eq!(source["startup_directory"], true);
    let summary = preview["tabs"].to_string();
    assert!(!summary.contains("private-startup-command"));
    assert!(!summary.contains("/work"));
    assert_eq!(
        preview["required_ssh_profiles"],
        json!(["Build here", "Later", "Logs here"])
    );
    assert_eq!(
        preview["profile_check"],
        json!({
            "profiles_path": profiles_path,
            "missing_ssh_profiles": ["Later"],
        })
    );
    assert_eq!(
        preview["profile_remap"],
        json!({
            "replacements": {"Build old": "Build here", "Logs old": "Logs here"},
            "updated_panes": 3,
        })
    );
    assert!(!store.path().exists());

    let mut import = vec![
        "import-workspace",
        "shared desk.json",
        "--name",
        "This desk",
    ];
    import.extend(profile_flags);
    import.extend(mapping_flags);
    let review = result(run(dir.path(), &import));
    let token = review_token(&review);
    assert_eq!(review["name"], "This desk");
    assert_eq!(review["profile_check"], preview["profile_check"]);
    assert_eq!(review["profile_remap"], preview["profile_remap"]);
    assert_eq!(review["recipe"], preview["recipe"]);
    assert_eq!(
        review["resolved_ssh_profiles"],
        preview["resolved_ssh_profiles"]
    );
    assert_eq!(
        review["recipe"]["tabs"][0]["layout"]["first"]["source"]["value"],
        json!({
            "connection": {"kind": "saved_profile", "value": "Build here"},
            "launch": startup,
        })
    );
    assert!(!store.path().exists());
    let saved = result(apply_review(dir.path(), &import, token));
    assert_eq!(saved["applied"], true);
    assert_eq!(saved["name"], "This desk");
    assert_eq!(saved["tab_count"], 3);
    assert_eq!(saved["pane_count"], 4);
    assert_eq!(saved["profile_remap"], preview["profile_remap"]);
    assert_eq!(saved["profile_check"], preview["profile_check"]);
    let entry = store.entry("This desk").unwrap();
    let first = entry.layout.tabs[0].layout.panes().next().unwrap();
    assert_eq!(
        first.source,
        SavedSource::Startup {
            connection: Box::new(SavedSource::SavedProfile("Build here".into())),
            launch: startup,
        }
    );
    assert_eq!(
        entry.layout.referenced_ssh_profiles().collect::<Vec<_>>(),
        ["Build here", "Logs here", "Build here", "Later"]
    );
    rejected(apply_review(dir.path(), &import, token), "already exists");
    assert_eq!(store.entry("This desk").unwrap(), entry);
    assert_eq!(fs::read(&original_path).unwrap(), original);

    fs::copy(&profiles_path, dir.path().join("profiles.json")).unwrap();
    let default_import = [
        "import-workspace",
        "shared desk.json",
        "--replace",
        "Build old",
        "Build here",
    ];
    let default_review = result(run(dir.path(), &default_import));
    assert!(store.entry("Shared desk").is_err());
    let using_default = result(apply_review(
        dir.path(),
        &default_import,
        review_token(&default_review),
    ));
    assert_eq!(using_default["applied"], true);
    assert_eq!(using_default["profile_remap"]["updated_panes"], 2);
    assert_eq!(
        using_default["profile_check"]["profiles_path"],
        json!(dir.path().join("profiles.json"))
    );
    assert_eq!(
        using_default["profile_check"]["missing_ssh_profiles"],
        json!(["Later", "Logs old"])
    );
}

#[test]
fn workspace_import_review_is_bound_to_the_recipe_name_profiles_and_paths() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    let source_catalog = source.path().join("workspaces.json");
    let store = WorkspaceStore::new(destination.path().join("workspaces.json"));
    let input = source.path().join("desk.json");
    let other_input = source.path().join("copy.json");
    let profiles = destination.path().join("profiles.json");
    let original_layout = layout("--read-only");
    WorkspaceFile::new("Desk".into(), original_layout.clone())
        .export(&input)
        .unwrap();
    let original = fs::read(&input).unwrap();
    fs::write(&other_input, &original).unwrap();
    let mut settings = json!({"profiles":{
        "primary":{"host":"build.example.test","user":"build","auth":"none"},
        "logs":{"host":"logs.example.test","user":"ops","auth":"none"}
    }});
    fs::write(&profiles, serde_json::to_vec(&settings).unwrap()).unwrap();

    let import = [
        "import-workspace",
        input.to_str().unwrap(),
        "--profiles",
        profiles.to_str().unwrap(),
    ];
    let review = result(run(destination.path(), &import));
    let token = review_token(&review);
    assert_eq!(review["workspace_catalog_path"], json!(store.path()));
    assert_eq!(
        review["resolved_ssh_profiles"]["primary"]["host"],
        "build.example.test"
    );
    assert!(!store.path().exists());
    let stale = "Workspace import review is stale or does not match";

    let mut renamed = import.to_vec();
    renamed.extend(["--name", "Different desk"]);
    rejected(apply_review(destination.path(), &renamed, token), stale);

    let mut different_source = import;
    different_source[1] = other_input.to_str().unwrap();
    rejected(
        apply_review(destination.path(), &different_source, token),
        stale,
    );
    rejected(apply_review(source.path(), &import, token), stale);
    assert!(!source_catalog.exists());
    assert!(!store.path().exists());

    let changed_layout = layout("--show-status");
    let changed = serde_json::to_vec(&WorkspaceFile::new("Desk".into(), changed_layout)).unwrap();
    fs::write(&input, &changed).unwrap();
    rejected(apply_review(destination.path(), &import, token), stale);
    assert_eq!(fs::read(&input).unwrap(), changed);
    assert!(!store.path().exists());
    fs::write(&input, &original).unwrap();

    settings["profiles"]["primary"]["host"] = "new-build.example.test".into();
    let updated_settings = serde_json::to_vec(&settings).unwrap();
    fs::write(&profiles, &updated_settings).unwrap();
    rejected(apply_review(destination.path(), &import, token), stale);
    assert!(!store.path().exists());

    let current = result(run(destination.path(), &import));
    let current_token = review_token(&current);
    assert_eq!(current["recipe"], review["recipe"]);
    assert_eq!(
        current["resolved_ssh_profiles"]["primary"]["host"],
        "new-build.example.test"
    );
    assert_ne!(current_token, token);
    assert!(!store.path().exists());
    assert_eq!(
        result(apply_review(destination.path(), &import, current_token))["applied"],
        true
    );
    assert_eq!(store.entry("Desk").unwrap().layout, original_layout);
    assert!(store.entry("Different desk").is_err());
    assert!(!source_catalog.exists());
    assert_eq!(fs::read(&input).unwrap(), original);
    assert_eq!(fs::read(&other_input).unwrap(), original);
    assert_eq!(fs::read(&profiles).unwrap(), updated_settings);
}

#[test]
fn inspects_and_saves_the_same_restricted_inline_ssh_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("portable.json");
    let store = WorkspaceStore::new(dir.path().join("workspaces.json"));
    let ssh: SshOptions = serde_json::from_value(json!({
        "host": "shell.example.test",
        "user": "ops",
        "auth": "agent",
        "agent_pipe": r"\\.\pipe\workspace-fixture-agent",
        "dotfiles": {
            "bundle": r"C:\workspace-fixtures\dotfiles.json",
            "shell": "bash",
            "host": "shell.example.test",
            "user": "ops",
            "port": 22,
            "fingerprint": "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            "home": "/home/ops"
        }
    }))
    .unwrap();
    let workspace = Workspace::capture([(&Layout::Leaf(1), 1)], 0, |_| {
        Ok(SavedSource::Ssh(Box::new(ssh.clone())))
    })
    .unwrap();
    WorkspaceFile::new("Portable".into(), workspace)
        .export(&input)
        .unwrap();
    let original = fs::read(&input).unwrap();

    let inspected = result(run(
        dir.path(),
        &["inspect-workspace-file", "portable.json"],
    ));
    let import = ["import-workspace", "portable.json"];
    let review = result(run(dir.path(), &import));
    assert_eq!(inspected["recipe"], review["recipe"]);
    assert_eq!(inspected["restrictions"], review["restrictions"]);
    assert!(!review["restrictions"].as_array().unwrap().is_empty());
    let projected = &review["recipe"]["tabs"][0]["layout"]["source"]["value"];
    assert_eq!(projected["host"], "shell.example.test");
    assert_eq!(projected["user"], "ops");
    assert_ne!(projected["auth"], "agent");
    assert!(projected.get("agent_pipe").is_none());
    assert!(projected.get("dotfiles").is_none());
    assert!(!store.path().exists());

    let saved = result(apply_review(dir.path(), &import, review_token(&review)));
    assert_eq!(saved["applied"], true);
    assert_eq!(saved["restrictions"], review["restrictions"]);
    assert_eq!(
        json!(store.entry("Portable").unwrap().layout),
        review["recipe"]
    );
    assert_eq!(fs::read(input).unwrap(), original);
}

#[test]
fn invalid_workspace_file_cannot_be_inspected_or_imported() {
    let dir = tempfile::tempdir().unwrap();
    let mut future = serde_json::to_value(WorkspaceFile::new(
        "Fleet ops".into(),
        layout("private-local-argument"),
    ))
    .unwrap();
    future["version"] = 999.into();
    fs::write(
        dir.path().join("future.json"),
        serde_json::to_vec(&future).unwrap(),
    )
    .unwrap();
    for verb in ["inspect-workspace-file", "import-workspace"] {
        rejected(
            run(dir.path(), &[verb, "future.json"]),
            "Unsupported workspace file version 999",
        );
    }
    assert!(!dir.path().join("workspaces.json").exists());
}
