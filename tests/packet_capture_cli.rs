use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn inspect(directory: &Path, file: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(["inspect-packet-capture", file])
        .args(options)
        .output()
        .unwrap()
}

fn compare(directory: &Path, before: &str, after: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(["compare-packet-captures", before, after])
        .args(options)
        .output()
        .unwrap()
}

fn compare_excerpts(directory: &Path, folder: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(["compare-packet-excerpts", folder])
        .args(options)
        .output()
        .unwrap()
}

fn clip(directory: &Path, input: &str, elapsed: &str, destination: &str) -> Output {
    clip_with(directory, input, destination, &["--elapsed-ns", elapsed])
}

fn clip_with(directory: &Path, input: &str, destination: &str, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(["clip-packet-capture", input, "--output-file", destination])
        .args(options)
        .output()
        .unwrap()
}

fn packet_cli(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args(args)
        .output()
        .unwrap()
}

fn write_packet_zip<'a>(path: &Path, entries: impl IntoIterator<Item = (&'a str, &'a [u8])>) {
    use std::io::Write;

    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn an_offline_zip_round_trip_keeps_the_complete_packet_pair() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let before = raw_capture([raw_transport_packet(6, 50000, false)]);
    fs::write(root.join("before source.pcap"), &before).unwrap();
    let outside = raw_ip_capture([(0xc0000203, 0xc0000204)]);
    fs::write(root.join("after source.pcap"), outside).unwrap();
    let clipped = packet_cli(
        root,
        &[
            "clip-packet-captures",
            "before source.pcap",
            "after source.pcap",
            "--ip-pair",
            "192.0.2.1,192.0.2.2",
            "--output-dir",
            ".",
        ],
    );
    assert!(clipped.status.success(), "{clipped:?}");
    let reply: Value = serde_json::from_slice(&clipped.stdout).unwrap();
    let folder = reply["result"]["folder"].as_str().unwrap();
    let pack = [
        "pack-packet-excerpts",
        folder,
        "--output-file",
        "share pair.zip",
    ];
    let packed = packet_cli(root, &pack);
    assert!(packed.status.success(), "{packed:?}");
    let archive = root.join("share pair.zip");
    let original = fs::read(&archive).unwrap();
    let existing = packet_cli(root, &pack);
    assert!(!existing.status.success());
    assert_eq!(fs::read(&archive).unwrap(), original);

    let temporary = root.join("temporary workspace");
    fs::create_dir(&temporary).unwrap();
    let run_from_zip = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .env("TMP", &temporary)
            .env("TEMP", &temporary)
            .env("TMPDIR", &temporary)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(fs::read_dir(&temporary).unwrap().count(), 0);
        output
    };
    for options in [
        &[][..],
        &["--elapsed-ns", "0:1000000000", "--format", "text"],
    ] {
        let mut args = vec!["compare-packet-excerpts", "share pair.zip"];
        args.extend_from_slice(options);
        let archived = run_from_zip(&args);
        let expanded = compare_excerpts(root, folder, options);
        assert!(archived.status.success(), "{archived:?}");
        assert!(expanded.status.success(), "{expanded:?}");
        assert_eq!(archived.stdout, expanded.stdout);
    }
    for (field, flag, value) in [
        ("conversation", "--ip-pair", "192.0.2.1,192.0.2.2"),
        ("service", "--tcp-service", "192.0.2.2:443"),
    ] {
        let budgets = [
            flag,
            value,
            "--max-packet-decrease",
            "0",
            "--max-original-byte-decrease",
            "39",
        ];
        let archived =
            run_from_zip(&[&["check-packet-excerpts", "share pair.zip"][..], &budgets].concat());
        let expanded = packet_cli(
            root,
            &[&["check-packet-excerpts", folder][..], &budgets].concat(),
        );
        assert_eq!(archived.status.code(), Some(2), "{archived:?}");
        assert_eq!(expanded.status.code(), Some(2), "{expanded:?}");
        assert_eq!(archived.stdout, expanded.stdout);
        let checked: Value = serde_json::from_slice(&archived.stdout).unwrap();
        assert_eq!(checked[field]["before"]["packets"], 1);
        assert_eq!(checked[field]["after"]["packets"], 0);
        assert_eq!(checked["checks"][0]["observed"], 1);
        assert_eq!(checked["checks"][1]["observed"], 40);
    }

    let unpacked = packet_cli(
        root,
        &[
            "unpack-packet-excerpts",
            "share pair.zip",
            "--output-dir",
            ".",
        ],
    );
    assert!(unpacked.status.success(), "{unpacked:?}");
    let reply: Value = serde_json::from_slice(&unpacked.stdout).unwrap();
    let result = &reply["result"];
    assert_eq!(result["excerpts"][0]["packets"], 1);
    assert_eq!(result["excerpts"][1]["packets"], 0);
    let restored = result["folder"].as_str().unwrap();
    assert_ne!(folder, restored);
    for name in ["before.pcap", "after.pcap", "w11term-packet-excerpts.json"] {
        assert_eq!(
            fs::read(Path::new(folder).join(name)).unwrap(),
            fs::read(Path::new(restored).join(name)).unwrap()
        );
    }
    let original_report = compare_excerpts(root, folder, &[]);
    let restored_report = compare_excerpts(root, restored, &[]);
    assert!(original_report.status.success(), "{original_report:?}");
    assert!(restored_report.status.success(), "{restored_report:?}");
    assert_eq!(original_report.stdout, restored_report.stdout);

    let path = Path::new(folder).join("before.pcap");
    let mut modified = before;
    *modified.last_mut().unwrap() ^= 1;
    fs::write(path, &modified).unwrap();
    let failed = packet_cli(
        root,
        &[
            "pack-packet-excerpts",
            folder,
            "--output-file",
            "changed.zip",
        ],
    );
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("File SHA-256 differs"));
    assert!(!root.join("changed.zip").exists());

    let after = fs::read(Path::new(folder).join("after.pcap")).unwrap();
    let manifest = fs::read(Path::new(folder).join("w11term-packet-excerpts.json")).unwrap();
    write_packet_zip(
        &root.join("mismatched.zip"),
        [
            ("before.pcap", modified.as_slice()),
            ("after.pcap", after.as_slice()),
            ("w11term-packet-excerpts.json", manifest.as_slice()),
        ],
    );
    let destination = root.join("extract here");
    fs::create_dir(&destination).unwrap();
    let failed = packet_cli(
        root,
        &[
            "unpack-packet-excerpts",
            "mismatched.zip",
            "--output-dir",
            "extract here",
        ],
    );
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("File SHA-256 differs"));
    assert_eq!(fs::read_dir(destination).unwrap().count(), 0);

    for args in [
        &[
            "compare-packet-excerpts",
            "mismatched.zip",
            "--output-file",
            "failed.json",
        ][..],
        &[
            "clip-packet-excerpts",
            "mismatched.zip",
            "--elapsed-ns",
            "0:1000000000",
            "--output-dir",
            "extract here",
        ],
    ] {
        let failed = run_from_zip(args);
        assert!(!failed.status.success());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("File SHA-256 differs"));
        assert!(failed.stdout.is_empty());
    }
    assert!(!root.join("failed.json").exists());
    assert_eq!(fs::read_dir(root.join("extract here")).unwrap().count(), 0);
    assert_eq!(fs::read(archive).unwrap(), original);
}

#[test]
fn unpack_rejects_ambiguous_and_unexpected_entries_without_publishing() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let parent = root.join("extract here");
    fs::create_dir(&parent).unwrap();
    let capture = raw_ip_capture([(0xc0000201, 0xc0000202)]);
    for (names, expected) in [
        (
            ["before.pcap", "after.pcap", "before.pcapng"],
            "the same excerpt role",
        ),
        (
            ["before.pcap", "after.pcap", "nested/notes.txt"],
            "Unexpected packet excerpt ZIP entry",
        ),
    ] {
        write_packet_zip(
            &root.join("test.zip"),
            names.map(|name| (name, capture.as_slice())),
        );
        let output = packet_cli(
            root,
            &[
                "unpack-packet-excerpts",
                "test.zip",
                "--output-dir",
                "extract here",
            ],
        );
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(expected));
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    }
}

#[test]
fn offline_pair_clip_keeps_original_clocks_and_checks_an_existing_pair() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let other = raw_transport_packet(17, 50001, false);
    let forward = raw_transport_packet(17, 50000, false);
    let reverse = raw_transport_packet(17, 50000, true);
    fs::write(
        root.join("before source.pcap"),
        raw_capture_at([(10, 0, &other), (11, 0, &forward), (12, 0, &reverse)]),
    )
    .unwrap();
    fs::write(
        root.join("after source.pcap"),
        raw_capture_at([(40, 0, &other), (41, 0, &other), (43, 0, &forward)]),
    )
    .unwrap();
    fs::create_dir(root.join("exports")).unwrap();
    let run = packet_cli(
        root,
        &[
            "clip-packet-captures",
            "before source.pcap",
            "after source.pcap",
            "--udp-pair",
            "192.0.2.1:50000,192.0.2.2:443",
            "--elapsed-ns",
            "500000000:2500000000",
            "--output-dir",
            "exports",
        ],
    );
    assert!(run.status.success(), "{run:?}");
    let receipt: Value = serde_json::from_slice(&run.stdout).unwrap();
    let result = &receipt["result"];
    assert_eq!(result["excerpts"][0]["packets"], 2);
    assert_eq!(result["excerpts"][1]["packets"], 0);
    let folder = result["folder"].as_str().unwrap();
    assert_eq!(
        fs::read(Path::new(folder).join("before.pcap")).unwrap(),
        raw_capture_at([(11, 0, &forward), (12, 0, &reverse)])
    );
    let report = compare_excerpts(root, folder, &[]);
    assert!(report.status.success(), "{report:?}");
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["timeline"]["before_origin_unix_ns"], "10000000000");
    assert_eq!(report["timeline"]["after_origin_unix_ns"], "40000000000");
    let first_window = json!({"clock":"elapsed", "start_ns":"500000000", "end_ns":"2500000000"});
    let first_clip = json!({
        "conversation": {"protocol":17, "a":"192.0.2.1:50000", "b":"192.0.2.2:443"},
        "before": first_window,
        "after": first_window,
    });
    assert_eq!(report["clip_history"], json!([first_clip]));

    let narrow_pair = |source, output| {
        packet_cli(
            root,
            &[
                "clip-packet-excerpts",
                source,
                "--elapsed-ns",
                "1000000000:2000000000",
                "--output-dir",
                output,
            ],
        )
    };
    let run = narrow_pair(folder, "exports");
    assert!(run.status.success(), "{run:?}");
    let receipt: Value = serde_json::from_slice(&run.stdout).unwrap();
    let result = &receipt["result"];
    assert_eq!(result["excerpts"][0]["packets"], 1);
    assert_eq!(result["excerpts"][1]["packets"], 0);
    let narrower_before = Path::new(result["excerpts"][0]["path"].as_str().unwrap());
    assert_eq!(
        fs::read(narrower_before).unwrap(),
        raw_capture_at([(11, 0, &forward)])
    );

    let before = Path::new(result["folder"].as_str().unwrap()).join("w11term-packet-excerpts.json");
    let manifest: Value = serde_json::from_slice(&fs::read(before).unwrap()).unwrap();
    assert_eq!(manifest["before"]["origin_unix_ns"], "10000000000");
    assert_eq!(manifest["after"]["origin_unix_ns"], "40000000000");
    let next_window = json!({"clock":"elapsed", "start_ns":"1000000000", "end_ns":"2000000000"});
    let history = json!([first_clip, {"before":next_window, "after":next_window}]);
    assert_eq!(manifest["clip_history"], history);
    let narrower_folder = result["folder"].as_str().unwrap();
    let packed = packet_cli(
        root,
        &[
            "pack-packet-excerpts",
            folder,
            "--output-file",
            "portable.zip",
        ],
    );
    assert!(packed.status.success(), "{packed:?}");
    fs::create_dir(root.join("zip exports")).unwrap();
    let run = narrow_pair("portable.zip", "zip exports");
    assert!(run.status.success(), "{run:?}");
    let receipt: Value = serde_json::from_slice(&run.stdout).unwrap();
    let archive_folder = receipt["result"]["folder"].as_str().unwrap();
    for name in ["before.pcap", "after.pcap", "w11term-packet-excerpts.json"] {
        assert_eq!(
            fs::read(Path::new(archive_folder).join(name)).unwrap(),
            fs::read(Path::new(narrower_folder).join(name)).unwrap()
        );
    }
    let report = compare_excerpts(
        root,
        narrower_folder,
        &["--elapsed-ns", "1000000000:2000000000"],
    );
    assert!(report.status.success(), "{report:?}");
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    assert_eq!(report["clip_history"], history);
    let text = compare_excerpts(root, narrower_folder, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Exported clip criteria"));
    assert!(text.contains("UDP · 192.0.2.1:50000"));
    assert!(text.contains("Elapsed +1000000000 to +2000000000 ns"));

    let metadata = Path::new(folder).join("w11term-packet-excerpts.json");
    let saved = fs::read(&metadata).unwrap();
    let mut edited: Value = serde_json::from_slice(&saved).unwrap();
    edited["clip_history"][0]["before"]["end_ns"] = json!("0");
    fs::write(&metadata, serde_json::to_vec(&edited).unwrap()).unwrap();
    let rejected = compare_excerpts(root, folder, &[]);
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("An excerpt clip interval must have a start before its end")
    );

    edited.as_object_mut().unwrap().remove("clip_history");
    fs::write(&metadata, serde_json::to_vec(&edited).unwrap()).unwrap();
    let old = compare_excerpts(root, folder, &[]);
    assert!(old.status.success(), "{old:?}");
    let old: Value = serde_json::from_slice(&old.stdout).unwrap();
    assert!(old.get("clip_history").is_none());
    assert_eq!(old["timeline"]["before_origin_unix_ns"], "10000000000");
    fs::write(metadata, saved).unwrap();

    let source = Path::new(folder).join("before.pcap");
    let mut tampered = fs::read(&source).unwrap();
    *tampered.last_mut().unwrap() ^= 1;
    fs::write(source, tampered).unwrap();
    let failed = narrow_pair(folder, "exports");
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("File SHA-256 differs"));
    assert_eq!(fs::read_dir(root.join("exports")).unwrap().count(), 2);
}

