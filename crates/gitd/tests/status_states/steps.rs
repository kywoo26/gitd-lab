//! The things that happen to a work tree, one step each. A step picks its
//! target with the case's random numbers and returns which one it picked,
//! for the report. Steps do not fail: one that no longer applies (the file
//! is gone, nothing is staged) does nothing.

use std::fs;

use super::corpus::{ATTRIBUTES, IGNORE_FILES, RULES, SETTINGS};
pub(crate) use super::corpus::{Rng, UNTRACKED};
use super::git_steps::{
    add, add_all, branch, commit, detach, flag, gitlink, head, history, index_format, index_only,
    intent_to_add, merge, mv, rebase, rm, rm_cached, settle, shadow, stash, upstream,
    upstream_gone, upstream_moves, upstream_moves_in_time,
};
use super::lab::{Lab, TRACKED};
use super::rule_steps::{
    commit_graph, driver, enter_git, loud_attributes, modules, odd, rule_file, shape,
    upstream_in_bytes,
};

pub(crate) struct Step {
    pub(crate) name: &'static str,
    pub(crate) run: fn(&mut Lab, &mut Rng) -> String,
}

fn append(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    if let Ok(mut content) = fs::read(lab.path(path)) {
        content.extend_from_slice(b"more\n");
        lab.write(path, &content);
    }
    path.to_owned()
}

/// Other bytes, the same length, within the second of the commit.
fn same_size(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    if let Ok(mut content) = fs::read(lab.path(path)) {
        if let Some(first) = content.first_mut() {
            *first = first.wrapping_add(1);
        }
        lab.write(path, &content);
    }
    path.to_owned()
}

/// The same bytes written again.
fn touch(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    if let Ok(content) = fs::read(lab.path(path)) {
        lab.write(path, &content);
    }
    path.to_owned()
}

fn eol(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    if let Ok(content) = fs::read(lab.path(path)) {
        let text = String::from_utf8_lossy(&content).into_owned();
        let flipped = if text.contains("\r\n") {
            text.replace("\r\n", "\n")
        } else {
            text.replace('\n', "\r\n")
        };
        lab.write(path, flipped.as_bytes());
    }
    path.to_owned()
}

fn delete(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    let _ = fs::remove_file(lab.path(path));
    path.to_owned()
}

fn chmod(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    #[cfg(unix)]
    if let Ok(metadata) = fs::metadata(lab.path(path)) {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = metadata.permissions().mode() ^ 0o111;
        let _ = fs::set_permissions(lab.path(path), fs::Permissions::from_mode(mode));
    }
    #[cfg(not(unix))]
    let _ = lab;
    path.to_owned()
}

/// A file becomes a link, or the link a file.
fn retype(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["a.txt", "link", "dir/c.txt", "run.sh", "link"]);
    #[cfg(unix)]
    {
        let was_link = fs::symlink_metadata(lab.path(path)).is_ok_and(|m| m.is_symlink());
        let _ = fs::remove_file(lab.path(path));
        if was_link {
            lab.write(path, b"a.txt");
        } else {
            let _ = std::os::unix::fs::symlink("b.txt", lab.path(path));
        }
    }
    #[cfg(not(unix))]
    let _ = lab;
    path.to_owned()
}

/// A file becomes a directory with a file in it.
fn to_directory(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.tracked();
    let _ = fs::remove_file(lab.path(path));
    lab.write(&format!("{path}/inside.txt"), b"inside\n");
    path.to_owned()
}

fn untracked(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(UNTRACKED);
    lab.write(path, b"new\n");
    path.to_owned()
}

/// Every tracked file of a directory goes and an untracked one comes.
fn hollow(lab: &mut Lab, rng: &mut Rng) -> String {
    let dir = rng.pick(&["dir/sub", "dir"]);
    for (path, _) in TRACKED {
        if path.starts_with(dir) {
            let _ = fs::remove_file(lab.path(path));
        }
    }
    lab.write(&format!("{dir}/left.txt"), b"left\n");
    (*dir).to_owned()
}

fn empty_directory(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["empty", "dir/empty", "fresh/void/deeper"]);
    let _ = fs::create_dir_all(lab.path(path));
    path.to_owned()
}

/// A repository inside the work tree, with or without a commit.
fn nested(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["nested", "dir/nested", "fresh/nested"]);
    let _ = fs::create_dir_all(lab.path(path));
    lab.command(&["init", "-q"])
        .current_dir(lab.path(path))
        .output()
        .unwrap();
    lab.write(&format!("{path}/file.txt"), b"nested\n");
    if rng.below(2) == 0 {
        lab.write(&format!("{path}/../beside.txt"), b"beside\n");
    }
    path.to_owned()
}

