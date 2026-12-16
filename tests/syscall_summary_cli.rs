use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn inspect(directory: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
        .current_dir(directory)
        .env_remove("LOCALAPPDATA")
        .args([
            "inspect-syscall-trace",
            "--trace",
            "work.42",
            "--trace",
            "work.43",
        ])
        .args(options)
        .output()
        .unwrap()
}

fn report(output: &Output) -> Value {
    report_with_code(output, 0)
}

fn report_with_code(output: &Output, code: i32) -> Value {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

fn percentiles(row: &Value) -> [&Value; 3] {
    ["p50_duration_ns", "p95_duration_ns", "p99_duration_ns"].map(|field| row.get(field).unwrap())
}

#[test]
fn syscall_percentiles_use_nearest_ranks_of_timed_calls_in_the_selected_processes() {
    use std::fmt::Write;

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    // One second-long outlier, descending microsecond timings, then two calls
    // without a duration. Neither untimed call contributes to the ranks.
    let mut trace = String::from("1700000000.000000 read(3, \"x\", 1) = 1 <1.000000>\n");
    for index in 1..=99 {
        let us = 100 - index;
        writeln!(
            trace,
            "1700000001.{index:06} read(3, \"x\", 1) = 1 <0.{us:06}>"
        )
        .unwrap();
    }
    trace.push_str("1700000001.000100 read(3, \"x\", 1) = 1\n");
    trace.push_str("1700000001.000101 read(3,  <unfinished ...>\n");
    fs::write(path.join("work.42"), trace).unwrap();
    fs::write(
        path.join("work.43"),
        "1700000000.000000 read(3, \"y\", 1) = 1 <0.500000>\n",
    )
    .unwrap();

    let scoped = report(&inspect(path, &["--pid", "42"]));
    let read = &scoped["syscalls"][0];
    assert_eq!(read["syscall"], "read");
    assert_eq!(read["calls"], 102);
    assert_eq!(read["incomplete_calls"], 1);
    assert_eq!(read["timed_calls"], 100);
    assert_eq!(percentiles(read), ["50000", "95000", "99000"]);
    assert_eq!(read["max_duration_ns"], "1000000000");

    // Adding another process moves the nearest ranks to 51, 96 and 100.
    let all = report(&inspect(path, &[]));
    let read = &all["syscalls"][0];
    assert_eq!(read["timed_calls"], 101);
    assert_eq!(percentiles(read), ["51000", "96000", "500000000"]);
}

#[test]
fn compares_syscall_totals_counts_and_slowest_evidence_across_different_pids() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("working trace.21"),
        concat!(
            "1700000000.000000 read(3, \"a\", 1) = 1 <0.004000>\n",
            "1700000000.001000 read(3, \"b\", 1) = 1 <0.005000>\n",
            "1700000000.002000 write(3, \"x\", 1) = 1 <0.002000>\n",
            "1700000000.003000 write(3, \"y\", 1) = -1 EIO (Input/output error)\n",
            "1700000000.004000 poll([], 0, 10) = 0 <0.010000>\n",
            "1700000000.005000 close(3) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("failing trace.77"),
        concat!(
            "1800000000.000000 read(17, \"a\", 1) = 1 <0.006000>\n",
            "1800000000.001000 read(17,  <unfinished ...>\n",
            "1800000000.002000 <... read resumed>\"b\", 1) = 1 <0.008000>\n",
            "1800000000.003000 read(17, \"c\", 1) = 1 <0.007000>\n",
            "1800000000.004000 write(17, \"x\", 1) = 1 <0.004000>\n",
            "1800000000.005000 openat(AT_FDCWD, \"/missing\", O_RDONLY) = -1 ENOENT (No such file or directory) <0.006000>\n",
            "1800000000.006000 close(17) = 0 <0.000000>\n",
        ),
    ).unwrap();
    for (path, stamp) in [
        ("working trace.22", 1_700_000_000),
        ("failing trace.78", 1_800_000_000),
    ] {
        fs::write(
            directory.path().join(path),
            format!("{stamp}.100000 nanosleep(NULL, NULL) = 0 <0.050000>\n"),
        )
        .unwrap();
    }
    let command = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "compare-syscall-summaries",
                "--working",
                "working trace.21",
                "--working",
                "working trace.22",
                "--failing",
                "failing trace.78",
                "--failing",
                "failing trace.77",
            ])
            .args(flags)
            .output()
            .unwrap()
    };
    let scope = ["--working-pid", "21", "--failing-pid", "77"];
    let output = command(&scope);
    let comparison = report(&output);
    assert_eq!(comparison["schema_version"], 1);
    assert!(comparison.get("budget_check").is_none());
    assert_eq!(comparison["working"]["pid"], 21);
    assert_eq!(comparison["working"]["calls"], 6);
    assert_eq!(comparison["failing"]["pid"], 77);
    assert_eq!(
        comparison["failing"]["file_names"],
        json!(["failing trace.78", "failing trace.77"])
    );
    assert_eq!(comparison["failing"]["timed_calls"], 6);
    assert_eq!(comparison["sort"], "total");
    let rows = comparison["syscalls"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["syscall"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "poll", "openat", "close", "write"],
    );
    assert_eq!(rows[0]["working"]["total_duration_ns"], "9000000");
    assert_eq!(rows[0]["failing"]["total_duration_ns"], "21000000");
    assert_eq!(
        percentiles(&rows[0]["working"]),
        ["4000000", "5000000", "5000000"]
    );
    assert_eq!(
        percentiles(&rows[0]["failing"]),
        ["7000000", "8000000", "8000000"]
    );
    assert_eq!(rows[0]["total_duration_delta_ns"], "12000000");
    assert_eq!(rows[0]["max_duration_delta_ns"], "3000000");
    assert_eq!(rows[0]["call_delta"], 1);
    assert!(rows[0].get("errno_changes").is_none());
    assert_eq!(
        rows[0]["failing"]["slowest"]["sources"],
        json!([{"file":2,"line":2},{"file":2,"line":3}])
    );
    assert!(rows[1]["failing"].is_null());
    assert_eq!(percentiles(&rows[1]["working"]), ["10000000"; 3]);
    assert_eq!(rows[1]["total_duration_delta_ns"], "-10000000");
    assert!(rows[1]["max_duration_delta_ns"].is_null());
    assert!(rows[2]["working"].is_null());
    assert_eq!(percentiles(&rows[2]["failing"]), ["6000000"; 3]);
    assert_eq!(rows[2]["total_duration_delta_ns"], "6000000");
    assert_eq!(rows[2]["failing"]["slowest"]["errno"], "ENOENT");
    assert_eq!(rows[3]["failing"]["total_duration_ns"], "0");
    assert_eq!(percentiles(&rows[3]["working"]), [&Value::Null; 3]);
    assert_eq!(percentiles(&rows[3]["failing"]), ["0"; 3]);
    assert!(rows[3]["total_duration_delta_ns"].is_null());
    assert_eq!(rows[4]["working"]["timed_calls"], 1);
    assert_eq!(percentiles(&rows[4]["working"]), ["2000000"; 3]);
    assert_eq!(rows[4]["error_delta"], -1);
    assert!(rows[4]["total_duration_delta_ns"].is_null());
    assert!(rows[4]["max_duration_delta_ns"].is_null());

    let filtered = report(&command(
        &[
            scope.as_slice(),
            &["--filter", " READ ", "--sort", "slowest"],
        ]
        .concat(),
    ));
    assert_eq!(filtered["filter"], "READ");
    assert_eq!(filtered["sort"], "slowest");
    assert_eq!(filtered["syscalls"], json!([rows[0]]));
    let by_errors = report(&command(
        &[scope.as_slice(), &["--sort", "errors"]].concat(),
    ));
    assert_eq!(by_errors["syscalls"][0]["syscall"], "openat");
    assert_eq!(by_errors["syscalls"][1]["syscall"], "write");
    let all = report(&command(&["--sort", "calls"]));
    assert_eq!(all["working"]["calls"], 7);
    assert!(
        all["syscalls"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["syscall"] == "nanosleep")
    );

    let destination = "summary comparison.json";
    let flags = [scope.as_slice(), &["--output-file", destination]].concat();
    let receipt = report(&command(&flags));
    assert!(Path::new(receipt["result"]["path"].as_str().unwrap()).ends_with(destination));
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);
    assert!(!command(&flags).status.success());
    assert_eq!(fs::read(path.join(destination)).unwrap(), output.stdout);

    let check = |flags: &[&str], code| {
        report_with_code(&command(&[scope.as_slice(), flags].concat()), code)
    };
    let exact = check(
        &[
            "--filter",
            "read",
            "--max-total-increase-ms",
            "12.000000",
            "--max-slowest-increase-ms",
            "3",
            "--max-call-increase",
            "1",
            "--max-error-increase",
            "0",
        ],
        0,
    );
    let budget = &exact["budget_check"];
    assert_eq!(budget["status"], "passed");
    assert_eq!(budget["selected_syscalls"], 1);
    let limits = budget["limits"].as_array().unwrap();
    assert_eq!(limits.len(), 4);
    assert!(limits.iter().all(|limit| limit["status"] == "passed"));
    assert_eq!(limits[0]["metric"], "total");
    assert!(limits[0].get("errno").is_none());
    assert_eq!(limits[0]["maximum"], "12000000");
    assert_eq!(
        limits[0]["largest_increase"],
        json!({"syscall":"read","delta":"12000000"})
    );
    assert_eq!(
        limits[1]["largest_increase"],
        json!({"syscall":"read","delta":"3000000"})
    );
    assert_eq!(
        limits[2]["largest_increase"],
        json!({"syscall":"read","delta":1})
    );
    assert!(limits[3]["largest_increase"].is_null());
    assert_eq!(
        check(&["--filter", "read", "--max-call-increase", "0"], 2)["budget_check"]["status"],
        "exceeded"
    );

    let scoped = check(
        &[
            "--max-error-increase",
            "1",
            "--max-error-increase",
            "write=0",
            "--max-error-increase",
            "openat=0",
            "--max-errno-increase",
            "write:ENOENT=0",
            "--max-errno-increase",
            "openat:ENOENT=0",
            "--max-total-increase-ms",
            "read=12",
            "--max-call-increase",
            "read=1",
        ],
        2,
    );
    let limits = scoped["budget_check"]["limits"].as_array().unwrap();
    assert!(limits[0].get("syscall").is_none());
    assert!(limits[0].get("matched_syscalls").is_none());
    assert_eq!(
        limits
            .iter()
            .map(|limit| limit["status"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "passed", "passed", "exceeded", "passed", "exceeded", "passed", "passed"
        ]
    );
    assert_eq!(limits[1]["syscall"], "write");
    assert_eq!(limits[1]["matched_syscalls"], 1);
    assert!(limits[1]["largest_increase"].is_null());
    assert_eq!(limits[4]["syscall"], "openat");
    assert_eq!(limits[4]["errno"], "ENOENT");
    assert_eq!(
        limits[4]["largest_increase"],
        json!({"syscall":"openat","delta":1})
    );
    assert_eq!(
        limits[5]["largest_increase"],
        json!({"syscall":"read","delta":"12000000"})
    );
    assert_eq!(scoped["syscalls"], comparison["syscalls"]);

    let without_match = check(
        &[
            "--filter",
            "read",
            "--max-error-increase",
            "openat=0",
            "--max-call-increase",
            "pread64=0",
            "--max-call-increase",
            "read=1",
        ],
        1,
    );
    let limits = without_match["budget_check"]["limits"].as_array().unwrap();
    for limit in &limits[..2] {
        assert_eq!(limit["matched_syscalls"], 0);
        assert_eq!(limit["status"], "inconclusive");
    }
    assert_eq!(limits[2]["status"], "passed");
    let prefix_only = check(&["--max-error-increase", "open=0"], 1);
    assert_eq!(
        prefix_only["budget_check"]["limits"][0]["matched_syscalls"],
        0
    );
    let no_timing = check(&["--max-total-increase-ms", "write=0"], 1);
    assert_eq!(
        no_timing["budget_check"]["limits"][0]["matched_syscalls"],
        1
    );
    assert_eq!(
        no_timing["budget_check"]["limits"][0]["unavailable_syscalls"],
        1
    );

    let budget_file = "summary regression.json";
    let receipt = check(
        &[
            "--sort",
            "errors",
            "--max-total-increase-ms",
            "11.999999",
            "--max-slowest-increase-ms",
            "3",
            "--max-error-increase",
            "0",
            "--output-file",
            budget_file,
        ],
        2,
    );
    assert!(Path::new(receipt["result"]["path"].as_str().unwrap()).ends_with(budget_file));
    let saved: Value = serde_json::from_slice(&fs::read(path.join(budget_file)).unwrap()).unwrap();
    assert_eq!(saved["budget_check"]["status"], "exceeded");
    let limits = saved["budget_check"]["limits"].as_array().unwrap();
    assert_eq!(limits[0]["maximum"], "11999999");
    assert_eq!(limits[0]["largest_increase"]["syscall"], "read");
    assert_eq!(limits[0]["status"], "exceeded");
    assert_eq!(limits[1]["status"], "inconclusive");
    assert_eq!(limits[2]["status"], "exceeded");
    assert_eq!(
        limits[2]["largest_increase"],
        json!({"syscall":"openat","delta":1})
    );
    assert_eq!(saved["syscalls"], by_errors["syscalls"]);

    let partial = check(
        &[
            "--filter",
            "write",
            "--max-total-increase-ms",
            "1",
            "--max-error-increase",
            "0",
        ],
        1,
    );
    let budget = &partial["budget_check"];
    assert_eq!(budget["status"], "inconclusive");
    assert_eq!(budget["limits"][0]["unavailable_syscalls"], 1);
    assert_eq!(budget["limits"][1]["status"], "passed");
    let absent = check(&["--filter", "unknown", "--max-call-increase", "0"], 1);
    assert_eq!(absent["budget_check"]["selected_syscalls"], 0);
    assert_eq!(absent["budget_check"]["status"], "inconclusive");

    for (flags, expected) in [
        (
            &["--working-pid", "999"][..],
            "PID 999 was not found in the working trace",
        ),
        (
            &["--failing-pid", "0"],
            "--failing-pid requires a positive process ID",
        ),
        (
            &["--failing-pid", "77", "--failing-pid", "78"],
            "specify --failing-pid only once",
        ),
        (
            &["--sort", "delta"],
            "--sort requires total, slowest, calls, errors or p95",
        ),
        (
            &["--max-call-increase", "-1"],
            "requires a nonnegative whole number",
        ),
        (
            &["--max-slowest-increase-ms", "0.0000001"],
            "up to six decimal places",
        ),
        (
            &["--max-error-increase", "0", "--max-error-increase", "1"],
            "specify --max-error-increase only once",
        ),
        (
            &[
                "--max-error-increase",
                "read=0",
                "--max-error-increase",
                "read=1",
            ],
            "only once per syscall scope",
        ),
        (
            &["--max-call-increase", "open*=0"],
            "Choose an exact syscall name",
        ),
        (
            &["--max-errno-increase", ":ENOENT=0"],
            "Choose an exact syscall name",
        ),
        (
            &[
                "--max-errno-increase",
                "openat:ENOENT=0",
                "--max-errno-increase",
                "openat:ENOENT=1",
            ],
            "only once per errno (ENOENT)",
        ),
    ] {
        let rejected = command(flags);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(expected),
            "{reply:?}"
        );
    }
}

