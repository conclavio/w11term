use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use w11term::{
    pane_layout::{Axis, Layout},
    workspace::{SavedSource, Workspace, WorkspaceFile, WorkspaceStore},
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

fn layout() -> Workspace {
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
                    "args": ["private-local-argument"],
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
    let layout = layout();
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
    fs::write(destination.path().join("fleet ops.json"), &bytes).unwrap();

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
    assert!(!preview.to_string().contains("private-local-argument"));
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
    assert!(!destination_store.path().exists());

    let import = ["import-workspace", "fleet ops.json"];
    let imported = result(run(destination.path(), &import));
    assert_eq!(
        imported,
        json!({
            "name": "Fleet ops",
            "file_path": destination.path().join("fleet ops.json"),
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
    rejected(run(destination.path(), &import), "already exists");
    assert_eq!(destination_store.entry("Fleet ops").unwrap(), entry);

    let renamed = result(run(
        destination.path(),
        &["import-workspace", "fleet ops.json", "--name", "Fleet copy"],
    ));
    assert_eq!(renamed["name"], "Fleet copy");
    assert_eq!(
        destination_store.entry("Fleet copy").unwrap().layout,
        layout
    );
}

#[test]
fn invalid_workspace_file_cannot_be_inspected_or_imported() {
    let dir = tempfile::tempdir().unwrap();
    let mut future =
        serde_json::to_value(WorkspaceFile::new("Fleet ops".into(), layout())).unwrap();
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
