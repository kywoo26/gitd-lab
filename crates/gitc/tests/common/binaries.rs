//! The client starts the daemon next to its own executable. Cargo only
//! builds the client for `-p gitc`, so ask it for both before using either.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use serde_json::Value;

pub(crate) struct Binaries {
    pub(crate) gitc: PathBuf,
    pub(crate) gitd: PathBuf,
}

/// Once per test process. Cargo serializes builds across nextest processes.
pub(crate) fn get() -> &'static Binaries {
    static PAIR: LazyLock<Binaries> = LazyLock::new(build);
    &PAIR
}

fn build() -> Binaries {
    const RETRY: &str = "Fix the build and rerun `cargo test --locked -p gitc`.";

    // Share the build cache, including when only the outer command got
    // --target-dir. Keep final binaries separate: a workspace test can be
    // running a gitd built with different dependency features.
    let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("CARGO_BUILD_BUILD_DIR", tmp.parent().unwrap())
        .args(["build", "--locked", "--profile", "test"])
        .args(["-p", "gitc", "-p", "gitd", "--bins"])
        .args(["--message-format=json-render-diagnostics", "--target-dir"])
        .arg(tmp.join("gitc-tests"));
    let output = cargo
        .output()
        .map_err(|e| format!("{cargo:?}: {e}\n{RETRY}"))
        .unwrap();
    assert!(
        output.status.success(),
        "{cargo:?} failed: {}\n{}\n{RETRY}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    from_messages(&output.stdout)
        .filter(|pair| pair.gitc.is_file() && pair.gitd.is_file())
        .ok_or_else(|| format!("expected one gitc and its sibling gitd from {cargo:?}\n{RETRY}"))
        .unwrap()
}

/// Only accept executables from this build. A file left at a guessed
/// path can belong to an earlier profile or target.
pub(crate) fn from_messages(stdout: &[u8]) -> Option<Binaries> {
    let (mut client, mut daemon) = (None, None);
    for line in stdout.split(|&b| b == b'\n') {
        let Ok(message) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let target = &message["target"];
        if message["reason"] != "compiler-artifact" || target["kind"][0] != "bin" {
            continue;
        }
        let slot = match target["name"].as_str() {
            Some("gitc") => &mut client,
            Some("gitd") => &mut daemon,
            _ => continue,
        };
        if slot.is_some() {
            return None;
        }
        *slot = Some(PathBuf::from(message["executable"].as_str()?));
    }
    let pair = Binaries {
        gitc: client?,
        gitd: daemon?,
    };
    let sibling = pair
        .gitc
        .with_file_name(format!("gitd{}", std::env::consts::EXE_SUFFIX));
    (pair.gitd == sibling).then_some(pair)
}