#[test]
fn offline_pair_clip_leaves_no_output_when_one_source_fails() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let valid = raw_capture_at([(10, 0, [0])]);
    fs::write(root.join("before.pcap"), &valid).unwrap();
    let mut damaged = valid;
    damaged.push(1);
    let after = root.join("after.pcap");
    fs::write(&after, damaged).unwrap();
    fs::create_dir(root.join("exports")).unwrap();
    let args = [
        "clip-packet-captures",
        "before.pcap",
        "after.pcap",
        "--elapsed-ns",
        "0:1000000000",
        "--output-dir",
        "exports",
    ];
    let failed = packet_cli(root, &args);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("Saving the After excerpt"));
    assert_eq!(fs::read_dir(root.join("exports")).unwrap().count(), 0);

    fs::write(
        after,
        raw_capture_at(std::iter::empty::<(u32, u32, [u8; 1])>()),
    )
    .unwrap();
    let missing_clock = packet_cli(root, &args);
    assert!(!missing_clock.status.success());
    assert!(
        String::from_utf8_lossy(&missing_clock.stderr)
            .contains("The capture needs a clock for an elapsed interval")
    );
    assert_eq!(fs::read_dir(root.join("exports")).unwrap().count(), 0);
}

fn raw_ip_capture(pairs: impl IntoIterator<Item = (u32, u32)>) -> Vec<u8> {
    raw_capture(pairs.into_iter().map(|(a, b)| {
        let mut packet = [0_u8; 20];
        packet[..12].copy_from_slice(&[0x45, 0, 0, 20, 0, 0, 0, 0, 64, 253, 0, 0]);
        packet[12..16].copy_from_slice(&a.to_be_bytes());
        packet[16..20].copy_from_slice(&b.to_be_bytes());
        packet
    }))
}

#[test]
fn checks_packet_and_original_byte_changes_in_both_directions() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::write(root.join("before.pcap"), raw_ip_capture([(1, 2); 2])).unwrap();
    let mut after = raw_ip_capture([(1, 2); 3]);
    // A packet retained only 20 bytes, but its file header records 100 original bytes.
    after[36..40].copy_from_slice(&100_u32.to_le_bytes());
    fs::write(root.join("after.pcap"), after).unwrap();
    let output = packet_cli(
        root,
        &[
            "check-packet-captures",
            "before.pcap",
            "after.pcap",
            "--max-packet-increase",
            "1",
            "--max-original-byte-increase",
            "100",
            "--max-packet-decrease",
            "0",
            "--max-original-byte-decrease",
            "0",
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["kind"], "w11term-packet-capture-check");
    assert_eq!(report["version"], 1);
    assert_eq!(report["outcome"], "passed");
    assert!(report.get("conversation").is_none());
    assert_eq!(report["totals_delta"]["captured_bytes"], 20);
    assert_eq!(report["totals_delta"]["original_bytes"], 100);
    assert_eq!(
        report["checks"],
        json!([
            {"metric": "packet_increase", "maximum": 1, "observed": 1, "outcome": "passed"},
            {"metric": "original_byte_increase", "maximum": 100, "observed": 100, "outcome": "passed"},
            {"metric": "packet_decrease", "maximum": 0, "observed": 0, "outcome": "passed"},
            {"metric": "original_byte_decrease", "maximum": 0, "observed": 0, "outcome": "passed"},
        ])
    );

    let args = [
        "check-packet-captures",
        "after.pcap",
        "before.pcap",
        "--max-packet-decrease",
        "0",
        "--max-original-byte-decrease",
        "99",
        "--output-file",
        "gate.json",
    ];
    let exceeded = packet_cli(root, &args);
    assert_eq!(exceeded.status.code(), Some(2), "{exceeded:?}");
    let receipt: Value = serde_json::from_slice(&exceeded.stdout).unwrap();
    assert_eq!(
        receipt["result"]["path"],
        root.join("gate.json").to_str().unwrap()
    );
    let written = fs::read(root.join("gate.json")).unwrap();
    let report: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(report["outcome"], "exceeded");
    assert_eq!(report["checks"][0]["observed"], 1);
    assert_eq!(report["checks"][1]["observed"], 100);
    assert_eq!(packet_cli(root, &args).status.code(), Some(1));
    assert_eq!(fs::read(root.join("gate.json")).unwrap(), written);
}

#[test]
fn packet_budget_counts_selected_ip_bytes_beyond_the_summary_tracking_limit() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let selected = (0xc0000201, 0xc0000202);
    fs::write(root.join("before.pcap"), raw_ip_capture([selected])).unwrap();
    let busy_pairs = 4100;
    let mut after = raw_ip_capture(
        (1..=busy_pairs)
            .map(|id| (id, id + 1))
            .chain([selected, (selected.1, selected.0)]),
    );
    // The first matching packet retained its 20-byte IPv4 header from a 100-byte frame.
    let original_size = 24 + busy_pairs as usize * (16 + 20) + 12;
    after[original_size..original_size + 4].copy_from_slice(&100_u32.to_le_bytes());
    fs::write(root.join("after.pcap"), after).unwrap();
    let output = packet_cli(
        root,
        &[
            "check-packet-captures",
            "before.pcap",
            "after.pcap",
            "--ip-pair",
            "192.0.2.2,192.0.2.1",
            "--max-packet-increase",
            "1",
            "--max-original-byte-increase",
            "99",
        ],
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["after"]["untracked_packets"].as_u64().unwrap() > 0);
    assert_eq!(report["totals_delta"]["packets"], busy_pairs + 1);
    let selected = &report["conversation"];
    assert_eq!(selected["before"]["original_bytes"], 20);
    assert_eq!(
        selected["after"],
        json!({
            "packets": 2, "captured_bytes": 40, "original_bytes": 120,
            "truncated_packets": 1, "unresolved_packets": 0,
        })
    );
    assert_eq!(selected["totals_delta"]["original_bytes"], 100);
    assert_eq!(report["checks"][0]["observed"], 1);
    assert_eq!(report["checks"][0]["outcome"], "passed");
    assert_eq!(report["checks"][1]["observed"], 100);
    assert_eq!(report["checks"][1]["outcome"], "exceeded");
}

#[test]
fn transport_budgets_exclude_other_services_and_qualify_uncertain_headers() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let run = |flag, exit| {
        let output = packet_cli(
            root,
            &[
                "check-packet-captures",
                "before.pcap",
                "after.pcap",
                flag,
                "192.0.2.1:50000,192.0.2.2:443",
                "--max-packet-increase",
                "1",
            ],
        );
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let tcp = raw_transport_packet(6, 50000, false);
    let udp = raw_transport_packet(17, 50000, false);
    let wrong_port = raw_transport_packet(6, 51000, false);
    let mut unrelated = tcp[..20].to_vec();
    unrelated[15] = 9;
    let before = [tcp.clone(), udp.clone(), unrelated, wrong_port];
    fs::write(root.join("before.pcap"), raw_capture(&before)).unwrap();
    let mut after = before.to_vec();
    after.push(raw_transport_packet(6, 50000, true));
    fs::write(root.join("after.pcap"), raw_capture(&after)).unwrap();
    assert_eq!(
        run("--tcp-pair", 0)["conversation"]["totals_delta"]["packets"],
        1
    );
    let udp_report = run("--udp-pair", 0);
    assert_eq!(udp_report["conversation"]["after"]["packets"], 1);
    assert_eq!(udp_report["conversation"]["totals_delta"]["packets"], 0);

    // A truncated matching IP and TCP header cannot identify the ports.
    after.push(tcp[..20].to_vec());
    fs::write(root.join("after.pcap"), raw_capture(&after)).unwrap();
    let uncertain = run("--tcp-pair", 1);
    assert_eq!(
        uncertain["coverage_issue"],
        "incomplete_conversation_coverage"
    );
    assert_eq!(uncertain["conversation"]["before"]["unresolved_packets"], 0);
    assert_eq!(uncertain["conversation"]["after"]["unresolved_packets"], 1);
    assert!(uncertain["checks"][0]["observed"].is_null());
    assert_eq!(
        run("--udp-pair", 0)["conversation"]["after"]["unresolved_packets"],
        0
    );
}

