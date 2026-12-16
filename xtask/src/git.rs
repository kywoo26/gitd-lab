//! hook이 커밋과 push 대상을 읽는 git 호출.

use std::io::{self, Write as _};
use std::process::Command;

/// git 출력을 항목으로 나눈다. 경로를 받는 호출은 `-z`를 줘서, git이 따옴표로 감싸는 이름
/// (ASCII가 아닌 글자 등)도 그대로 받는다.
pub(crate) fn git_lines(args: &[&str], paths: &[&str]) -> Result<Vec<String>, ()> {
    match Command::new("git").args(args).args(paths).output() {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout)
            .split(['\0', '\n'])
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()),
        Ok(out) => {
            let _ = io::stderr().write_all(&out.stderr);
            eprintln!("failed: git {}", args.join(" "));
            Err(())
        }
        Err(err) => {
            eprintln!("failed: could not run git: {err}");
            Err(())
        }
    }
}

/// `git <args>`가 성공하는지만 본다.
pub(crate) fn git_ok(args: &[&str]) -> bool {
    Command::new("git")
        .args(args)
        .output()
        .is_ok_and(|out| out.status.success())
}

/// 바뀐 경로. `--relative`는 하위 workspace 밖에 따로 등록한 입력을 숨기므로 쓰지 않는다.
pub(crate) fn changed(revisions: &[&str], paths: &[&str]) -> Result<Vec<String>, ()> {
    let mut args = vec!["diff", "-z", "--name-only", "--no-relative", "--no-renames"];
    args.extend_from_slice(revisions);
    args.push("--");
    git_lines(&args, paths)
}
