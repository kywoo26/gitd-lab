use std::{fs, process::Command};

#[test]
fn quick_run_reports_and_removes_work_tree() {
    let scratch = tempfile::tempdir().unwrap();
    let report = scratch.path().join("report.json");
    let output = Command::new(env!("CARGO_BIN_EXE_gitd-probe"))
        .args(["--quick", "--dir"])
        .arg(scratch.path())
        .arg("--out")
        .arg(&report)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(report).unwrap()).unwrap();
    let table = String::from_utf8(output.stdout).unwrap();
    for name in [
        "self",
        "self x4 wall",
        "copied exe",
        "changed exe",
        "stat",
        "open/read/close",
        "delete file",
    ] {
        assert!(table.contains(&format!("| {name} |")));
        assert!(
            value["measurements"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["operation"] == name)
        );
    }
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 1);
}