fn ignore(lab: &mut Lab, rng: &mut Rng) -> String {
    let (file, rule) = (rng.pick(IGNORE_FILES), rng.pick(RULES));
    let mut content = fs::read(lab.path(file)).unwrap_or_default();
    content.extend_from_slice(format!("{rule}\n").as_bytes());
    lab.write(file, &content);
    format!("{file}:{rule}")
}

fn attributes(lab: &mut Lab, rng: &mut Rng) -> String {
    let file = rng.pick(&[
        ".gitattributes",
        "dir/.gitattributes",
        ".git/info/attributes",
    ]);
    let rule = rng.pick(ATTRIBUTES);
    let mut content = fs::read(lab.path(file)).unwrap_or_default();
    content.extend_from_slice(format!("{rule}\n").as_bytes());
    lab.write(file, &content);
    format!("{file}:{rule}")
}

fn setting(lab: &mut Lab, rng: &mut Rng) -> String {
    let (key, value) = SETTINGS[rng.below(SETTINGS.len())];
    lab.git(&["config", key, value]);
    format!("{key}={value}")
}

/// An ignore file of the user's, outside the repository.
fn excludes_file(lab: &mut Lab, rng: &mut Rng) -> String {
    let rule = rng.pick(RULES);
    let file = lab.outside().join("ignore");
    fs::write(&file, format!("{rule}\n")).unwrap();
    lab.git(&["config", "core.excludesFile", file.to_str().unwrap()]);
    (*rule).to_owned()
}

/// Names that differ in case only, where the file system keeps them apart.
fn case(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["A.TXT", "DIR/c.txt", "Dir/New.txt", "B.txt"]);
    lab.write(path, b"case\n");
    (*path).to_owned()
}

/// The forms are asked in a subdirectory from here on: one with tracked
/// files, one that may not be there, new ones further down, one named
/// like a tracked file's beginning.
fn enter(lab: &mut Lab, rng: &mut Rng) -> String {
    let made = ["dir/sub/deep/er", "dir x/y", "di"];
    lab.cwd = rng.pick(&["dir", "dir/sub", "fresh", made[0], made[1], made[2]]);
    if made.contains(&lab.cwd) {
        let _ = fs::create_dir_all(lab.path(lab.cwd));
    }
    lab.cwd.to_owned()
}

/// A tracked file in an ignored place.
fn add_ignored(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["x.log", "build/out.o", "build/deep/in.txt"]);
    lab.write(path, b"kept\n");
    lab.git(&["add", "-f", "--", path]);
    (*path).to_owned()
}

const fn step(name: &'static str, run: fn(&mut Lab, &mut Rng) -> String) -> Step {
    Step { name, run }
}

/// A step listed more than once is drawn more often.
pub(crate) const STEPS: &[Step] = &[
    step("append", append),
    step("append", append),
    step("same size", same_size),
    step("same size", same_size),
    step("touch", touch),
    step("eol", eol),
    step("delete", delete),
    step("chmod", chmod),
    step("retype", retype),
    step("to directory", to_directory),
    step("untracked", untracked),
    step("untracked", untracked),
    step("untracked", untracked),
    step("hollow", hollow),
    step("empty directory", empty_directory),
    step("nested", nested),
    step("ignore", ignore),
    step("ignore", ignore),
    step("attributes", attributes),
    step("setting", setting),
    step("setting", setting),
    step("excludes file", excludes_file),
    step("add", add),
    step("add all", add_all),
    step("intent to add", intent_to_add),
    step("rm", rm),
    step("rm cached", rm_cached),
    step("mv", mv),
    step("flag", flag),
    step("commit", commit),
    step("commit", commit),
    step("stash", stash),
    step("detach", detach),
    step("branch", branch),
    step("upstream", upstream),
    step("upstream", upstream),
    step("upstream moves", upstream_moves),
    step("upstream moves in time", upstream_moves_in_time),
    step("upstream gone", upstream_gone),
    step("shadow", shadow),
    step("settle", settle),
    step("merge", merge),
    step("rebase", rebase),
    step("gitlink", gitlink),
    step("gitlink", gitlink),
    step("index only", index_only),
    step("index format", index_format),
    step("head", head),
    step("history", history),
    step("odd", odd),
    step("case", case),
    step("enter", enter),
    step("add ignored", add_ignored),
    step("rule file", rule_file),
    step("rule file", rule_file),
    step("loud attributes", loud_attributes),
    step("modules", modules),
    step("modules", modules),
    step("driver", driver),
    step("upstream in bytes", upstream_in_bytes),
    step("shape", shape),
    step("shape", shape),
    step("commit graph", commit_graph),
    step("enter git", enter_git),
];
