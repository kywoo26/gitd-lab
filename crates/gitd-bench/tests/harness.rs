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
            .env("GIT_CONFIG_NOSYSTEM", "1")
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
    fs::write(
        bench.join("variants.toml"),
        "a0 = ['git']\nsame = ['gitc']\ndifferent = ['gitc', '--version']\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gitd-bench"))
        .current_dir(temp.path())
        .env_remove("GITD_BENCH_GIT")
        .env("GITD_BENCH_GITC", "git")
        .args(["--variants", "a0,same,different", "--runs", "2", "--repo"])
        .arg(&repo)
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let cells: Vec<Value> =
        serde_json::from_slice(&fs::read(out.join("results.json")).unwrap()).unwrap();
    assert_eq!(cells.len(), 15);
    for cell in cells {
        let mismatch = cell["variant"] == "different";
        assert_eq!(cell["mismatch"], mismatch);
        let runs = cell["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 2);
        for run in runs {
            assert_eq!(run["matches_a0"], !mismatch);
            assert!(run["seconds"].as_f64().unwrap() > 0.0);
            assert!(run["processes"].as_u64().unwrap() >= 1);
        }
    }
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert!(summary.starts_with("| Scenario | a0 | same | different |"));
    assert_eq!(
        summary
            .lines()
            .filter(|line| line.ends_with("| mismatch |"))
            .count(),
        5
    );
    assert_eq!(summary.matches("ms /").count(), 10);
}
