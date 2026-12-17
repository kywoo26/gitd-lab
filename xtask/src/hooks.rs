//! commit hook은 인덱스에서 철자를 검사한다. Rust 검사는 working tree를 읽으므로,
//! 커밋이나 push에 들어가지 않는 빌드 입력이 있으면 그 검사 전에 멈춘다.

use std::io::{self, Read as _};
use std::process::Command;

use crate::checks::{self, Outcome};
use crate::git::{changed, git_lines, git_ok, staged_files};
use crate::{PRE_COMMIT, PRE_COMMIT_IF_MANIFEST, PRE_COMMIT_INDEX, PRE_PUSH};

/// 실제 빌드·검사 입력을 모두 등록한 뒤에만 경로에 따른 push 검사 생략을 켠다.
const FILTER_PUSH: bool = false;
/// 빌드와 검사 결과에 닿는 파일(git pathspec, workspace 루트 기준). `include_str!`과
/// 시험이 읽는 자료도 넣는다.
const BUILD_PATHS: &[&str] = &[
    "*.rs",
    "*.snap",
    "*Cargo.toml",
    "*Cargo.lock",
    "*clippy.toml",
    "*rustfmt.toml",
    ".cargo/config.toml",
    ".cargo/config",
    ".config/nextest.toml",
    ".github/workflows/ci.yml",
    ".github/workflows/advisories.yml",
    "rust-toolchain.toml",
    "rust-toolchain",
    "fuzz/rust-toolchain.toml",
    "deny.toml",
    "mise.toml",
    "bench/*.toml",
    "bench/node/calls-agent-loop.json",
    "crates/gitd-proto/proptest-regressions/*",
    "crates/spawn-tax-agent/profiles/*",
];
/// 의존성 설정. 이것이 바뀐 commit에서만 `PRE_COMMIT_IF_MANIFEST`가 돈다.
/// 바뀌면 commit hook이 advisories를 돌리는 파일. `mise.toml`은 cargo-deny version을 정한다.
const MANIFEST_PATHS: &[&str] = &["*Cargo.toml", "*Cargo.lock", "deny.toml", "mise.toml"];

pub(crate) fn pre_commit() -> Outcome {
    let staged = staged_files().map_err(|err| {
        eprintln!("commit stopped: could not read staged files for typos: {err}");
    })?;
    PRE_COMMIT_INDEX
        .iter()
        .try_for_each(|name| checks::check(name, staged.path()))?;
    if changed(&["--cached"], BUILD_PATHS)?.is_empty() {
        println!("skipped Rust checks: no build inputs staged");
        return Ok(());
    }
    let left = left_out(&[])?;
    if !left.is_empty() {
        eprintln!(
            "commit stopped: some changes or new files are not in the commit. The checks read the working tree, so they would not check what gets committed.\n\
             Stage the ones that belong in this commit, then commit again. Ask the user before committing, deleting, reverting or stashing a change you did not make: {}",
            left.join(" ")
        );
        return Err(());
    }
    checks::run_all(PRE_COMMIT)?;
    if changed(&["--cached"], MANIFEST_PATHS)?.is_empty() {
        Ok(())
    } else {
        checks::run_all(PRE_COMMIT_IF_MANIFEST)
    }
}

/// `hook_args`는 git이 주는 원격 이름과 URL이고, 손으로 부르면 비어 있다.
pub(crate) fn pre_push(hook_args: &[&str]) -> Outcome {
    // 손으로 부를 때는 닫히지 않는 stdin을 기다리지 않는다.
    if let [_, url] = hook_args {
        let mut input = String::new();
        io::stdin().read_to_string(&mut input).map_err(|err| {
            eprintln!("push stopped: could not read pushed refs: {err}");
        })?;
        // Git은 이미 최신인 push에도 hook을 부르지만 갱신할 ref가 없으면 한 줄도 주지 않는다.
        if input.is_empty() {
            println!("skipped push checks: no ref updates");
            return Ok(());
        }
        if !needs_push_checks(&input, url)? {
            return Ok(());
        }
    }
    let left = left_out(&["HEAD"])?;
    if !left.is_empty() {
        eprintln!(
            "pre-push stopped: some changes or new files are not committed. The checks read the working tree, so they would not check what gets pushed.\n\
             Commit the ones that belong in this push, then push again or rerun `cargo xtask pre-push`. Ask the user before committing, deleting, reverting or stashing a change you did not make: {}",
            left.join(" ")
        );
        return Err(());
    }
    checks::run_all(PRE_PUSH)
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

fn zero_oid(oid: &str) -> bool {
    oid.bytes().all(|b| b == b'0')
}

fn needs_push_checks(input: &str, url: &str) -> Result<bool, ()> {
    let mut heads = None;
    let mut needed = false;
    let mut updates = false;
    for line in input.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        let [source, new, target, old] = fields.as_slice() else {
            eprintln!("push stopped: expected four fields per pushed ref");
            return Err(());
        };
        if !valid_oid(new) || !valid_oid(old) || new.len() != old.len() {
            eprintln!("push stopped: invalid object ID");
            return Err(());
        }
        let deletion = zero_oid(new);
        // source에는 refs/heads/main~1 같은 표현식도 오므로 목적지만 ref 이름으로 검증한다.
        let valid_target = target.starts_with("refs/") && git_ok(&["check-ref-format", target]);
        if !valid_target || deletion != (*source == "(delete)") || (deletion && zero_oid(old)) {
            eprintln!("push stopped: invalid ref update");
            return Err(());
        }
        if deletion {
            continue;
        }
        updates = true;
        // annotated tag도 그 tag가 가리키는 commit으로 검사한다.
        let tip = git_lines(
            &["rev-parse", "--verify", &format!("{new}^{{commit}}")],
            &[],
        )?;
        let [commit] = tip.as_slice() else {
            return Err(());
        };
        if unrelated(commit, old, url, &mut heads) {
            continue;
        }
        if git_lines(&["rev-parse", "--verify", "HEAD"], &[])? != tip {
            eprintln!(
                "push stopped: a pushed commit is not the checked-out commit, so it could not be checked.\n\
                 Push only the checked-out branch, or push from a worktree where that commit is checked out: {commit}"
            );
            return Err(());
        }
        needed = true;
    }
    if updates && !needed {
        println!("skipped push checks: no new changes to registered build inputs");
    }
    Ok(needed)
}

