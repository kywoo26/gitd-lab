//! hook이 커밋과 push 대상을 읽는 git 호출.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::process::{Command, Stdio};

/// git 출력을 항목으로 나눈다. 경로를 받는 호출은 `-z`를 줘서, git이 따옴표로 감싸는 이름
/// (ASCII가 아닌 글자 등)도 그대로 받는다.
pub(crate) fn git_lines(args: &[&str], patterns: &[&str]) -> Result<Vec<String>, ()> {
    let mut git = Command::new("git");
    if !patterns.is_empty() {
        // 훅이 정한 패턴은 Git 기본 규칙으로 해석한다. 호출자가 선택한 인덱스는 그대로 쓴다.
        git.env_remove("GIT_LITERAL_PATHSPECS")
            .env_remove("GIT_GLOB_PATHSPECS")
            .env_remove("GIT_NOGLOB_PATHSPECS")
            .env_remove("GIT_ICASE_PATHSPECS");
    }
    match git.args(args).args(patterns).output() {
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

/// 일부만 stage한 문서와 설정도 커밋할 내용 그대로 검사한다. 삭제된 경로를 빼고
/// 이름에 줄바꿈이나 UTF-8이 아닌 바이트가 있어도 되도록 NUL 구분을 유지한다.
pub(crate) fn staged_files() -> io::Result<tempfile::TempDir> {
    let mut files = Command::new("git")
        .args([
            "diff",
            "--cached",
            "--name-only",
            "--no-relative",
            "--no-renames",
            "--diff-filter=d",
            "-z",
        ])
        .stderr(Stdio::inherit())
        .output()?;
    if !files.status.success() {
        return Err(io::Error::other("git diff --cached failed"));
    }
    // git --literal-pathspecs commit에서는 제외 패턴도 파일명으로 해석된다.
    // 경로를 제한하지 않고 목록에 없는 설정만 덧붙인다.
    if !files
        .stdout
        .split(|&byte| byte == 0)
        .any(|path| path == b".typos.toml")
    {
        files.stdout.extend_from_slice(b".typos.toml\0");
    }

    std::fs::create_dir_all(".scratch")?;
    let dir = tempfile::tempdir_in(".scratch")?;
    let mut prefix = OsString::from("--prefix=");
    prefix.push(dir.path());
    prefix.push("/");
    let mut checkout = Command::new("git")
        .args(["checkout-index", "-z", "--stdin"])
        .arg(prefix)
        .stdin(Stdio::piped())
        .spawn()?;
    let sent = checkout
        .stdin
        .as_mut()
        .ok_or_else(|| io::Error::other("no stdin"))?
        .write_all(&files.stdout);
    if !checkout.wait()?.success() {
        return Err(io::Error::other("git checkout-index failed"));
    }
    sent?;
    Ok(dir)
}
