//! Steps that change the index, the refs or the settings through git.

use std::fs;
use std::time::{Duration, SystemTime};

use super::lab::Lab;
use super::steps::{Rng, UNTRACKED};

pub(crate) fn add(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    lab.git(&["add", "--", path]);
    path.to_owned()
}

pub(crate) fn add_all(lab: &mut Lab, _: &mut Rng) -> String {
    lab.git(&["add", "--all"]);
    String::new()
}

pub(crate) fn intent_to_add(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(UNTRACKED);
    lab.write(path, b"intended\n");
    lab.git(&["add", "-N", "--", path]);
    path.to_owned()
}

pub(crate) fn rm(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    lab.git(&["rm", "-q", "-f", "--", path]);
    path.to_owned()
}

pub(crate) fn rm_cached(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    lab.git(&["rm", "-q", "--cached", "--", path]);
    path.to_owned()
}

pub(crate) fn mv(lab: &mut Lab, rng: &mut Rng) -> String {
    let (from, to) = (rng.tracked(), rng.pick(&["moved.txt", "dir/moved.txt"]));
    lab.git(&["mv", "--", from, to]);
    format!("{from}>{to}")
}

pub(crate) fn flag(lab: &mut Lab, rng: &mut Rng) -> String {
    let (path, flag) = (
        rng.tracked(),
        rng.pick(&["--assume-unchanged", "--skip-worktree"]),
    );
    lab.git(&["update-index", flag, "--", path]);
    format!("{path}{flag}")
}

pub(crate) fn commit(lab: &mut Lab, _: &mut Rng) -> String {
    lab.commit("next");
    String::new()
}

pub(crate) fn stash(lab: &mut Lab, _: &mut Rng) -> String {
    lab.git(&[&IDENTITY[..], &["stash"]].concat());
    String::new()
}

pub(crate) fn detach(lab: &mut Lab, rng: &mut Rng) -> String {
    let to = rng.pick(&["HEAD", "main", "HEAD~0"]);
    lab.git(&["checkout", "-q", "--detach", to]);
    (*to).to_owned()
}

pub(crate) fn branch(lab: &mut Lab, rng: &mut Rng) -> String {
    let name = rng.pick(&["topic", "side", "feature/x", "origin/main", "HEAD"]);
    lab.git(&["checkout", "-q", "-b", name]);
    (*name).to_owned()
}

/// `origin/<branch>` at HEAD, tracked by the current branch.
pub(crate) fn upstream(lab: &mut Lab, _: &mut Rng) -> String {
    let head = lab.git(&["symbolic-ref", "--short", "HEAD"]);
    let name = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    if name.is_empty() {
        return name;
    }
    lab.git(&[
        "config",
        "remote.origin.url",
        "https://example.invalid/x.git",
    ]);
    let fetch = "+refs/heads/*:refs/remotes/origin/*";
    lab.git(&["config", "remote.origin.fetch", fetch]);
    lab.git(&["update-ref", &format!("refs/remotes/origin/{name}"), "HEAD"]);
    lab.git(&["config", &format!("branch.{name}.remote"), "origin"]);
    let merge = format!("refs/heads/{name}");
    lab.git(&["config", &format!("branch.{name}.merge"), &merge]);
    name
}

/// A commit on top of every remote-tracking branch.
pub(crate) fn upstream_moves(lab: &mut Lab, _: &mut Rng) -> String {
    commit_upstream(lab, "")
}

/// The same, dated long ago (older than its parent) or far ahead.
pub(crate) fn upstream_moves_in_time(lab: &mut Lab, rng: &mut Rng) -> String {
    commit_upstream(lab, rng.pick(&["946684800 +0000", "4102444800 +0000"]))
}

fn commit_upstream(lab: &Lab, date: &str) -> String {
    let refs = lab.git(&["for-each-ref", "--format=%(refname)", "refs/remotes"]);
    for name in String::from_utf8_lossy(&refs.stdout).lines() {
        let tree = format!("{name}^{{tree}}");
        let args = ["commit-tree", &tree, "-p", name, "-m", "theirs"];
        let mut commit = lab.command(&[&IDENTITY[..], &args[..]].concat());
        if !date.is_empty() {
            commit.env("GIT_COMMITTER_DATE", date);
        }
        let output = commit.output().unwrap();
        let id = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        lab.git(&["update-ref", name, &id]);
    }
    date.to_owned()
}

pub(crate) fn upstream_gone(lab: &mut Lab, _: &mut Rng) -> String {
    lab.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    String::new()
}

/// A ref that makes the short name of the upstream ambiguous.
pub(crate) fn shadow(lab: &mut Lab, rng: &mut Rng) -> String {
    let name = rng.pick(&[
        "refs/heads/origin/main",
        "refs/tags/origin/main",
        "refs/tags/main",
    ]);
    lab.git(&["update-ref", name, "HEAD"]);
    (*name).to_owned()
}