#[test]
fn budgets_follow_tcp_services_across_client_addresses_and_ports() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let udp = raw_transport_packet(17, 50000, false);
    let before = raw_capture([raw_transport_packet(6, 50000, false), udp.clone()]);
    fs::write(root.join("before.pcap"), &before).unwrap();
    fs::write(
        root.join("before.json"),
        saved_packet_report(&before, "port 443").to_string(),
    )
    .unwrap();

    let mut request = raw_transport_packet(6, 61000, false);
    request[15] = 4;
    let mut response = raw_transport_packet(6, 62000, true);
    response[19] = 5;
    let mut both_ends = raw_transport_packet(6, 443, false);
    both_ends[15] = 2; // Both ends match the same socket. Count the frame once.
    let mut other_address = raw_transport_packet(6, 63000, false);
    other_address[19] = 9;
    let mut other_port = raw_transport_packet(6, 64000, false);
    other_port[22..24].copy_from_slice(&8443_u16.to_be_bytes());
    let mut after = raw_capture([request, response, both_ends, other_address, other_port, udp]);
    after[36..40].copy_from_slice(&160_u32.to_le_bytes());
    fs::write(root.join("after.pcap"), after).unwrap();

    let run = |endpoint, max_packets, max_bytes, exit| {
        let output = packet_cli(
            root,
            &[
                "check-packet-captures",
                "before.pcap",
                "after.pcap",
                "--before-report",
                "before.json",
                "--tcp-service",
                endpoint,
                "--max-packet-increase",
                max_packets,
                "--max-original-byte-increase",
                max_bytes,
            ],
        );
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let socket = run("192.0.2.2:443", "2", "199", 2);
    let service = &socket["service"];
    assert!(socket.get("conversation").is_none());
    assert_eq!(service["endpoint"], "192.0.2.2:443");
    assert_eq!(service["protocol"], 6);
    assert_eq!(service["before"]["packets"], 1);
    assert_eq!(service["after"]["packets"], 3);
    assert_eq!(service["after"]["truncated_packets"], 1);
    assert_eq!(socket["checks"][0]["observed"], 2);
    assert_eq!(socket["checks"][0]["outcome"], "passed");
    assert_eq!(socket["checks"][1]["observed"], 200);
    assert_eq!(socket["checks"][1]["outcome"], "exceeded");
    assert_eq!(
        socket["capture_reports"]["before"]["sha256"],
        capture_digest(&before)
    );

    let all_addresses = run("443", "3", "240", 0);
    assert_eq!(all_addresses["service"]["endpoint"], 443);
    assert_eq!(all_addresses["service"]["after"]["packets"], 4);
    assert_eq!(
        all_addresses["service"]["totals_delta"]["original_bytes"],
        240
    );
}

#[test]
fn service_budgets_qualify_unreadable_transport_by_address_and_protocol() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let udp = raw_transport_packet(17, 50000, false);
    fs::write(root.join("before.pcap"), raw_capture([&udp])).unwrap();
    let mut unrelated_udp = udp[..20].to_vec();
    unrelated_udp[19] = 9;
    let tcp = raw_transport_packet(6, 50000, false);
    let mut frames = vec![udp.as_slice(), unrelated_udp.as_slice(), &tcp[..20]];
    fs::write(root.join("after.pcap"), raw_capture(&frames)).unwrap();
    let run = |endpoint, exit| {
        let output = packet_cli(
            root,
            &[
                "check-packet-captures",
                "before.pcap",
                "after.pcap",
                "--udp-service",
                endpoint,
                "--max-packet-increase",
                "0",
            ],
        );
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(
        run("192.0.2.2:443", 0)["service"]["after"]["unresolved_packets"],
        0
    );
    assert_eq!(run("443", 1)["service"]["after"]["unresolved_packets"], 1);
    frames.push(&udp[..20]);
    fs::write(root.join("after.pcap"), raw_capture(&frames)).unwrap();
    let report = run("192.0.2.2:443", 1);
    assert_eq!(report["coverage_issue"], "incomplete_service_coverage");
    assert_eq!(report["service"]["after"]["unresolved_packets"], 1);
    assert!(report["service"]["totals_delta"].is_null());
    assert!(report["checks"][0]["observed"].is_null());
}

#[test]
fn conversation_budgets_distinguish_known_non_ip_from_unreadable_link_headers() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let capture = |frames: &[Vec<u8>]| {
        let mut bytes = raw_capture(frames);
        bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
        bytes
    };
    let mut arp = vec![0; 42];
    arp[12..14].copy_from_slice(&0x0806_u16.to_be_bytes());
    let mut ip = vec![0; 14];
    ip[12..14].copy_from_slice(&0x0800_u16.to_be_bytes());
    ip.extend(raw_transport_packet(6, 50000, false));
    fs::write(root.join("before.pcap"), capture(std::slice::from_ref(&ip))).unwrap();
    let run = |exit| {
        let output = packet_cli(
            root,
            &[
                "check-packet-captures",
                "before.pcap",
                "after.pcap",
                "--ip-pair",
                "192.0.2.1,192.0.2.2",
                "--max-packet-increase",
                "0",
            ],
        );
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    fs::write(root.join("after.pcap"), capture(&[ip.clone(), arp.clone()])).unwrap();
    let report = run(0);
    assert_eq!(report["totals_delta"]["packets"], 1);
    assert_eq!(report["conversation"]["totals_delta"]["packets"], 0);
    fs::write(root.join("after.pcap"), capture(&[ip, arp, vec![0; 8]])).unwrap();
    let report = run(1);
    assert_eq!(report["coverage_issue"], "incomplete_conversation_coverage");
    assert_eq!(report["conversation"]["after"]["unresolved_packets"], 1);
}

#[test]
fn udp_budget_uses_ipv6_pcapng_packets_inside_the_requested_elapsed_interval() {
    use std::net::Ipv6Addr;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let mut udp = [0; 48];
    udp[0] = 0x60;
    udp[5] = 8;
    udp[6] = 17;
    for (start, address) in [(8, "2001:db8::1"), (24, "2001:db8::2")] {
        udp[start..start + 16].copy_from_slice(&address.parse::<Ipv6Addr>().unwrap().octets());
    }
    udp[40..42].copy_from_slice(&50000_u16.to_be_bytes());
    udp[42..44].copy_from_slice(&443_u16.to_be_bytes());
    udp[45] = 8;
    let mut other_port = udp;
    other_port[40..42].copy_from_slice(&51000_u16.to_be_bytes());
    let capture = |records: [(u32, &[u8], u32); 3]| {
        let mut bytes: Vec<_> = [
            0x0a0d0d0a_u32,
            28,
            0x1a2b3c4d,
            1,
            u32::MAX,
            u32::MAX,
            28,
            1,
            20,
            101,
            64,
            20,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
        for (ticks, data, original) in records {
            let captured = data.len() as u32;
            let padded = captured.next_multiple_of(4);
            let block_len = 32 + padded;
            bytes.extend(
                [6, block_len, 0, 0, ticks, captured, original]
                    .into_iter()
                    .flat_map(u32::to_le_bytes),
            );
            bytes.extend(data);
            bytes.extend(std::iter::repeat_n(0, (padded - captured) as usize));
            bytes.extend(block_len.to_le_bytes());
        }
        bytes
    };
    fs::write(
        root.join("before.pcapng"),
        capture([
            (10_000_000, &udp[..4], 48),
            (11_000_000, &other_port, 48),
            (13_000_000, &udp, 48),
        ]),
    )
    .unwrap();
    fs::write(
        root.join("after.pcapng"),
        capture([
            (30_000_000, &udp, 48),
            (31_000_000, &udp, 96),
            (33_000_000, &udp, 48),
        ]),
    )
    .unwrap();
    let output = packet_cli(
        root,
        &[
            "check-packet-captures",
            "before.pcapng",
            "after.pcapng",
            "--udp-pair",
            "[2001:db8::1]:50000,[2001:db8::2]:443",
            "--elapsed-ns",
            "1000000000:3000000000",
            "--max-packet-increase",
            "1",
            "--max-original-byte-increase",
            "95",
        ],
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["window"]["before"]["start_unix_ns"], "11000000000");
    assert_eq!(report["window"]["after"]["start_unix_ns"], "31000000000");
    assert_eq!(report["totals_delta"]["packets"], 0);
    assert_eq!(report["conversation"]["before"]["packets"], 0);
    assert_eq!(report["conversation"]["before"]["unresolved_packets"], 0);
    assert_eq!(report["conversation"]["after"]["packets"], 1);
    assert_eq!(report["conversation"]["after"]["original_bytes"], 96);
    assert_eq!(report["checks"][1]["observed"], 96);

    let service = packet_cli(
        root,
        &[
            "check-packet-captures",
            "before.pcapng",
            "after.pcapng",
            "--udp-service",
            "[2001:db8::2]:443",
            "--elapsed-ns",
            "1000000000:3000000000",
            "--max-packet-increase",
            "0",
            "--max-original-byte-increase",
            "48",
        ],
    );
    assert_eq!(service.status.code(), Some(0), "{service:?}");
    let report: Value = serde_json::from_slice(&service.stdout).unwrap();
    assert_eq!(report["service"]["endpoint"], "[2001:db8::2]:443");
    assert_eq!(report["service"]["before"]["packets"], 1);
    assert_eq!(report["service"]["after"]["packets"], 1);
    assert_eq!(report["checks"][1]["observed"], 48);
}

#[test]
fn packet_budgets_report_inconclusive_when_scans_or_elapsed_coverage_are_incomplete() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let mut capture = raw_ip_capture([(1, 2); 3]);
    fs::write(root.join("full.pcap"), &capture).unwrap();
    capture.pop();
    fs::write(root.join("partial.pcap"), capture).unwrap();
    for (after, extra, exit, reason) in [
        ("partial.pcap", &[][..], 1, Some("partial_scan")),
        (
            "full.pcap",
            &["--elapsed-ns", "0:3000000000"][..],
            1,
            Some("incomplete_elapsed_coverage"),
        ),
        ("full.pcap", &["--elapsed-ns", "0:2000000000"][..], 0, None),
    ] {
        let output = packet_cli(
            root,
            &[
                &[
                    "check-packet-captures",
                    "full.pcap",
                    after,
                    "--max-packet-increase",
                    "0",
                ][..],
                extra,
            ]
            .concat(),
        );
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["coverage_issue"], json!(reason));
        if reason.is_some() {
            assert_eq!(report["outcome"], "inconclusive");
            assert!(report["checks"][0]["observed"].is_null());
            assert!(report["totals_delta"].is_null());
        } else {
            assert_eq!(report["outcome"], "passed");
            assert_eq!(report["checks"][0]["observed"], 0);
            assert_eq!(report["window"]["end_offset_ns"], "2000000000");
        }
    }
}

#[test]
fn packet_checks_validate_limits_before_opening_inputs() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    for (options, message) in [
        (&[][..], "at least one packet comparison limit"),
        (&["--max-packet-decrease", "-1"][..], "nonnegative integer"),
        (
            &["--elapsed-ns", "10:5", "--max-packet-increase", "1"][..],
            "nonempty elapsed interval",
        ),
        (
            &[
                "--max-original-byte-increase",
                "1",
                "--max-original-byte-increase",
                "2",
            ][..],
            "only once",
        ),
        (
            &[
                "--ip-pair",
                "192.0.2.1,192.0.2.2",
                "--udp-pair",
                "192.0.2.1:50000,192.0.2.2:443",
                "--max-packet-increase",
                "0",
            ][..],
            "only one conversation pair",
        ),
        (
            &["--udp-service", "65536", "--max-packet-increase", "0"][..],
            "Choose a service port or IP:PORT",
        ),
        (
            &[
                "--tcp-service",
                "443",
                "--ip-pair",
                "192.0.2.1,192.0.2.2",
                "--max-packet-increase",
                "0",
            ][..],
            "only one conversation pair or service",
        ),
    ] {
        let output = packet_cli(
            root,
            &[
                &[
                    "check-packet-captures",
                    "missing-before.pcap",
                    "missing-after.pcap",
                ][..],
                options,
            ]
            .concat(),
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains(message),
            "{error}"
        );
    }
}

