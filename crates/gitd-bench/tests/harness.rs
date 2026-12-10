use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::Value;

#[test]
fn reports_matching_and_mismatching_variants() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = root.join(".scratch");
    fs::create_dir_all(&scratch).unwrap();
    let temp = tempfile::tempdir_in(scratch).unwrap();
    let config = temp.path().join("gitconfig");
    let repo = temp.path().join("repo");
    let out = temp.path().join("out");
    fs::write(&config, "").unwrap();
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", &config)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    git(&["init"]);
    for _ in 0..6 {
        git(&[
            "-c",
            "user.name=Bench",
            "-c",
            "user.email=bench@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ]);
    }

    let bench = temp.path().join("bench");
    fs::create_dir(&bench).unwrap();
    fs::copy(
        root.join("bench/scenarios.toml"),
        bench.join("scenarios.toml"),
    )
    .unwrap();
    let mut scenarios = fs::read_to_string(bench.join("scenarios.toml")).unwrap();
    scenarios.push_str("\n[[scenario]]\nname = 'probe'\nargs = ['probe']\n");
    fs::write(bench.join("scenarios.toml"), scenarios).unwrap();
    fs::write(
        bench.join("variants.toml"),
        "
a0 = ['git', '-c', 'alias.probe=!echo a0 ${GIT_TRACE2_EVENT:+trace} >> order']
same = ['gitc', '-c', 'alias.probe=!echo same >> order']
different = ['gitc', '--version']
stderr = ['gitc', '-c', 'alias.probe=!echo stderr >> order; echo different >&2']
",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gitd-bench"))
        .current_dir(temp.path())
        .env_remove("GITD_BENCH_GIT")
        .env("GITD_BENCH_GITC", "git")
        .args([
            "--variants",
            "a0,same,different,stderr",
            "--runs",
            "2",
            "--repo",
        ])
        .arg(&repo)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let cells: Vec<Value> =
        serde_json::from_slice(&fs::read(out.join("results.json")).unwrap()).unwrap();

    let order = fs::read_to_string(repo.join("order")).unwrap();
    assert_eq!(
        order.lines().collect::<Vec<_>>(),
        [
            "a0", "same", "stderr", "same", "stderr", "a0", "a0 trace", "same", "stderr"
        ]
    );
    assert_cells(&cells);
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert_summary(&summary);
}

#[expect(
    clippy::unwrap_used,
    reason = "The integration test requires these JSON fields"
)]
fn assert_cells(cells: &[Value]) {
    assert_eq!(cells.len(), 24);
    for cell in cells {
        let mismatch = cell["variant"] == "different"
            || (cell["variant"] == "stderr" && cell["scenario"] == "probe");
        assert_eq!(cell["mismatch"], mismatch);
        let runs = cell["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        let first_ms = cell["first_ms"].as_f64().unwrap();
        assert!((first_ms - runs[0]["seconds"].as_f64().unwrap() * 1000.0).abs() < 1e-9);
        assert_eq!(cell["proc_count_source"], "trace2_estimate");
        assert!(cell["proc_count"].as_u64().unwrap() >= 1);
        assert_eq!(cell["repeat_median_ms"], cell["repeat_p90_ms"]);
        for run in runs {
            assert_eq!(run["matches_a0"], !mismatch);
            assert!(run["seconds"].as_f64().unwrap() > 0.0);
        }
    }
}

fn assert_summary(summary: &str) {
    assert!(summary.starts_with("| Scenario | a0 | same |"));
    assert_eq!(summary.matches(" mismatch /").count(), 7);
    assert_eq!(summary.matches("first_ms").count(), 17);
    assert!(summary.contains("| same | 6 | 0 |"));
    assert!(summary.contains("| different | 0 | 6 |"));
    assert!(summary.contains("| stderr | 5 | 1 |"));
}