/// Makes every file older than the index and lets git refresh it, so that
/// no entry is as new as the index.
pub(crate) fn settle(lab: &mut Lab, _: &mut Rng) -> String {
    let before = SystemTime::now() - Duration::from_secs(5);
    let files = lab.git(&["ls-files", "-z"]);
    for path in files.stdout.split(|&byte| byte == 0) {
        let path = lab.path(&String::from_utf8_lossy(path));
        if let Ok(file) = fs::File::options().write(true).open(path) {
            let _ = file.set_modified(before);
        }
    }
    lab.git(&["status"]);
    String::new()
}

const IDENTITY: [&str; 4] = ["-c", "user.name=T", "-c", "user.email=t@example.invalid"];

/// A merge that stops: with a conflict in `a.txt`, or before its commit.
pub(crate) fn merge(lab: &mut Lab, rng: &mut Rng) -> String {
    let conflict = rng.below(2) == 0;
    lab.git(&["checkout", "-q", "-b", "other"]);
    lab.write(if conflict { "a.txt" } else { "other.txt" }, b"theirs\n");
    lab.git(&["add", "--all"]);
    lab.commit("theirs");
    lab.git(&["checkout", "-q", "-"]);
    lab.write(if conflict { "a.txt" } else { "ours.txt" }, b"ours\n");
    lab.git(&["add", "--all"]);
    lab.commit("ours");
    let merge = ["merge", "-q", "--no-commit", "--no-ff", "other"];
    lab.git(&[&IDENTITY[..], &merge[..]].concat());
    format!("conflict={conflict}")
}

/// A rebase that stops at a conflict in `b.txt`.
pub(crate) fn rebase(lab: &mut Lab, _: &mut Rng) -> String {
    lab.git(&["checkout", "-q", "-b", "rebased"]);
    lab.write("b.txt", b"rebased\n");
    lab.git(&["add", "--all"]);
    lab.commit("rebased");
    lab.git(&["checkout", "-q", "-"]);
    lab.write("b.txt", b"onto\n");
    lab.git(&["add", "--all"]);
    lab.commit("onto");
    lab.git(&["checkout", "-q", "rebased"]);
    lab.git(&[&IDENTITY[..], &["rebase", "-q", "-"]].concat());
    String::new()
}

/// A submodule entry: without its directory, with an empty one (not
/// checked out), or with a repository in it.
pub(crate) fn gitlink(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["module", "dir/module"]);
    match rng.below(4) {
        0 => {}
        1 => {
            let _ = fs::create_dir_all(lab.path(path));
            let init = lab
                .command(&["init", "-q"])
                .current_dir(lab.path(path))
                .output();
            init.unwrap();
        }
        _ => drop(fs::create_dir_all(lab.path(path))),
    }
    let head = lab.git(&["rev-parse", "HEAD"]);
    let entry = format!(
        "160000,{},{path}",
        String::from_utf8_lossy(&head.stdout).trim()
    );
    lab.git(&["update-index", "--add", "--cacheinfo", &entry]);
    (*path).to_owned()
}

/// Index entries without stat data, or one with another file's blob.
pub(crate) fn index_only(lab: &mut Lab, rng: &mut Rng) -> String {
    if rng.below(2) == 0 {
        lab.git(&["read-tree", "HEAD"]);
        return "read-tree".to_owned();
    }
    let (from, to) = (rng.tracked(), rng.tracked());
    let blob = lab.git(&["rev-parse", &format!("HEAD:{from}")]);
    let entry = format!(
        "100644,{},{to}",
        String::from_utf8_lossy(&blob.stdout).trim()
    );
    lab.git(&["update-index", "--cacheinfo", &entry]);
    format!("{from}>{to}")
}

pub(crate) fn index_format(lab: &mut Lab, rng: &mut Rng) -> String {
    let how: &[&str] = match rng.below(4) {
        0 => &["update-index", "--split-index"],
        1 => &["sparse-checkout", "set", "dir"],
        2 => &["update-index", "--index-version", "4"],
        _ => &["update-index", "--untracked-cache"],
    };
    lab.git(how);
    how.join(" ")
}

/// HEAD on a branch without a commit, through another symbolic ref, or
/// with packed refs.
pub(crate) fn head(lab: &mut Lab, rng: &mut Rng) -> String {
    let how: &[&str] = match rng.below(4) {
        0 => &["checkout", "-q", "--orphan", "unborn"],
        1 => &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
        2 => &["symbolic-ref", "HEAD", "refs/heads/alias"],
        _ => &["pack-refs", "--all"],
    };
    lab.git(how);
    how.join(" ")
}

pub(crate) fn history(lab: &mut Lab, rng: &mut Rng) -> String {
    let how: &[&str] = match rng.below(3) {
        0 => &["replace", "--graft", "HEAD"],
        1 => &["config", "--add", "branch.main.merge", "refs/heads/other"],
        _ => &["tag", "-a", "-m", "tag", "v1"],
    };
    lab.git(&[&IDENTITY[..], how].concat());
    how.join(" ")
}
