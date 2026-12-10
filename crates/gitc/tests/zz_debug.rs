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
    let mut found = String::new();
    for base in [
        "C:/Program Files/Git/etc",
        "C:/Program Files/Git/mingw64/etc",
        "C:/Program Files/Git/usr/etc",
    ] {
        found += &format!(
            "{base}: {:?}\n",
            std::fs::read_dir(base).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
        );
    }
    assert_eq!(
        format!("DEBUG exec={exec}\nSYS={sys}\nALL={all}\nATTRS={attrs}\n{found}"),
        ""
    );
}