#[test]
fn ranks_syscalls_by_p95_and_compares_only_fully_timed_pairs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    // One 200 ms outlier changes the maximum but leaves p95 at 1 ms.
    let mut working = "read(3, \"x\", 1) = 1 <0.001000>\n".repeat(19);
    working.push_str(concat!(
        "read(3, \"x\", 1) = 1 <0.200000>\n",
        "write(3, \"x\", 1) = 1 <0.010000>\n",
        "fsync(3) = 0 <0.050000>\n",
        "lseek(3, 0, SEEK_SET) = 0 <0.006000>\n",
        "lseek(3, 0, SEEK_SET) = 0\n",
        "poll([], 0, 3) = 0 <0.003000>\n",
        "close(3) = 0 <0.000000>\n",
        "getpid() = 42\n",
    ));
    fs::write(path.join("work.42"), working).unwrap();
    fs::write(
        path.join("work.43"),
        concat!(
            "read(3, \"x\", 1) = 1 <0.004000>\n",
            "write(3, \"x\", 1) = 1 <0.005000>\n",
            "lseek(3, 0, SEEK_SET) = 0 <0.020000>\n",
            "poll([], 0, 4) = 0 <0.004000>\n",
            "poll([], 0, 4) = 0\n",
            "close(3) = 0 <0.000000>\n",
            "openat(AT_FDCWD, \"/test\", O_RDONLY) = 3 <0.008000>\n",
        ),
    )
    .unwrap();

    let single = |sort: &str| report(&inspect(path, &["--pid", "42", "--sort", sort]));
    assert_eq!(single("slowest")["syscalls"][0]["syscall"], "read");
    let ranked = single("p95");
    assert_eq!(ranked["sort"], "p95");
    let rows = ranked["syscalls"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["syscall"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["fsync", "write", "lseek", "poll", "read", "close", "getpid"]
    );
    assert_eq!(rows[2]["p95_duration_ns"], "6000000");
    assert_eq!(rows[4]["p95_duration_ns"], "1000000");

    let compare = |sort: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "compare-syscall-summaries",
                "--working",
                "work.42",
                "--failing",
                "work.43",
                "--sort",
                sort,
            ])
            .output()
            .unwrap();
        report(&output)
    };
    assert_eq!(compare("slowest")["syscalls"][0]["syscall"], "read");
    let comparison = compare("p95");
    assert_eq!(comparison["sort"], "p95");
    let rows = comparison["syscalls"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["syscall"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "write", "read", "close", "fsync", "getpid", "lseek", "openat", "poll"
        ]
    );
    assert_eq!(rows[0]["p95_duration_delta_ns"], "-5000000");
    assert_eq!(rows[1]["p95_duration_delta_ns"], "3000000");
    assert_eq!(rows[1]["max_duration_delta_ns"], "-196000000");
    assert_eq!(rows[2]["p95_duration_delta_ns"], "0");
    // Missing or partially timed sides still show their own recorded values.
    assert_eq!(rows[5]["working"]["p95_duration_ns"], "6000000");
    assert_eq!(rows[7]["failing"]["p95_duration_ns"], "4000000");
    for row in &rows[3..] {
        assert_eq!(row.get("p95_duration_delta_ns"), Some(&Value::Null));
    }

    let check = |target: &str, code| {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "compare-syscall-summaries",
                "--working",
                "work.42",
                "--failing",
                "work.43",
                "--max-p95-increase-ms",
                target,
            ])
            .output()
            .unwrap();
        report_with_code(&output, code)["budget_check"]["limits"][0].clone()
    };
    let exact = check("read=3", 0);
    assert_eq!(exact["metric"], "p95");
    assert_eq!(exact["maximum"], "3000000");
    assert_eq!(exact["status"], "passed");
    assert_eq!(
        exact["largest_increase"],
        json!({"syscall":"read", "delta":"3000000"})
    );
    assert_eq!(check("read=2.999999", 2)["status"], "exceeded");
    assert!(check("write=0", 0)["largest_increase"].is_null());
    assert_eq!(check("poll=10", 1)["status"], "inconclusive");
    assert_eq!(check("fsync=0", 1)["unavailable_syscalls"], 1);
    assert_eq!(check("3", 1)["status"], "inconclusive");
    assert_eq!(check("2", 2)["status"], "exceeded");
}

