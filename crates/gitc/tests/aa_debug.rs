#[test]
fn zz_debug_windows() {
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    let exec = run(&["--exec-path"]);
    let sys = run(&["config", "--system", "--show-origin", "-l"]);
    let all = run(&["config", "--show-origin", "-l"]);
    let attrs = run(&["config", "--get", "core.attributesfile"]);
    let found: Vec<String> = [
        "C:/Program Files/Git/etc",
        "C:/Program Files/Git/mingw64/etc",
        "C:/Program Files/Git/usr/etc",
    ]
    .iter()
    .map(|base| {
        let names =
            std::fs::read_dir(base).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        format!("{base}: {names:?}")
    })
    .collect();
    let found = found.join("\n");
    assert_eq!(
        format!("DEBUG exec={exec}\nSYS={sys}\nALL={all}\nATTRS={attrs}\n{found}"),
        ""
    );
}
