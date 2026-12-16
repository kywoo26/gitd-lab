//! clone마다 한 번: hook을 켜고 고정한 도구 version을 확인한다.

use std::env;
use std::process::Command;

use crate::checks::{self, Outcome};
use crate::git::git_lines;

/// `setup`이 켜는 hook 폴더(git 저장소 루트 기준). worktree는 저장소의 git 설정을 함께 쓴다.
const HOOKS_PATH: &str = ".githooks";
/// 고정한 도구: (그 도구를 부르는 명령의 앞부분, 설치할 crate, 고정한 version).
const TOOLS: &[(&[&str], &str, &str)] = &[(&["cargo", "deny"], "cargo-deny", "0.22.3")];
/// 도구를 저장소 `mise.toml`의 `[tools]`로 고정했다. 설치 안내가 `mise install`이 된다.
const MISE: bool = true;

pub(crate) fn setup() -> Outcome {
    git_lines(&["config", "core.hooksPath", HOOKS_PATH], &[])?;
    println!("ok git hook: core.hooksPath = {HOOKS_PATH}");
    let mut missing = false;
    for (prefix, krate, version) in TOOLS {
        // version은 낱말 단위로 견준다. "0.2"가 "0.22.3"에 맞았다고 보지 않는다.
        let have =
            tool_version(prefix).is_some_and(|out| out.split_whitespace().any(|w| w == *version));
        if have {
            println!("ok {krate} {version}");
        } else {
            missing = true;
            println!(
                "{krate} {version} is not installed (or another version is). {}",
                install_hint(krate, version)
            );
        }
    }
    optional_tools();
    if missing { Err(()) } else { Ok(()) }
}

/// 고정한 도구가 없으면 설치 안내. 고정한 도구가 아니거나 있으면 None.
pub(crate) fn missing_tool(cmd: &[&str]) -> Option<String> {
    let (prefix, krate, version) = TOOLS.iter().find(|(prefix, ..)| cmd.starts_with(prefix))?;
    tool_version(prefix).is_none().then(|| {
        format!(
            "tool not installed ({krate}). {}",
            install_hint(krate, version)
        )
    })
}

fn optional_tools() {
    println!(
        "optional Claude Code LSP (after approval): claude plugin install rust-analyzer-lsp@claude-plugins-official --scope user\n\
         If using this plugin, check PATH, rustup show active-toolchain, rust-analyzer --version and rust-src where Claude Code starts, even outside the repo."
    );
    if let Some(version) = tool_version(&["sccache"]).filter(|s| !s.trim().is_empty()) {
        println!(
            "optional sccache (requires 0.21.0+): found {}",
            version.trim()
        );
    } else {
        println!(
            "optional sccache: version unavailable. Check PATH or install 0.21.0+ after approval."
        );
    }
}

/// 도구의 `--version` 출력. 도구가 없거나 실패하면 None. 없는 도구를 저절로 설치하지 않게 한다.
fn tool_version(prefix: &[&str]) -> Option<String> {
    let (program, args) = prefix.split_first()?;
    let out = checks::command(program)
        .args(args)
        .env("MISE_AUTO_INSTALL", "0")
        .env("RUSTUP_AUTO_INSTALL", "0")
        .arg("--version")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn install_hint(krate: &str, version: &str) -> String {
    if MISE {
        "install: mise install".to_owned()
    } else {
        format!("install: cargo install --locked {krate}@{version}")
    }
}

/// hook이 gate이므로, 새 clone에서 hook이 꺼진 채 검사가 빠지지 않게 알린다. CI에서는 알리지 않는다.
pub(crate) fn warn_if_hooks_off() {
    if env::var_os("CI").is_some() {
        return;
    }
    // 설정이 없으면 git이 1로 끝나므로 git_lines의 실패 출력 없이 직접 읽는다.
    let current = Command::new("git")
        .args(["config", "--get", "core.hooksPath"])
        .output();
    let on = current.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == HOOKS_PATH);
    if !on {
        eprintln!("git hooks are off. To turn them on: cargo xtask setup");
    }
}