#[test]
fn compares_errno_frequencies_when_total_errors_are_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("before.21"),
        concat!(
            "openat(AT_FDCWD, \"/appeared\", O_RDONLY) = -1 ENOENT (No such file or directory)\n",
            "openat(AT_FDCWD, \"/appeared\", O_RDONLY) = 3\n",
            "openat(AT_FDCWD, \"/missing\", O_RDONLY) = -1 ENOENT (No such file or directory)\n",
            "stat(\"/secret\", {}) = -1 EACCES (Permission denied)\n",
            "stat(\"/secret\", {}) = -1 EACCES (Permission denied)\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("after.77"),
        concat!(
            "openat(AT_FDCWD, \"/appeared\", O_RDONLY <unfinished ...>\n",
            "<... openat resumed>) = -1 EACCES (Permission denied)\n",
            "openat(AT_FDCWD, \"/missing\", O_RDONLY) = -1 EACCES (Permission denied)\n",
            "openat(AT_FDCWD, \"/existing\", O_RDONLY) = 4\n",
            "stat(\"/secret\", {}) = 0\n",
        ),
    )
    .unwrap();
    fs::write(
        path.join("after.78"),
        "openat(AT_FDCWD, \"/other\", O_RDONLY) = -1 ENOTDIR (Not a directory)\n",
    )
    .unwrap();
    let run = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "compare-syscall-summaries",
                "--working",
                "before.21",
                "--failing",
                "after.78",
                "--failing",
                "after.77",
                "--working-pid",
                "21",
                "--failing-pid",
                "77",
                "--max-error-increase",
                "0",
            ])
            .args(flags)
            .output()
            .unwrap()
    };
    let comparison = report(&run(&[]));
    let row = &comparison["syscalls"][0];
    assert_eq!(row["syscall"], "openat");
    assert_eq!(row["error_delta"], 0);
    assert_eq!(comparison["budget_check"]["status"], "passed");
    assert_eq!(
        row["errno_changes"],
        json!([
            {
                "errno": "EACCES", "count_delta": 2, "working": null,
                "failing": {"count": 2, "later_successes": 0, "first": {
                    "pid": 77, "outcome": "error", "errno": "EACCES",
                    "sources": [{"file": 2, "line": 1}, {"file": 2, "line": 2}]
                }}
            },
            {
                "errno": "ENOENT", "count_delta": -2, "failing": null,
                "working": {"count": 2, "later_successes": 1, "first": {
                    "pid": 21, "outcome": "error", "errno": "ENOENT",
                    "sources": [{"file": 1, "line": 1}]
                }}
            }
        ]),
    );

    let budget_comparison = report_with_code(
        &run(&[
            "--filter",
            "openat",
            "--max-errno-increase",
            "EACCES=1",
            "--max-errno-increase",
            "ENOENT=0",
            "--max-errno-increase",
            "ENOTDIR=0",
        ]),
        2,
    );
    let budget = &budget_comparison["budget_check"];
    assert_eq!(budget["status"], "exceeded");
    assert_eq!(budget["selected_syscalls"], 1);
    let limits = budget["limits"].as_array().unwrap();
    assert_eq!(limits.len(), 4);
    assert_eq!(limits[0]["status"], "passed");
    assert_eq!(
        limits[1],
        json!({
            "metric": "errno", "errno": "EACCES", "maximum": 1, "status": "exceeded",
            "unavailable_syscalls": 0, "largest_increase": {"syscall": "openat", "delta": 2}
        })
    );
    assert_eq!(limits[2]["status"], "passed");
    assert_eq!(limits[3]["status"], "passed");
    assert!(limits[2]["largest_increase"].is_null());
    assert!(limits[3]["largest_increase"].is_null());
    assert_eq!(budget_comparison["syscalls"][0], *row);

    let per_call = report_with_code(&run(&["--max-errno-increase", "EACCES=0"]), 2);
    assert_eq!(per_call["budget_check"]["selected_syscalls"], 2);
    assert_eq!(
        per_call["budget_check"]["limits"][1]["largest_increase"]["syscall"],
        "openat"
    );
    let filtered = report(&run(&[
        "--filter",
        "stat",
        "--max-errno-increase",
        "EACCES=0",
    ]));
    assert!(filtered["budget_check"]["limits"][1]["largest_increase"].is_null());
    let at_limit = report(&run(&["--max-errno-increase", "EACCES=2"]));
    assert_eq!(at_limit["budget_check"]["status"], "passed");
    assert_eq!(
        at_limit["budget_check"]["limits"][1]["largest_increase"]["delta"],
        2
    );
    let absent = report_with_code(
        &run(&["--filter", "close", "--max-errno-increase", "EACCES=0"]),
        1,
    );
    assert_eq!(
        absent["budget_check"]["limits"][1]["status"],
        "inconclusive"
    );

    for (flags, message) in [
        (&["--max-errno-increase", "EACCES"][..], "requires ERRNO=N"),
        (
            &["--max-errno-increase", "eacces=0"],
            "requires an uppercase errno",
        ),
        (
            &["--max-errno-increase", "EACCES=-1"],
            "requires a nonnegative whole number",
        ),
        (
            &[
                "--max-errno-increase",
                "EACCES=1",
                "--max-errno-increase",
                "EACCES=2",
            ],
            "only once per errno (EACCES)",
        ),
    ] {
        let rejected = run(flags);
        assert_eq!(rejected.status.code(), Some(1), "{rejected:?}");
        assert!(rejected.stdout.is_empty());
        let reply: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert!(
            reply["error"].as_str().unwrap().contains(message),
            "{reply:?}"
        );
    }
}

