//! clone마다 한 번: hook을 켜고 고정한 도구 version을 확인한다.

use std::env;
use std::process::Command;

use crate::checks::{self, Outcome};
use crate::git::git_lines;

/// `setup`이 켜는 hook 폴더(git 저장소 루트 기준). worktree는 저장소의 git 설정을 함께 쓴다.
const HOOKS_PATH: &str = ".githooks";
/// 루트의 stable과 별개로 수동 fuzz 시험에만 쓴다.
pub(crate) const FUZZ_TOOLCHAIN: &str = "nightly-2026-12-16";
/// 고정한 도구: (그 도구를 부르는 명령의 앞부분, 설치 이름, 고정한 version).
/// `MISE`면 설치 이름은 `mise.toml`의 도구 이름이고, 아니면 crate 이름이다.
const TOOLS: &[(&[&str], &str, &str)] = &[
    (
        &["cargo", "deny"],
        "aqua:EmbarkStudios/cargo-deny",
        "0.22.3",
    ),
    (
        &["cargo", "nextest"],
        "aqua:nextest-rs/nextest/cargo-nextest",
        "0.9.154",
    ),
    (
        &["cargo", "mutants"],
        "github:sourcefrog/cargo-mutants",
        "27.1.0",
    ),
    (&["cargo", "fuzz"], "github:rust-fuzz/cargo-fuzz", "0.13.2"),
    (
        &["cargo", "llvm-cov"],
        "aqua:taiki-e/cargo-llvm-cov",
        "0.9.4",
    ),
    (&["cargo", "hack"], "github:taiki-e/cargo-hack", "0.6.48"),
    (&["typos"], "aqua:crate-ci/typos", "1.53.0"),
];
/// 도구를 저장소 `mise.toml`의 `[tools]`로 고정했다. 설치 안내가 그 도구만 설치하는 `mise install`이 된다.
const MISE: bool = true;

pub(crate) fn setup() -> Outcome {
    git_lines(&["config", "core.hooksPath", HOOKS_PATH], &[])?;
    println!("ok git hook: core.hooksPath = {HOOKS_PATH}");
    let mut missing = false;
    for (prefix, name, version) in TOOLS {
        if !cfg!(target_os = "linux") && *prefix == ["cargo", "fuzz"] {
            continue;
        }
        // version은 낱말 단위로 견준다. "0.2"가 "0.22.3"에 맞았다고 보지 않는다.
        let have =
            tool_version(prefix).is_some_and(|out| out.split_whitespace().any(|w| w == *version));
        if have {
            println!("ok {name} {version}");
        } else {
            missing = true;
            println!(
                "{name} {version} is not installed (or another version is). {}",
                install_hint(name, version)
            );
        }
    }
    if cfg!(target_os = "linux") {
        if tool_version(&["rustup", "run", FUZZ_TOOLCHAIN, "rustc"]).is_some() {
            println!("ok {FUZZ_TOOLCHAIN}");
        } else {
            missing = true;
            println!(
                "fuzz needs {FUZZ_TOOLCHAIN}. install: rustup toolchain install {FUZZ_TOOLCHAIN} --profile minimal"
            );
        }
    }
    optional_tools();
    if missing { Err(()) } else { Ok(()) }
}

/// 고정한 도구가 없으면 설치 안내. 고정한 도구가 아니거나 있으면 None.
pub(crate) fn missing_tool(cmd: &[&str]) -> Option<String> {
    let (prefix, name, version) = TOOLS.iter().find(|(prefix, ..)| cmd.starts_with(prefix))?;
    tool_version(prefix).is_none().then(|| {
        format!(
            "tool not installed ({name}). {}",
            install_hint(name, version)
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

fn install_hint(name: &str, version: &str) -> String {
    if MISE {
        // 인자 없는 `mise install`은 전역 설정의 도구까지 설치하므로 그 도구만 적는다.
        format!("install: mise install {name}@{version}")
    } else {
        format!("install: cargo install --locked {name}@{version}")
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{FUZZ_TOOLCHAIN, TOOLS};

    fn version(tool: &str) -> &'static str {
        TOOLS
            .iter()
            .find(|(prefix, ..)| prefix.join("-") == tool)
            .expect("tool must be pinned in setup")
            .2
    }

    #[test]
    fn mise_tools_match_setup() {
        let pins: BTreeSet<_> = include_str!("../../mise.toml")
            .lines()
            .map(str::trim)
            .skip_while(|line| *line != "[tools]")
            .skip(1)
            .take_while(|line| !line.starts_with('['))
            .filter_map(|line| line.split('#').next()?.split_once('='))
            .map(|(key, value)| (key.trim().trim_matches('"'), value.trim().trim_matches('"')))
            .collect();
        let expected = TOOLS.iter().map(|&(_, name, v)| (name, v)).collect();
        assert_eq!(pins, expected, "mise.toml [tools]");
    }

    #[test]
    fn fuzz_toolchain_matches_setup() {
        let channel = include_str!("../../fuzz/rust-toolchain.toml")
            .lines()
            .find_map(|line| line.strip_prefix("channel = "))
            .map(|value| value.trim_matches('"'));
        assert_eq!(channel, Some(FUZZ_TOOLCHAIN), "fuzz/rust-toolchain.toml");
    }

    #[test]
    fn ci_tool_versions_match_setup() {
        for (file, workflow, tools) in [
            (
                "ci.yml",
                include_str!("../../.github/workflows/ci.yml"),
                &["cargo-deny", "cargo-hack", "cargo-nextest", "typos"][..],
            ),
            (
                "advisories.yml",
                include_str!("../../.github/workflows/advisories.yml"),
                &["cargo-deny"][..],
            ),
        ] {
            let pins: BTreeSet<_> = workflow
                .lines()
                .filter_map(|line| line.trim().strip_prefix("tool: "))
                .map(|pin| pin.split_once('@').expect("tool@version"))
                .collect();
            let expected = tools.iter().map(|&name| (name, version(name))).collect();
            assert_eq!(pins, expected, "{file}");
        }

        let pin = format!("nextest-version = \"{}\"", version("cargo-nextest"));
        assert!(
            include_str!("../../.config/nextest.toml")
                .lines()
                .any(|line| line == pin),
            ".config/nextest.toml should contain {pin}"
        );
    }
}