fn capture_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn saved_packet_report(bytes: &[u8], filter: &str) -> Value {
    json!({
        "schema_version": 1,
        "bytes": bytes.len(),
        "sha256": capture_digest(bytes),
        "file_name": "recorded.pcap",
        "packets": 3,
        "stop_reason": "time-limit",
        "received_by_filter": 3,
        "dropped_by_kernel": 0,
        "diagnostics": [],
        "reviewed": {
            "host": "fixture.example",
            "user": "fixture",
            "port": 22,
            "host_key_fingerprint": "SHA256:fixture",
            "options": {
                "interface": "lo",
                "filter": filter,
                "snap_length": 192,
                "seconds": 10,
                "max_mib": 16,
                "packet_limit": null,
                "scratch_directory": "/tmp",
                "require_tmpfs": false
            },
            "scratch_directory": "/tmp",
            "scratch_filesystem": "fixture",
            "effective_packet_limit": null,
            "tcpdump_arguments": []
        }
    })
}

#[test]
fn packet_budgets_use_verified_report_metadata_and_fully_covered_intervals() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let bytes = raw_ip_capture([(1, 2); 3]);
    fs::write(root.join("before.pcap"), &bytes).unwrap();
    fs::write(root.join("after.pcap"), &bytes).unwrap();
    let mut after = saved_packet_report(&bytes, "udp");
    fs::write(
        root.join("before.json"),
        saved_packet_report(&bytes, "udp").to_string(),
    )
    .unwrap();
    let run = |record: &Value, extra: &[&str], exit: i32| {
        fs::write(root.join("after.json"), record.to_string()).unwrap();
        let args = [
            "check-packet-captures",
            "before.pcap",
            "after.pcap",
            "--before-report",
            "before.json",
            "--after-report",
            "after.json",
            "--max-packet-increase",
            "0",
        ];
        let output = packet_cli(root, &[args.as_slice(), extra].concat());
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let clean = run(&after, &[], 0);
    assert_eq!(clean["outcome"], "passed");
    assert_eq!(clean["capture_reports"]["after"]["sha256"], after["sha256"]);
    assert_eq!(clean["capture_reports"]["before"]["filter"], "udp");
    assert_eq!(clean["capture_issues"], json!([]));

    after["reviewed"]["options"]["filter"] = json!("tcp");
    assert_eq!(
        run(&after, &[], 1)["capture_issues"],
        json!([{"side":null, "reason":"filter_mismatch"}])
    );
    after["reviewed"]["options"]["filter"] = json!("udp");
    after["stop_reason"] = json!("byte-budget");
    assert_eq!(
        run(&after, &[], 1)["capture_issues"],
        json!([{"side":"after", "reason":"early_stop"}])
    );
    let elapsed = ["--elapsed-ns", "0:2000000000"];
    let checked = run(&after, &elapsed, 0);
    assert_eq!(
        checked["capture_reports"]["after"]["stop_reason"],
        "byte-budget"
    );
    assert_eq!(checked["after"]["packets"], 2);
    assert_eq!(checked["checks"][0]["observed"], 0);
    let selected = [elapsed.as_slice(), &["--ip-pair", "0.0.0.1,0.0.0.2"]].concat();
    let checked = run(&after, &selected, 0);
    assert_eq!(checked["conversation"]["after"]["packets"], 2);
    assert_eq!(checked["conversation"]["totals_delta"]["packets"], 0);

    after["dropped_by_kernel"] = json!(2);
    after["rotation"] = json!({"retained_files":2,"overwritten_files":1,"captured_packets":5});
    after["reviewed"]["options"]["filter"] = json!("tcp");
    let incomplete = run(&after, &selected, 1);
    assert_eq!(incomplete["outcome"], "inconclusive");
    assert_eq!(incomplete["coverage_issue"], "capture_report_coverage");
    assert_eq!(incomplete["checks"][0]["observed"], 0);
    assert_eq!(incomplete["checks"][0]["outcome"], "inconclusive");
    assert_eq!(
        incomplete["capture_issues"],
        json!([
            {"side":"after", "reason":"kernel_drops"},
            {"side":"after", "reason":"overwritten_files"},
            {"side":null, "reason":"filter_mismatch"},
        ])
    );
}

#[test]
fn packet_budgets_reject_mismatched_digests_and_reports_for_excerpt_inputs() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let bytes = raw_ip_capture([(1, 2); 3]);
    fs::write(root.join("capture.pcap"), &bytes).unwrap();
    let mut report = saved_packet_report(&bytes, "udp");
    report
        .as_object_mut()
        .unwrap()
        .retain(|key, _| ["schema_version", "bytes", "sha256"].contains(&key.as_str()));
    let args = [
        "check-packet-captures",
        "capture.pcap",
        "capture.pcap",
        "--before-report",
        "digest.json",
        "--max-packet-increase",
        "0",
    ];
    fs::write(root.join("digest.json"), report.to_string()).unwrap();
    let verified = packet_cli(root, &args);
    assert_eq!(verified.status.code(), Some(0), "{verified:?}");
    let checked: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(
        checked["capture_reports"]["before"]["sha256"],
        report["sha256"]
    );
    assert!(checked["capture_reports"]["before"]["stop_reason"].is_null());
    assert!(checked["capture_reports"]["after"].is_null());

    report["sha256"] = json!("0".repeat(64));
    fs::write(root.join("digest.json"), report.to_string()).unwrap();
    let different = packet_cli(
        root,
        &[args.as_slice(), &["--output-file", "should-not-exist.json"]].concat(),
    );
    assert_eq!(different.status.code(), Some(1), "{different:?}");
    assert!(String::from_utf8_lossy(&different.stderr).contains("SHA-256 differs"));
    assert!(!root.join("should-not-exist.json").exists());
    let excerpt = packet_cli(
        root,
        &[
            "check-packet-excerpts",
            "missing.zip",
            "--before-report",
            "digest.json",
            "--max-packet-increase",
            "0",
        ],
    );
    assert_eq!(excerpt.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&excerpt.stderr).contains("apply to the original packet files")
    );
}

#[test]
fn paired_excerpt_failure_leaves_no_published_files() {
    use w11term::ssh::{LocalPacketCapture, PacketCaptureComparison, PacketConversationEndpoints};

    let root = tempfile::tempdir().unwrap();
    let before = root.path().join("before source.pcap");
    let after = root.path().join("after source.pcap");
    let output = root.path().join("exports");
    fs::create_dir(&output).unwrap();
    let records = raw_ip_capture([(0xc0000201, 0xc0000202)]);
    fs::write(&before, &records).unwrap();
    let mut damaged = records.clone();
    damaged.push(1); // An incomplete second packet header fails during the full excerpt scan.
    fs::write(&after, &damaged).unwrap();
    let comparison = PacketCaptureComparison::new(
        &LocalPacketCapture::open(before.clone()).unwrap(),
        &LocalPacketCapture::open(after.clone()).unwrap(),
    );
    let plan = comparison
        .prepare_paired_excerpts(
            [before.clone(), after.clone()],
            Some(PacketConversationEndpoints::Ip {
                a: "192.0.2.1".parse().unwrap(),
                b: "192.0.2.2".parse().unwrap(),
            }),
            [None, None],
        )
        .unwrap();
    let error = plan.save(&output).err().expect("the After scan must fail");
    assert!(format!("{error:#}").contains("Saving the After excerpt"));
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    assert_eq!(fs::read(before).unwrap(), records);
    assert_eq!(fs::read(after).unwrap(), damaged);
}

#[test]
fn moved_excerpts_preserve_original_clocks_and_verify_both_captures() {
    use w11term::ssh::{LocalPacketCapture, PacketCaptureComparison, PacketCaptureExcerptPair};

    let root = tempfile::tempdir().unwrap();
    let source_paths =
        ["before source.pcap", "after source.pcap"].map(|name| root.path().join(name));
    let sample = [0_u8; 4];
    fs::write(
        &source_paths[0],
        raw_capture_at([10, 12, 16].map(|sec| (sec, 125_000, sample))),
    )
    .unwrap();
    fs::write(
        &source_paths[1],
        raw_capture_at([40, 43, 46].map(|sec| (sec, 500_000, sample))),
    )
    .unwrap();
    let [before, after] = source_paths
        .clone()
        .map(|path| LocalPacketCapture::open(path).unwrap());
    let pair = PacketCaptureComparison::new(&before, &after)
        .prepare_paired_excerpts(
            source_paths,
            None,
            [
                Some(11_125_000_000..15_125_000_000),
                Some(42_500_000_000..45_500_000_000),
            ],
        )
        .unwrap()
        .save(root.path())
        .unwrap();
    let relocated = root.path().join("relocated pair");
    fs::rename(pair.folder, &relocated).unwrap();
    let paths = PacketCaptureExcerptPair::paths_in(&relocated).unwrap();
    let [before, after] = PacketCaptureExcerptPair::open(paths.clone()).unwrap();
    let reopened = PacketCaptureComparison::new(&before, &after);
    let full = compare_excerpts(root.path(), "relocated pair", &[]);
    assert!(full.status.success(), "{full:?}");
    let mut expected = Vec::new();
    reopened.write_json(&mut expected).unwrap();
    assert_eq!(full.stdout, expected);
    let timeline = reopened.timeline.as_ref().unwrap();
    assert!(timeline.uses_recorded_origins);
    assert_eq!(timeline.before_origin_unix_ns, Some(10_125_000_000));
    assert_eq!(timeline.after_origin_unix_ns, Some(40_500_000_000));
    for (side, expected) in [2_000_000_000, 3_000_000_000].into_iter().enumerate() {
        let (index, _) = timeline
            .buckets
            .iter()
            .enumerate()
            .find(|(_, bucket)| {
                bucket
                    .observation(side)
                    .is_some_and(|counts| counts.packets == 1)
            })
            .unwrap();
        assert!(timeline.offset_interval(index).unwrap().contains(&expected));
    }
    let subrange = 1_500_000_000..2_500_000_000;
    let scoped = reopened.rescan_elapsed(paths.clone(), subrange).unwrap();
    assert_eq!([scoped.before.packets, scoped.after.packets], [1, 0]);
    let window = scoped.window.as_ref().unwrap();
    assert_eq!(window.before.start_unix_ns, 11_625_000_000);
    assert_eq!(window.after.start_unix_ns, 42_000_000_000);
    let swapped = reopened.with_swapped_sources([&before, &after]);
    let swapped_timeline = swapped.timeline.as_ref().unwrap();
    assert_eq!(
        [
            swapped_timeline.before_origin_unix_ns,
            swapped_timeline.after_origin_unix_ns
        ],
        [
            timeline.after_origin_unix_ns,
            timeline.before_origin_unix_ns
        ],
    );
    let clips = serde_json::to_value(&reopened.clip_history).unwrap();
    let swapped_clips = serde_json::to_value(&swapped.clip_history).unwrap();
    assert_ne!(clips[0]["before"], clips[0]["after"]);
    assert_eq!(swapped_clips[0]["before"], clips[0]["after"]);
    assert_eq!(swapped_clips[0]["after"], clips[0]["before"]);
    let restored = swapped.with_swapped_sources([&after, &before]);
    let mut restored_json = Vec::new();
    restored.write_json(&mut restored_json).unwrap();
    assert_eq!(restored_json, expected);
    let swapped_window = swapped
        .rescan_elapsed(
            [paths[1].clone(), paths[0].clone()],
            1_500_000_000..2_500_000_000,
        )
        .unwrap();
    assert_eq!(
        [swapped_window.before.packets, swapped_window.after.packets],
        [0, 1]
    );
    assert_eq!(
        swapped_window.window.as_ref().unwrap().before.start_unix_ns,
        42_000_000_000
    );
    assert_eq!(
        serde_json::to_value(&swapped_window.clip_history).unwrap(),
        swapped_clips
    );
    let elapsed = compare_excerpts(
        root.path(),
        "relocated pair",
        &[
            "--elapsed-ns",
            "1500000000:2500000000",
            "--output-file",
            "window.json",
        ],
    );
    assert!(elapsed.status.success(), "{elapsed:?}");
    let mut expected = Vec::new();
    scoped.write_json(&mut expected).unwrap();
    assert_eq!(fs::read(root.path().join("window.json")).unwrap(), expected);
    let nested = scoped
        .prepare_paired_excerpts(
            paths.clone(),
            None,
            [
                Some(window.before.start_unix_ns..window.before.end_unix_ns),
                Some(window.after.start_unix_ns..window.after.end_unix_ns),
            ],
        )
        .unwrap()
        .save(root.path())
        .unwrap();
    let [before, after] =
        PacketCaptureExcerptPair::open(nested.excerpts.map(|excerpt| excerpt.path)).unwrap();
    let nested = PacketCaptureComparison::new(&before, &after);
    assert_eq!(nested.after.packets, 0);
    assert_eq!(nested.clip_history.len(), 2);
    assert_eq!(
        nested.clip_history[0].to_string(),
        "Before Elapsed +1000000000 to +5000000000 ns · After Elapsed +2000000000 to +5000000000 ns"
    );
    assert_eq!(
        nested.clip_history[1].to_string(),
        "Elapsed +1500000000 to +2500000000 ns"
    );
    let timeline = nested.timeline.unwrap();
    assert_eq!(timeline.after_origin_unix_ns, Some(40_500_000_000));
    assert!(timeline.buckets.iter().all(|bucket| bucket.after.is_none()));

    let original_after = fs::read(&paths[1]).unwrap();
    let mut changed = original_after.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&paths[1], &changed).unwrap();
    let error = PacketCaptureExcerptPair::open(paths.clone())
        .err()
        .expect("same-size changes must fail verification");
    assert!(format!("{error:#}").contains("Opening the after capture: File SHA-256 differs"));
    let rejected = compare_excerpts(
        root.path(),
        "relocated pair",
        &[
            "--elapsed-ns",
            "1500000000:2500000000",
            "--output-file",
            "rejected.json",
        ],
    );
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr)
            .contains("Opening the after capture: File SHA-256 differs")
    );
    assert!(!root.path().join("rejected.json").exists());

    fs::write(&paths[1], original_after).unwrap();
    let manifest_path = relocated.join("w11term-packet-excerpts.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["after"]["origin_unix_ns"] = json!(i128::MAX.to_string());
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let error = PacketCaptureExcerptPair::open(paths)
        .err()
        .expect("impossible clocks must be rejected");
    assert!(format!("{error:#}").contains("clock origin is outside the timestamp range"));
}