/// 목적지에 이미 있는 commit이면 true. 기존 ref는 그 ref의 이전 tip만 뺀다. 다른 원격이나
/// 낡은 추적 ref는 근거가 되지 않는다.
fn unrelated(new: &str, old: &str, url: &str, heads: &mut Option<Vec<String>>) -> bool {
    if !git_lines(&["rev-parse", "--is-shallow-repository"], &[]).is_ok_and(|v| v == ["false"]) {
        return false;
    }
    let mut range = vec![new, "--not"];
    if zero_oid(old) {
        let known = heads.get_or_insert_with(|| destination_heads(url));
        if known.is_empty() {
            return false;
        }
        range.extend(known.iter().map(String::as_str));
    } else {
        if !git_ok(&["merge-base", "--is-ancestor", old, new]) {
            return false;
        }
        range.push(old);
    }
    // 다른 checkout이나 미커밋 편집에서 BUILD_PATHS가 달라졌으면 경로로 생략할 수 없다.
    if !FILTER_PUSH || !changed(&[new], &["xtask"]).is_ok_and(|paths| paths.is_empty()) {
        // 경로로 생략하지 않아도 이미 목적지에 있는 commit의 새 tag는 허용한다.
        let mut args = vec!["rev-list", "--max-count=1"];
        args.extend_from_slice(&range);
        return git_lines(&args, &[]).is_ok_and(|lines| lines.is_empty());
    }
    // merge의 새 조합은 경로별 이력에서 사라질 수 있다. 끝점이 같아도 중간 변경을 본다.
    let mut args = vec!["rev-list", "--max-count=1", "--merges"];
    args.extend_from_slice(&range);
    if !git_lines(&args, &[]).is_ok_and(|lines| lines.is_empty()) {
        return false;
    }
    let mut args = vec![
        "rev-list",
        "--max-count=1",
        "--no-renames",
        "--full-history",
    ];
    args.extend_from_slice(&range);
    args.push("--");
    git_lines(&args, BUILD_PATHS).is_ok_and(|lines| lines.is_empty())
}

/// 새 ref에는 이전 tip이 없으므로 목적지의 branch를 한 번 조회한다. push URL은 진단에 남기지 않는다.
fn destination_heads(url: &str) -> Vec<String> {
    let Ok(root) = git_lines(&["rev-parse", "--show-toplevel"], &[]) else {
        return Vec::new();
    };
    let [root] = root.as_slice() else {
        return Vec::new();
    };
    let Ok(out) = Command::new("git")
        .current_dir(root)
        .args(["ls-remote", "--heads", "--", url])
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(oid, name)| valid_oid(oid) && name.starts_with("refs/heads/"))
        .map(|(oid, _)| oid.to_owned())
        .collect()
}

/// index 또는 HEAD와 다른 빌드 입력과 git이 모르는 새 빌드 파일.
fn left_out(diff_args: &[&str]) -> Result<Vec<String>, ()> {
    let mut left = changed(diff_args, BUILD_PATHS)?;
    left.extend(git_lines(
        &["ls-files", "-z", "--others", "--exclude-standard", "--"],
        BUILD_PATHS,
    )?);
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::{valid_oid, zero_oid};

    #[test]
    fn object_ids_are_full_length_hex() {
        assert!(valid_oid(&"a".repeat(40)));
        assert!(valid_oid(&"0".repeat(64)));
        assert!(!valid_oid(&"a".repeat(39)));
        assert!(!valid_oid(&"g".repeat(40)));
        assert!(zero_oid(&"0".repeat(40)));
        assert!(!zero_oid(&"a".repeat(40)));
    }
}
