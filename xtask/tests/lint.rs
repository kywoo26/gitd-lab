use std::{fs, io, process::Command};

/// clippy는 `clippy.toml`에서 찾지 못한 이름을 경고하고 넘어간다. 그 항목은 아무것도 막지 못한다.
#[test]
fn a_name_clippy_does_not_find_fails_lint() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let write = |name: &str, text: &str| fs::write(dir.path().join(name), text);
    fs::create_dir(dir.path().join("src"))?;
    write("src/lib.rs", "")?;
    write(
        "Cargo.toml",
        "[workspace]\n[package]\nname = 'probe'\nversion = '0.1.0'\nedition = '2024'\n",
    )?;
    for (name, pass) in [("exit", true), ("no_such_function", false)] {
        let list = format!("disallowed-methods = [\"std::process::{name}\"]\n");
        write("clippy.toml", &list)?;
        let out = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .arg("lint")
            // 있으면 xtask가 이 저장소를 검사한다.
            .env_remove("CARGO_MANIFEST_DIR")
            .current_dir(dir.path())
            .env("CARGO_TARGET_DIR", dir.path().join("target"))
            .output()?;
        assert_eq!(out.status.success(), pass, "{name}: {out:?}");
    }
    Ok(())
}