#[test]
fn offline_excerpt_command_reads_legacy_folders_and_never_replaces_reports() {
    let root = tempfile::tempdir().unwrap();
    let pair = root.path().join("older excerpts");
    fs::create_dir(&pair).unwrap();
    fs::write(
        pair.join("before.pcap"),
        raw_capture_at([(10, 0, [1]), (12, 0, [2])]),
    )
    .unwrap();
    fs::write(
        pair.join("after.pcap"),
        raw_capture_at([(20, 0, [3]), (22, 0, [4])]),
    )
    .unwrap();
    let options = ["--elapsed-ns", "0:1000000000", "--format", "text"];
    let files = compare(&pair, "before.pcap", "after.pcap", &options);
    assert!(files.status.success(), "{files:?}");
    let legacy = compare_excerpts(root.path(), "older excerpts", &options);
    assert!(legacy.status.success(), "{legacy:?}");
    assert_eq!(legacy.stdout, files.stdout);

    let report = root.path().join("comparison.txt");
    fs::write(&report, b"existing report").unwrap();
    let existing = compare_excerpts(
        root.path(),
        "older excerpts",
        &["--format", "text", "--output-file", "comparison.txt"],
    );
    assert!(!existing.status.success());
    assert_eq!(fs::read(report).unwrap(), b"existing report");
}

fn raw_capture(packets: impl IntoIterator<Item = impl AsRef<[u8]>>) -> Vec<u8> {
    raw_capture_with_spacing(packets, 1)
}

fn raw_capture_with_spacing(
    packets: impl IntoIterator<Item = impl AsRef<[u8]>>,
    spacing_seconds: u32,
) -> Vec<u8> {
    raw_capture_at(
        packets
            .into_iter()
            .enumerate()
            .map(|(index, packet)| (10 + index as u32 * spacing_seconds, 0, packet)),
    )
}

fn raw_capture_at(packets: impl IntoIterator<Item = (u32, u32, impl AsRef<[u8]>)>) -> Vec<u8> {
    let mut bytes = classic_capture()[..24].to_vec();
    bytes[20] = 101;
    for (seconds, micros, packet) in packets {
        let packet = packet.as_ref();
        let size = packet.len() as u32;
        bytes.extend(
            [seconds, micros, size, size]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        bytes.extend(packet);
    }
    bytes
}

fn raw_transport_packet(protocol: u8, port: u16, reverse: bool) -> Vec<u8> {
    let mut packet = vec![0_u8; if protocol == 6 { 40 } else { 28 }];
    packet[0] = 0x45;
    packet[3] = packet.len() as u8;
    packet[9] = protocol;
    let mut endpoints = [([192, 0, 2, 1], port), ([192, 0, 2, 2], 443_u16)];
    if reverse {
        endpoints.swap(0, 1);
    }
    for (index, (address, port)) in endpoints.into_iter().enumerate() {
        let address_offset = 12 + index * 4;
        packet[address_offset..address_offset + 4].copy_from_slice(&address);
        let port_offset = 20 + index * 2;
        packet[port_offset..port_offset + 2].copy_from_slice(&port.to_be_bytes());
    }
    if protocol == 6 {
        packet[32] = 0x50;
    } else {
        packet[25] = 8;
    }
    packet
}

fn classic_capture() -> Vec<u8> {
    let mut bytes = vec![
        0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 64, 0, 0, 0, 1, 0, 0, 0,
    ];
    bytes.extend(
        [10_u32, 250_000, 4, 4]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    bytes.extend([0_u8; 4]);
    bytes.extend(
        [11_u32, 500_000, 2, 8]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    bytes.extend([0_u8; 2]);
    bytes
}

#[test]
fn verifies_renamed_captures_and_reports_distinct_size_and_checksum_mismatches() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let capture = root.join("copied capture.pcap");
    let report = root.join("capture report.json");
    let original = classic_capture();
    fs::write(&capture, &original).unwrap();
    let sha256 = capture_digest(&original);
    let mut recorded = json!({
        "schema_version": 1,
        "file_name": "original capture.pcap",
        "bytes": original.len(),
        "sha256": sha256.to_ascii_uppercase(),
        "reviewed": { "host": "test.example" }
    });
    let write_report =
        |value: &Value| fs::write(&report, serde_json::to_vec(value).unwrap()).unwrap();
    let verify = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                "verify-packet-capture-report",
                "copied capture.pcap",
                "capture report.json",
            ])
            .args(extra)
            .output()
            .unwrap()
    };
    let error = |extra: &[&str], expected: &str| {
        let output = verify(extra);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let reply: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(reply["ok"], false);
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply}"
        );
    };

    write_report(&recorded);
    let verified = verify(&[]);
    assert!(verified.status.success(), "{verified:?}");
    let reply: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["result"]["bytes"], original.len());
    assert_eq!(reply["result"]["sha256"], sha256);
    assert_eq!(reply["result"]["capture_path"], json!(capture));
    assert_eq!(reply["result"]["report_path"], json!(report));
    assert_eq!(reply["result"]["details"], Value::Null);
    assert!(reply["result"].get("settings_path").is_none());

    let output = root.join("settings to rerun.json");
    let export = ["--save-settings", "settings to rerun.json"];
    error(&export, "Packet capture report has no recorded settings");
    assert!(!output.exists());

    let options = json!({
        "interface": "lo", "filter": "udp and dst port 4321", "snap_length": 192,
        "seconds": 15, "max_mib": 1, "packet_limit": 3, "rotate_files": 2,
        "scratch_directory": "/dev/shm", "require_tmpfs": true
    });
    recorded["packets"] = json!(1);
    recorded["stop_reason"] = json!("stopped");
    recorded["diagnostics"] = json!([]);
    recorded["reviewed"] = json!({
        "host": "test.example", "user": "test", "port": 22,
        "host_key_fingerprint": "SHA256:fixture", "scratch_directory": "/dev/shm",
        "scratch_filesystem": "tmpfs", "tcpdump_arguments": ["-i", "lo"],
        "options": options
    });
    write_report(&recorded);

    let saved = verify(&export);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    assert_eq!(reply["result"]["settings_path"], json!(output));
    let settings = fs::read(&output).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&settings).unwrap(),
        json!({"schema_version": 1, "options": options})
    );
    error(&export, "Saving verified packet capture settings");
    assert_eq!(fs::read(&output).unwrap(), settings);

    let rejected = root.join("invalid settings.json");
    let reject_export = ["--save-settings", "invalid settings.json"];
    recorded["reviewed"]["options"]["seconds"] = json!(0);
    write_report(&recorded);
    assert!(verify(&[]).status.success());
    error(
        &reject_export,
        "Packet capture duration must be 1..=60 seconds",
    );
    assert!(!rejected.exists());
    recorded["reviewed"]["options"]["seconds"] = json!(15);
    write_report(&recorded);

    fs::write(&capture, &original[..original.len() - 1]).unwrap();
    error(&reject_export, "File byte count differs");
    let mut changed = original.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&capture, changed).unwrap();
    error(&reject_export, "Capture SHA-256 differs");
    assert!(!rejected.exists());

    recorded["schema_version"] = json!(2);
    write_report(&recorded);
    error(&[], "Unsupported packet capture report version");
    recorded["schema_version"] = json!(1);
    recorded["sha256"] = json!("bad digest");
    write_report(&recorded);
    error(&[], "Invalid packet capture report SHA-256");
    recorded["bytes"] = json!(65 * 1024 * 1024);
    write_report(&recorded);
    error(&[], "invalid byte count");
    fs::write(&report, vec![b' '; 256 * 1024 + 1]).unwrap();
    error(&[], "Packet capture report exceeds 256 KiB");
}

#[test]
fn creates_reusable_capture_settings_offline_and_preserves_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let save_settings = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(root)
            .env_remove("LOCALAPPDATA")
            .args([
                "save-packet-capture-settings",
                "--interface",
                "lo",
                "--filter",
                "udp and dst port 4321",
                "--tmpfs",
            ])
            .args(extra)
            .output()
            .unwrap()
    };

    let output = save_settings(&[]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({
            "schema_version": 1,
            "options": {
                "interface": "lo", "filter": "udp and dst port 4321", "snap_length": 192,
                "seconds": 15, "max_mib": 16, "packet_limit": null,
                "scratch_directory": "/dev/shm", "require_tmpfs": true
            }
        })
    );
    let file_name = "capture settings.json";
    let result = save_settings(&["--output-file", file_name]);
    assert!(result.status.success(), "{result:?}");
    let reply: Value = serde_json::from_slice(&result.stdout).unwrap();
    let path = Path::new(reply["result"]["path"].as_str().unwrap());
    assert_eq!(reply["ok"], true);
    assert_eq!(path, root.join(file_name));
    assert_eq!(fs::read(path).unwrap(), output.stdout);
    let loaded = w11term::control::PacketCaptureOptions::load_settings(path).unwrap();
    assert!(loaded.require_tmpfs);
    assert_eq!(loaded.filter, "udp and dst port 4321");

    let collision = save_settings(&["--seconds", "20", "--output-file", file_name]);
    assert!(!collision.status.success());
    assert!(collision.stdout.is_empty());
    assert_eq!(fs::read(path).unwrap(), output.stdout);
    for bad in [&["--seconds", "61"][..], &["--pane", "7"], &["--tmpfs"]] {
        let output = save_settings(&[bad, &["--output-file", "invalid.json"]].concat());
        assert!(!output.status.success(), "{bad:?}: {output:?}");
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["ok"], false);
        assert!(!root.join("invalid.json").exists());
    }
}