#[test]
fn only_incomplete_records_in_the_selected_process_scope_block_a_pass() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    let working = path.join("working.strace");
    let failing = path.join("failing.strace");
    fs::write(&working, "21 getpid() = 21\n22 read(3,  <unfinished ...>\n").unwrap();
    fs::write(&failing, "77 getpid() = 77\n").unwrap();
    let run = |flags: &[&str], code| {
        let output = Command::new(env!("CARGO_BIN_EXE_w11term-cli"))
            .current_dir(path)
            .env_remove("LOCALAPPDATA")
            .args([
                "compare-syscall-summaries",
                "--working",
                "working.strace",
                "--failing",
                "failing.strace",
                "--filter",
                "getpid",
                "--max-call-increase",
                "0",
                "--max-errno-increase",
                "EACCES=0",
            ])
            .args(flags)
            .output()
            .unwrap();
        report_with_code(&output, code)
    };
    let all = run(&[], 1);
    assert_eq!(all["budget_check"]["working_incomplete_records"], 1);
    assert_eq!(all["budget_check"]["status"], "inconclusive");
    assert_eq!(all["budget_check"]["limits"][1]["status"], "inconclusive");
    let scope = ["--working-pid", "21", "--failing-pid", "77"];
    let scoped = run(&scope, 0);
    assert_eq!(scoped["budget_check"]["working_incomplete_records"], 0);
    assert_eq!(scoped["budget_check"]["limits"][1]["status"], "passed");
    fs::write(&working, "21 getpid() = 21\nunknown truncated record\n").unwrap();
    let unknown = run(&scope, 1);
    assert_eq!(unknown["budget_check"]["working_incomplete_records"], 1);
    assert_eq!(unknown["budget_check"]["status"], "inconclusive");
}