#[test]
fn inspects_offline_and_writes_the_same_report_to_a_new_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let input = "saved capture.pcap";
    fs::write(root.join(input), classic_capture()).unwrap();
    let output = inspect(root, input, &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    let mut report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let timeline = report.as_object_mut().unwrap().remove("timeline").unwrap();
    assert_eq!(timeline["start_unix_ns"], "10223616000");
    assert_eq!(timeline["bucket_width_ns"], "32768000");
    let buckets = timeline["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 39);
    assert_eq!(buckets[0], json!({"packets": 1, "captured_bytes": 4}));
    assert_eq!(buckets[1], json!({"packets": 0, "captured_bytes": 0}));
    assert_eq!(buckets[38], json!({"packets": 1, "captured_bytes": 2}));
    assert_eq!(
        report,
        json!({
            "schema_version": 1,
            "format": "pcap",
            "file_name": input,
            "file_bytes": 62,
            "packets": 2,
            "captured_bytes": 6,
            "original_bytes": 12,
            "truncated_packets": 1,
            "timestamped_packets": 2,
            "timestamp_span_ns": "1250000000",
            "ip_conversations": {
                "tracked_pairs": 0,
                "unclassified_packets": 2,
                "untracked_packets": 0,
                "top": []
            },
            "ip_protocols": {
                "by_number": {},
                "unclassified_packets": 2,
                "unresolved_protocol_packets": 0,
                "fragmented_packets": 0,
                "tcp_flags": {"decoded_headers": 0, "syn_without_ack": 0, "syn_ack": 0, "rst": 0, "fin": 0}
            },
            "transport_conversations": {
                "tracked_pairs": 0,
                "packets_without_ports": 0,
                "untracked_packets": 0,
                "top": []
            },
            "interfaces": 1,
            "interface_details": [{
                "section": null,
                "interface_id": 0,
                "name": null,
                "link_type": 1,
                "snap_length": 64,
                "capture_statistics": null,
                "packets": 2,
                "captured_bytes": 6,
                "original_bytes": 12,
                "truncated_packets": 1,
                "timestamped_packets": 2,
                "timestamp_span_ns": "1250000000"
            }],
            "link_types": [1],
            "complete": true,
            "issue": null
        })
    );

    let filename = "packet report.json";
    let saved = inspect(root, input, &["--output-file", filename]);
    assert!(saved.status.success(), "{saved:?}");
    let reply: Value = serde_json::from_slice(&saved.stdout).unwrap();
    let reported = Path::new(reply["result"]["path"].as_str().unwrap());
    assert!(reported.is_absolute());
    assert_eq!(reported.file_name().unwrap(), filename);
    assert_eq!(fs::read(root.join(filename)).unwrap(), output.stdout);
    let collision = inspect(root, input, &["--output-file", filename]);
    assert!(!collision.status.success());
    assert!(collision.stdout.is_empty());
    assert_eq!(fs::read(root.join(filename)).unwrap(), output.stdout);
}

#[test]
fn lists_and_filters_ranked_conversations_beyond_the_top_ten() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let file = "many conversations.pcap";
    let mut tcp = raw_transport_packet(6, 49116, false);
    tcp[19] = 16;
    let frames = (2..=16)
        .map(|host| {
            let mut frame = raw_transport_packet(17, 49100 + u16::from(host), false);
            frame[19] = host;
            frame
        })
        .chain([tcp]);
    fs::write(root.join(file), raw_capture(frames)).unwrap();

    let default = inspect(root, file, &[]);
    assert!(default.status.success(), "{default:?}");
    let default: Value = serde_json::from_slice(&default.stdout).unwrap();
    assert!(default.get("conversation_results").is_none());
    assert_eq!(
        default["ip_conversations"]["top"].as_array().unwrap().len(),
        10
    );
    assert_eq!(
        default["transport_conversations"]["top"]
            .as_array()
            .unwrap()
            .len(),
        10
    );

    let all = inspect(root, file, &["--all-conversations"]);
    assert!(all.status.success(), "{all:?}");
    let mut all: Value = serde_json::from_slice(&all.stdout).unwrap();
    let results = all
        .as_object_mut()
        .unwrap()
        .remove("conversation_results")
        .unwrap();
    assert_eq!(all, default);
    let ip = results["ip"].as_array().unwrap();
    let transport = results["transport"].as_array().unwrap();
    assert_eq!(ip.len(), 15);
    assert_eq!(transport.len(), 16);
    assert_eq!(
        &ip[..10],
        default["ip_conversations"]["top"].as_array().unwrap()
    );
    assert_eq!(
        &transport[..10],
        default["transport_conversations"]["top"]
            .as_array()
            .unwrap()
    );
    let udp = transport.last().unwrap();
    assert_eq!(udp["protocol"], 17);
    assert_eq!(udp["a"], "192.0.2.1:49116");
    assert_eq!(udp["b"], "192.0.2.16:443");

    let query = "UDP 192.0.2.16/32 :49116";
    let filtered = inspect(root, file, &["--filter-conversations", query]);
    assert!(filtered.status.success(), "{filtered:?}");
    let result: Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert_eq!(
        result["conversation_results"],
        json!({"ip": [], "transport": [udp]})
    );
    let output = inspect(
        root,
        file,
        &[
            "--filter-conversations",
            query,
            "--output-file",
            "matches.json",
        ],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read(root.join("matches.json")).unwrap(),
        filtered.stdout
    );

    let address = inspect(root, file, &["--filter-conversations", "192.0.2.16"]);
    assert!(address.status.success(), "{address:?}");
    let report: Value = serde_json::from_slice(&address.stdout).unwrap();
    assert_eq!(
        report["conversation_results"]["ip"][0]["a_to_b"]["packets"],
        2
    );
    assert_eq!(
        report["conversation_results"]["transport"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let empty = inspect(root, file, &["--filter-conversations", "203.0.113.0/24"]);
    assert!(empty.status.success(), "{empty:?}");
    let empty: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(
        empty["conversation_results"],
        json!({"ip": [], "transport": []})
    );

    let conflicting = inspect(
        root,
        file,
        &["--all-conversations", "--filter-conversations", query],
    );
    assert!(!conflicting.status.success());
    assert!(conflicting.stdout.is_empty());
}

#[test]
fn saves_exact_classic_records_inside_the_elapsed_bounds_without_replacing_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let source = classic_capture();
    fs::write(root.join("original.pcap"), &source).unwrap();
    let output = clip(
        root,
        "original.pcap",
        "1250000000:1250000001",
        "excerpt.pcap",
    );
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["result"]["packets"], 1);
    let expected = [&source[..24], &source[44..]].concat();
    assert_eq!(fs::read(root.join("excerpt.pcap")).unwrap(), expected);
    let output = inspect(root, "excerpt.pcap", &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["complete"], true);
    assert_eq!(report["truncated_packets"], 1);
    assert_eq!(report["captured_bytes"], 2);

    let duplicate = clip(root, "original.pcap", "0:1", "excerpt.pcap");
    assert!(!duplicate.status.success());
    assert_eq!(fs::read(root.join("excerpt.pcap")).unwrap(), expected);
    let empty = clip(root, "original.pcap", "1:1250000000", "empty.pcap");
    assert!(!empty.status.success());
    assert!(!root.join("empty.pcap").exists());
    fs::write(root.join("partial.pcap"), &source[..source.len() - 1]).unwrap();
    let partial = clip(root, "partial.pcap", "0:1", "failed.pcap");
    assert!(!partial.status.success());
    assert!(!root.join("failed.pcap").exists());
    assert_eq!(fs::read(root.join("original.pcap")).unwrap(), source);
}

#[test]
fn saves_bidirectional_conversations_and_uses_the_source_clock_for_combined_filters() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut unrelated = raw_transport_packet(17, 49152, false);
    unrelated[19] = 3;
    let forward = raw_transport_packet(17, 49152, false);
    let reverse = raw_transport_packet(17, 49152, true);
    let tcp = raw_transport_packet(6, 49152, false);
    let other_port = raw_transport_packet(17, 49153, false);
    let src = raw_capture_at([
        (10, 0, &unrelated),
        (11, 0, &forward),
        (11, 500_000, &tcp),
        (12, 0, &reverse),
        (12, 500_000, &other_port),
        (13, 1_000_000, &forward),
    ]);
    fs::write(root.join("source.pcap"), src).unwrap();
    let pair = ["--udp-pair", "192.0.2.2:443,192.0.2.1:49152"];
    let output = clip_with(root, "source.pcap", "pair.pcap", &pair);
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["result"]["packets"], 3);
    assert_eq!(
        fs::read(root.join("pair.pcap")).unwrap(),
        raw_capture_at([
            (11, 0, &forward),
            (12, 0, &reverse),
            (13, 1_000_000, &forward),
        ])
    );
    let output = clip_with(
        root,
        "source.pcap",
        "window.pcap",
        &[pair[0], pair[1], "--elapsed-ns", "1000000000:2000000000"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read(root.join("window.pcap")).unwrap(),
        raw_capture_at([(11, 0, &forward)])
    );

    let output = clip_with(
        root,
        "source.pcap",
        "ip.pcap",
        &["--ip-pair", "192.0.2.1,192.0.2.2"],
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read(root.join("ip.pcap")).unwrap(),
        raw_capture_at([
            (11, 0, &forward),
            (11, 500_000, &tcp),
            (12, 0, &reverse),
            (12, 500_000, &other_port),
            (13, 1_000_000, &forward),
        ])
    );

    let empty = clip_with(
        root,
        "source.pcap",
        "empty.pcap",
        &["--tcp-pair", pair[1], "--elapsed-ns", "0:1"],
    );
    assert!(!empty.status.success());
    assert!(!root.join("empty.pcap").exists());
    let invalid = clip_with(
        root,
        "source.pcap",
        "invalid.pcap",
        &["--ip-pair", "192.0.2.1,::1"],
    );
    assert!(!invalid.status.success());
    assert!(!root.join("invalid.pcap").exists());
}

#[test]
fn reports_a_partial_capture_and_rejects_an_unrecognized_file() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let input = "partial.pcap";
    let mut bytes = classic_capture();
    bytes.pop();
    fs::write(root.join(input), bytes).unwrap();
    let output = inspect(root, input, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["complete"], false);
    assert_eq!(report["packets"], 1);
    assert_eq!(report["timestamp_span_ns"], "0");
    assert_eq!(
        report["timeline"]["buckets"],
        json!([{"packets": 1, "captured_bytes": 4}])
    );
    assert!(report["issue"].as_str().unwrap().contains("incomplete"));

    let input = "empty.pcap";
    fs::write(root.join(input), &classic_capture()[..24]).unwrap();
    let empty = inspect(root, input, &[]);
    assert!(empty.status.success(), "{empty:?}");
    let report: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(report["complete"], true);
    assert!(report["timeline"].is_null());

    let input = "not a capture.pcap";
    fs::write(root.join(input), b"not a capture file").unwrap();
    let invalid = inspect(root, input, &["--output-file", "invalid.json"]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    let reply: Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert_eq!(reply["ok"], false);
    assert!(reply["error"].as_str().unwrap().contains("PCAP or PCAPNG"));
    assert!(!root.join("invalid.json").exists());
}

#[test]
fn compares_beyond_the_ranked_summary_and_keeps_direction_only_changes() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "before.pcap";
    let after = "after.pcap";
    fs::write(
        root.join(before),
        raw_ip_capture((1..=12).map(|peer| (0, peer))),
    )
    .unwrap();
    let mut after_bytes = raw_ip_capture((1..=11).map(|peer| (0, peer)).chain([(12, 0), (0, 13)]));
    fs::write(root.join(after), &after_bytes).unwrap();
    let output = compare(root, before, after, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["before"]["file_name"], before);
    assert_eq!(report["after"]["file_name"], after);
    assert_eq!(report["before"]["timestamp_span_ns"], "11000000000");
    assert_eq!(
        report["totals_delta"],
        json!({"packets": 1, "captured_bytes": 20, "original_bytes": 20, "truncated_packets": 0})
    );
    let changes = report["conversation_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["b"], "0.0.0.13");
    assert_eq!(changes[0]["before"]["a_to_b"]["packets"], 0);
    assert_eq!(changes[0]["delta"]["captured_bytes"], 20);
    assert_eq!(changes[1]["b"], "0.0.0.12");
    assert_eq!(changes[1]["before"]["a_to_b"]["packets"], 1);
    assert_eq!(changes[1]["after"]["b_to_a"]["packets"], 1);
    assert_eq!(changes[1]["delta"]["captured_bytes"], 0);

    let saved = compare(root, before, after, &["--output-file", "comparison.json"]);
    assert!(saved.status.success(), "{saved:?}");
    assert_eq!(
        fs::read(root.join("comparison.json")).unwrap(),
        output.stdout
    );
    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = std::str::from_utf8(&text.stdout).unwrap();
    assert!(text.contains("Before · before.pcap · PCAP"));
    assert!(text.contains("After · after.pcap · PCAP"));
    assert!(text.contains("Timestamp span 11000000000 ns · 12 of 12 packets timestamped"));
    assert!(text.contains("Capture change · +1 packets · +20 captured bytes · +0 truncated"));
    assert!(text.contains("IP conversation changes · 2"));
    assert!(text.contains(
        "0.0.0.0 ↔ 0.0.0.12\nBefore · A to B 1 packets, 20 bytes · B to A 0 packets, 0 bytes"
    ));
    assert!(!text.contains(root.to_string_lossy().as_ref()));
    let collision = compare(
        root,
        before,
        after,
        &["--format", "text", "--output-file", "comparison.json"],
    );
    assert!(!collision.status.success());
    assert_eq!(
        fs::read(root.join("comparison.json")).unwrap(),
        output.stdout
    );
    let invalid = compare(root, before, after, &["--format", "csv"]);
    assert!(!invalid.status.success());
    assert!(invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("--format requires json or text"));
    after_bytes.pop();
    fs::write(root.join(after), after_bytes).unwrap();
    let partial = compare(root, before, after, &[]);
    assert!(partial.status.success(), "{partial:?}");
    let report: Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(report["after"]["complete"], false);
    assert!(report["totals_delta"].is_null());
    assert_eq!(report["conversation_changes"][0]["b"], "0.0.0.12");
    assert!(report["conversation_changes"][0]["delta"].is_null());
    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Partial scan · The pcap packet is incomplete or invalid"));
    assert!(text.contains("Capture deltas unavailable for a partial scan"));
    assert!(text.contains("Change · Unavailable"));
}

#[test]
fn a_pair_missing_after_the_tracking_limit_has_unknown_coverage() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "many.pcap";
    let after = "one.pcap";
    fs::write(
        root.join(before),
        raw_ip_capture((1..=4097).map(|peer| (0, peer))),
    )
    .unwrap();
    fs::write(root.join(after), raw_ip_capture([(0, 4097)])).unwrap();
    let output = compare(root, before, after, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["before"]["untracked_packets"], 1);
    let changes = report["conversation_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 4097);
    let unknown = changes.last().unwrap();
    assert_eq!(unknown["b"], "0.0.16.1");
    assert!(unknown["before"].is_null());
    assert!(unknown["delta"].is_null());
    assert_eq!(unknown["after"]["a_to_b"]["packets"], 1);
    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("IP conversation changes · 4097"));
    assert!(text.contains("0.0.0.0 ↔ 0.0.16.1\nBefore · Pair coverage unavailable"));
}

#[test]
fn compares_transport_pairs_beyond_the_ranked_summary_and_keeps_protocols_distinct() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "baseline.pcap";
    let after = "current.pcap";
    fs::write(
        root.join(before),
        raw_capture((1001..=1012).map(|port| raw_transport_packet(17, port, false))),
    )
    .unwrap();
    fs::write(
        root.join(after),
        raw_capture(
            (1001..=1012)
                .map(|port| raw_transport_packet(17, port, port == 1012))
                .chain([raw_transport_packet(6, 1012, false)]),
        ),
    )
    .unwrap();

    let output = compare(root, before, after, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let changes = report["transport_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    let tcp = &changes[0];
    let udp = &changes[1];
    assert_eq!(tcp["protocol"], 6);
    assert_eq!(udp["protocol"], 17);
    assert_eq!(tcp["a"], "192.0.2.1:1012");
    assert_eq!(tcp["a"], udp["a"]);
    assert_eq!(tcp["b"], "192.0.2.2:443");
    assert_eq!(tcp["b"], udp["b"]);
    assert_eq!(tcp["before"]["a_to_b"]["packets"], 0);
    assert_eq!(tcp["delta"], json!({"packets": 1, "captured_bytes": 40}));
    assert_eq!(udp["before"]["a_to_b"]["packets"], 1);
    assert_eq!(udp["after"]["a_to_b"]["packets"], 0);
    assert_eq!(udp["after"]["b_to_a"]["packets"], 1);
    assert_eq!(udp["delta"], json!({"packets": 0, "captured_bytes": 0}));
    assert_eq!(report["conversation_changes"][0]["a"], "192.0.2.1");
    assert!(report["conversation_changes"][0].get("protocol").is_none());

    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("TCP and UDP conversation changes · 2"));
    assert!(text.contains("TCP · 192.0.2.1:1012 ↔ 192.0.2.2:443"));
    assert!(text.contains(
        "UDP · 192.0.2.1:1012 ↔ 192.0.2.2:443\nBefore · A to B 1 packets, 28 bytes · B to A 0 packets, 0 bytes\nAfter · A to B 0 packets, 0 bytes · B to A 1 packets, 28 bytes"
    ));
}

#[test]
fn aligns_packet_timelines_with_distinct_origins_and_preserves_empty_or_uncovered_intervals() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "baseline.pcap";
    let after = "current.pcap";
    let frame = raw_transport_packet(17, 1012, false);
    let capture_at = |times: [(u32, u32); 3]| {
        raw_capture_at(times.map(|(seconds, micros)| (seconds, micros, &frame)))
    };
    fs::write(
        root.join(before),
        capture_at([(1100, 0), (1099, 999_999), (1101, 0)]),
    )
    .unwrap();
    fs::write(
        root.join(after),
        capture_at([(2100, 320), (2100, 321), (2102, 320)]),
    )
    .unwrap();
    let output = compare(root, before, after, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let timeline = &report["timeline"];
    assert_eq!(timeline["before_origin_unix_ns"], "1100000000000");
    assert_eq!(timeline["after_origin_unix_ns"], "2100000320000");
    assert_eq!(timeline["start_offset_ns"], "-32768000");
    assert_eq!(timeline["bucket_width_ns"], "32768000");
    let bins = timeline["buckets"].as_array().unwrap();
    assert_eq!(bins.len(), 63);
    let bucket = |packets| json!({"packets": packets, "captured_bytes": packets * 28});
    assert_eq!(bins[0], json!({"before": bucket(1), "after": null}));
    assert_eq!(bins[1], json!({"before": bucket(1), "after": bucket(2)}));
    assert_eq!(bins[2], json!({"before": bucket(0), "after": bucket(0)}));
    assert_eq!(bins[31], json!({"before": bucket(1), "after": bucket(0)}));
    assert_eq!(bins[32], json!({"before": null, "after": bucket(0)}));
    assert_eq!(bins[62], json!({"before": null, "after": bucket(1)}));
    for side in ["before", "after"] {
        assert_eq!(
            bins.iter()
                .filter_map(|bin| bin[side]["packets"].as_u64())
                .sum::<u64>(),
            3
        );
        assert_eq!(
            bins.iter()
                .filter_map(|bin| bin[side]["captured_bytes"].as_u64())
                .sum::<u64>(),
            84
        );
    }

    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Elapsed packet timeline · 32768000 ns per interval"));
    assert!(text.contains(
        "-32768000 ns · Before 1 packets, 28 captured bytes · After outside timestamped coverage"
    ));
    assert!(text.contains(
        "+0 ns · Before 1 packets, 28 captured bytes · After 2 packets, 56 captured bytes"
    ));

    let untimed = "untimed.pcap";
    fs::write(
        root.join(untimed),
        raw_capture_at([(2100, 1_000_000, &frame)]),
    )
    .unwrap();
    let output = compare(root, before, untimed, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["after"]["packets"], 1);
    assert_eq!(report["after"]["timestamped_packets"], 0);
    assert!(report["timeline"]["after_origin_unix_ns"].is_null());
    assert!(
        report["timeline"]["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|bin| bin["after"].is_null())
    );
}

#[test]
fn compares_average_rates_over_the_full_window_and_reports_rate_only_conversations() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "baseline.pcap";
    let after = "current.pcap";
    let flows = || [1012, 1012, 1013].map(|port| raw_transport_packet(17, port, false));
    fs::write(root.join(before), raw_capture(flows())).unwrap();
    let read_report = |spacing| {
        fs::write(root.join(after), raw_capture_with_spacing(flows(), spacing)).unwrap();
        let output = compare(root, before, after, &[]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = read_report(2);
    assert_eq!(report["totals_delta"]["packets"], 0);
    assert_eq!(
        report["average_rates"],
        json!({
            "before": {"packets_per_second": 1.5, "captured_bytes_per_second": 42.0, "original_bytes_per_second": 42.0},
            "after": {"packets_per_second": 0.75, "captured_bytes_per_second": 21.0, "original_bytes_per_second": 21.0},
            "delta": {"packets_per_second": -0.75, "captured_bytes_per_second": -21.0, "original_bytes_per_second": -21.0}
        })
    );
    assert_eq!(report["conversation_changes"], json!([]));
    assert_eq!(report["transport_changes"], json!([]));
    let ip = &report["rate_only_changes"]["ip_conversations"][0];
    assert_eq!(
        ip["average_rates"]["delta"],
        json!({"packets_per_second": -0.75, "captured_bytes_per_second": -21.0})
    );
    let pairs = report["rate_only_changes"]["transport_conversations"]
        .as_array()
        .unwrap();
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0]["a"], "192.0.2.1:1012");
    assert_eq!(
        pairs[0]["average_rates"]["delta"],
        json!({"packets_per_second": -0.5, "captured_bytes_per_second": -14.0})
    );
    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Average change · -0.750 packets/s, -21.000 captured bytes/s"));
    assert!(text.contains("TCP and UDP conversations with rate-only changes · 2"));

    let same = read_report(1);
    assert_eq!(same["rate_only_changes"]["ip_conversations"], json!([]));
    assert_eq!(
        same["rate_only_changes"]["transport_conversations"],
        json!([])
    );
    let zero_span = read_report(0);
    assert_eq!(zero_span["after"]["timestamp_span_ns"], "0");
    assert_eq!(
        zero_span["average_rates"]["before"]["packets_per_second"],
        1.5
    );
    assert!(zero_span["average_rates"]["after"].is_null());
    assert!(zero_span["average_rates"]["delta"].is_null());
    assert_eq!(
        zero_span["rate_only_changes"]["transport_conversations"],
        json!([])
    );
}