#[test]
fn ranks_recorded_durations_offline_and_links_the_resumed_call() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(
        path.join("work.42"),
        concat!(
            "1700000000.000000 read(3, \"x\", 1) = 1 <0.004000>\n",
            "1700000000.002000 read(3,  <unfinished ...>\n",
            "1700000000.009000 <... read resumed>\"y\", 1) = 1 <0.005000>\n",
            "1700000000.010000 close(3) = 0\n",
            "1700000000.011000 write(3,  <unfinished ...>\n",
            "1700000000.012000 --- SIGUSR1 {si_signo=SIGUSR1} ---\n",
        ),
    )
    .unwrap();
    fs::write(path.join("work.43"), concat!(
        "1700000000.005000 poll([], 0, 8) = 0 <0.008000>\n",
        "1700000000.014000 openat(AT_FDCWD, \"/missing\", O_RDONLY) = -1 ENOENT (No such file or directory) <0.000000>\n",
        "1700000000.015000 +++ exited with 0 +++\n",
    )).unwrap();

    let result = inspect(path, &[]);
    let all = report(&result);
    assert_eq!(all["schema_version"], 1);
    assert_eq!(all["file_names"], json!(["work.42", "work.43"]));
    assert_eq!(all["pid"], Value::Null);
    assert_eq!(all["calls"], 6);
    assert_eq!(all["timed_calls"], 4);
    assert_eq!(all["incomplete_calls"], 1);
    assert_eq!(all["errors"], 1);
    assert_eq!(all["other_events"], 2);
    assert_eq!(all["total_duration_ns"], "17000000");
    let rows = all["syscalls"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row["syscall"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "poll", "openat", "close", "write"]
    );
    assert_eq!(
        rows[0],
        json!({
            "syscall": "read", "calls": 2, "errors": 0, "incomplete_calls": 0, "timed_calls": 2,
            "total_duration_ns": "9000000", "max_duration_ns": "5000000",
            "p50_duration_ns": "4000000", "p95_duration_ns": "5000000", "p99_duration_ns": "5000000",
            "slowest": {"pid": 42, "outcome": "success", "errno": null,
                "sources": [{"file": 1, "line": 2}, {"file": 1, "line": 3}]},
        })
    );
    assert_eq!(rows[2]["total_duration_ns"], "0");
    assert_eq!(percentiles(&rows[2]), ["0"; 3]);
    assert_eq!(percentiles(&rows[3]), [&Value::Null; 3]);
    assert_eq!(percentiles(&rows[4]), [&Value::Null; 3]);
    assert_eq!(rows[2]["slowest"]["errno"], "ENOENT");
    assert_eq!(rows[3]["total_duration_ns"], Value::Null);
    assert_eq!(rows[4]["slowest"], Value::Null);
    assert_eq!(rows[4]["incomplete_calls"], 1);
    assert_eq!(
        report(&inspect(path, &["--sort", "slowest"]))["syscalls"][0]["syscall"],
        "poll"
    );
    assert_eq!(
        report(&inspect(path, &["--sort", "errors"]))["syscalls"][0]["syscall"],
        "openat"
    );
    let scoped = report(&inspect(path, &["--pid", "43", "--sort", "calls"]));
    assert_eq!(scoped["pid"], 43);
    assert_eq!(scoped["calls"], 2);
    assert_eq!(scoped["syscalls"][0]["syscall"], "openat");
    let empty = report(&inspect(path, &["--pid", "999"]));
    assert_eq!(empty["total_duration_ns"], Value::Null);
    assert_eq!(empty["syscalls"], json!([]));
    assert!(!inspect(path, &["--pid", "0"]).status.success());

    let dest = "reviewed summary.json";
    let receipt = report(&inspect(path, &["--output-file", dest]));
    assert_eq!(receipt["ok"], true);
    assert!(
        !inspect(path, &["--pid", "43", "--output-file", dest])
            .status
            .success()
    );
    assert_eq!(fs::read(path.join(dest)).unwrap(), result.stdout);
}