#[test]
fn compares_recorded_packet_lengths_across_different_snap_lengths() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "short.pcap";
    let after = "full.pcapng";
    let mut pcap = classic_capture()[..24].to_vec();
    pcap[16..20].copy_from_slice(&4_u32.to_le_bytes());
    for (seconds, fraction, original) in [(10_u32, 250_000, 4), (11, 500_000, 8)] {
        pcap.extend(
            [seconds, fraction, 4, original]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        pcap.extend([0; 4]);
    }
    fs::write(root.join(before), pcap).unwrap();

    let mut pcapng: Vec<_> = [
        0x0A0D0D0A_u32,
        28,
        0x1A2B3C4D,
        1,
        u32::MAX,
        u32::MAX,
        28,
        1,
        20,
        1,
        64,
        20,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    // Preserve all the data. The first record has a legacy length below its captured length.
    for (timestamp, captured, original) in [(10_250_000_u32, 4_u32, 3_u32), (11_500_000, 8, 8)] {
        let block_bytes = 32 + captured;
        pcapng.extend(
            [6, block_bytes, 0, 0, timestamp, captured, original]
                .into_iter()
                .flat_map(u32::to_le_bytes),
        );
        pcapng.extend(std::iter::repeat_n(0, captured as usize));
        pcapng.extend(block_bytes.to_le_bytes());
    }
    fs::write(root.join(after), pcapng).unwrap();

    let whole = compare(root, before, after, &[]);
    assert!(whole.status.success(), "{whole:?}");
    let report: Value = serde_json::from_slice(&whole.stdout).unwrap();
    assert_eq!(report["before"]["original_bytes"], 12);
    assert_eq!(report["after"]["original_bytes"], 12);
    assert_eq!(
        report["totals_delta"],
        json!({"packets": 0, "captured_bytes": 4, "original_bytes": 0, "truncated_packets": -1})
    );
    let delta = &report["average_rates"]["delta"];
    assert_eq!(delta["captured_bytes_per_second"], 3.2);
    assert_eq!(delta["original_bytes_per_second"], 0.0);
    assert_eq!(
        report["average_rates"]["after"]["original_bytes_per_second"],
        9.6
    );

    let interval = compare(
        root,
        before,
        after,
        &["--elapsed-ns", "1250000000:1250000001"],
    );
    assert!(interval.status.success(), "{interval:?}");
    let report: Value = serde_json::from_slice(&interval.stdout).unwrap();
    assert_eq!(report["before"]["original_bytes"], 8);
    assert_eq!(report["after"]["original_bytes"], 8);
    assert_eq!(
        report["average_rates"]["before"]["original_bytes_per_second"],
        8e9
    );
    assert_eq!(
        report["average_rates"]["delta"]["original_bytes_per_second"],
        0.0
    );
}

#[test]
fn compares_only_packets_in_the_half_open_elapsed_window() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "baseline.pcap";
    let after = "current.pcap";
    let udp = raw_transport_packet(17, 1012, false);
    let tcp = raw_transport_packet(6, 1012, false);
    let other = raw_transport_packet(17, 64200, false);
    fs::write(
        root.join(before),
        raw_capture_at([(11, 0, &other), (12, 0, &udp), (13, 0, &other)]),
    )
    .unwrap();
    let mut frames = vec![
        (21, 5, &other),
        (22, 5, &udp),
        (22, 10, &tcp),
        (23, 5, &other),
    ];
    fs::write(root.join(after), raw_capture_at(frames.iter().copied())).unwrap();
    let options = ["--elapsed-ns", "1000000000:2000000000"];
    let report_for = |options: &[&str]| {
        let output = compare(root, before, after, options);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = report_for(&options);
    assert_eq!(report["window"]["start_offset_ns"], "1000000000");
    assert_eq!(report["window"]["end_offset_ns"], "2000000000");
    assert_eq!(report["window"]["before"]["start_unix_ns"], "12000000000");
    assert_eq!(report["window"]["before"]["end_unix_ns"], "13000000000");
    assert_eq!(report["window"]["after"]["start_unix_ns"], "22000005000");
    assert_eq!(report["window"]["after"]["span_covers_window"], true);
    assert_eq!(report["before"]["packets"], 1);
    assert_eq!(report["after"]["packets"], 2);
    assert_eq!(report["totals_delta"]["packets"], 1);
    assert_eq!(
        report["average_rates"]["after"]["captured_bytes_per_second"],
        68.0
    );
    assert_eq!(report["protocol_changes"][0]["number"], 6);
    let changes = report["transport_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0]["protocol"], 6);
    assert_eq!(changes[0]["a"], "192.0.2.1:1012");
    assert_eq!(changes[0]["delta"]["captured_bytes"], 40);
    assert_eq!(
        changes[0]["average_rates"]["before"]["packets_per_second"],
        0.0
    );

    let text = compare(
        root,
        before,
        after,
        &["--elapsed-ns", "1000000000:2000000000", "--format", "text"],
    );
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("Elapsed interval · +1000000000 to +2000000000 ns"));
    assert!(text.contains("Average rates over the selected elapsed interval"));

    let uncovered = report_for(&["--elapsed-ns", "1000000000:3000000000"]);
    assert_eq!(uncovered["window"]["after"]["span_covers_window"], false);
    assert!(uncovered["totals_delta"].is_null());
    assert!(uncovered["transport_changes"][0]["delta"].is_null());

    frames.push((24, 1_000_000, &tcp));
    fs::write(root.join(after), raw_capture_at(frames)).unwrap();
    let untimed = report_for(&options);
    assert_eq!(untimed["window"]["after"]["untimestamped_packets"], 1);
    assert_eq!(untimed["after"]["packets"], 2);
    assert!(untimed["totals_delta"].is_null());
    assert!(untimed["average_rates"]["after"].is_null());
    assert!(untimed["transport_changes"][0]["delta"].is_null());
    for range in [
        "1:1",
        "1",
        "1:2:3",
        "0:170141183460469231731687303715884105727",
    ] {
        let invalid = compare(root, before, after, &["--elapsed-ns", range]);
        assert!(!invalid.status.success(), "{range}: {invalid:?}");
        assert!(invalid.stdout.is_empty());
    }
}

#[test]
fn tracking_limit_keeps_observed_transport_deltas_but_cannot_prove_missing_pairs() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "many.pcap";
    let after = "two.pcap";
    fs::write(
        root.join(before),
        raw_capture((1..=4097).map(|port| raw_transport_packet(17, port, false))),
    )
    .unwrap();
    fs::write(
        root.join(after),
        raw_capture([
            raw_transport_packet(17, 1, true),
            raw_transport_packet(17, 4097, false),
        ]),
    )
    .unwrap();
    let output = compare(root, before, after, &[]);
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["before"]["transport_untracked_packets"], 1);
    let changes = report["transport_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 4097);
    let tracked = &changes[4095];
    assert_eq!(tracked["a"], "192.0.2.1:1");
    assert_eq!(tracked["delta"], json!({"packets": 0, "captured_bytes": 0}));
    let untracked = changes.last().unwrap();
    assert_eq!(untracked["a"], "192.0.2.1:4097");
    assert!(untracked["before"].is_null());
    assert!(untracked["delta"].is_null());
    assert_eq!(untracked["after"]["a_to_b"]["packets"], 1);
}

#[test]
fn compares_protocols_and_withholds_tcp_flag_deltas_when_headers_are_unavailable() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let before = "before.pcap";
    let after = "after.pcap";
    let tcp = |flags| {
        let mut packet = [0_u8; 40];
        packet[0] = 0x45;
        packet[3] = 40;
        packet[9] = 6;
        packet[32] = 0x50;
        packet[33] = flags;
        packet
    };
    let mut udp = [0_u8; 28];
    udp[..4].copy_from_slice(&[0x45, 0, 0, 28]);
    udp[9] = 17;
    udp[25] = 8;
    fs::write(root.join(before), raw_capture([tcp(0x02), tcp(0x12)])).unwrap();
    let mut packets: Vec<_> = [tcp(0x02), tcp(0x04), tcp(0x04)].map(Vec::from).into();
    packets.push(udp.to_vec());
    let complete = raw_capture(&packets);
    fs::write(root.join(after), &complete).unwrap();
    let inspect = || {
        let output = compare(root, before, after, &[]);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let report = inspect();
    assert_eq!(
        report["protocol_changes"],
        json!([
            {"number": 6, "before": {"packets": 2, "captured_bytes": 80},
             "after": {"packets": 3, "captured_bytes": 120}, "delta": {"packets": 1, "captured_bytes": 40}},
            {"number": 17, "before": {"packets": 0, "captured_bytes": 0},
             "after": {"packets": 1, "captured_bytes": 28}, "delta": {"packets": 1, "captured_bytes": 28}}
        ])
    );
    assert_eq!(
        report["tcp_flag_comparison"]["delta"],
        json!({
            "syn_without_ack": 0, "syn_ack": -1, "rst": 2, "fin": 0
        })
    );
    let text = compare(root, before, after, &["--format", "text"]);
    assert!(text.status.success(), "{text:?}");
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .contains("RST · Before 0 · After 2 · Change +2")
    );

    packets[2][7] = 1; // The second reset is in a later fragment.
    fs::write(root.join(after), raw_capture(&packets)).unwrap();
    let report = inspect();
    assert_eq!(report["after"]["fragmented_packets"], 1);
    assert_eq!(report["tcp_flag_comparison"]["after"]["decoded_headers"], 2);
    assert_eq!(report["tcp_flag_comparison"]["after"]["rst"], 1);
    assert!(report["tcp_flag_comparison"]["delta"].is_null());
    assert_eq!(report["protocol_changes"][0]["delta"]["captured_bytes"], 40);
    assert_eq!(report["after"]["packets_without_ports"], 1);
    let udp = &report["transport_changes"][0];
    assert_eq!(udp["protocol"], 17);
    assert_eq!(udp["after"]["a_to_b"]["packets"], 1);
    assert!(udp["delta"].is_null());
    assert_eq!(udp["average_rates"]["before"]["packets_per_second"], 0.0);
    assert!(udp["average_rates"]["after"].is_null());
    assert!(udp["average_rates"]["delta"].is_null());
    assert!(report["average_rates"]["after"].is_object());

    packets[2][7] = 0;
    let mut unresolved_v6 = vec![0_u8; 40];
    unresolved_v6[0] = 0x60;
    unresolved_v6[5] = 8;
    unresolved_v6[6] = 60;
    packets.push(unresolved_v6);
    fs::write(root.join(after), raw_capture(&packets)).unwrap();
    let report = inspect();
    assert_eq!(report["after"]["unresolved_protocol_packets"], 1);
    assert_eq!(report["tcp_flag_comparison"]["after"]["decoded_headers"], 3);
    assert!(report["tcp_flag_comparison"]["delta"].is_null());
    assert_eq!(report["after"]["packets_without_ports"], 0);
    assert!(report["transport_changes"][0]["delta"].is_null());

    fs::write(root.join(after), &complete[..complete.len() - 1]).unwrap();
    let report = inspect();
    assert_eq!(report["after"]["complete"], false);
    assert_eq!(report["protocol_changes"][0]["before"]["packets"], 2);
    assert_eq!(report["protocol_changes"][0]["after"]["packets"], 3);
    assert!(report["protocol_changes"][0]["delta"].is_null());
    assert!(report["tcp_flag_comparison"]["delta"].is_null());
}
