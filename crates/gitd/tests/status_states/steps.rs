//! The things that happen to a work tree, one step each. A step picks its
//! target with the case's random numbers and returns which one it picked,
//! for the report. Steps do not fail: one that no longer applies (the file
//! is gone, nothing is staged) does nothing.

use std::fs;

use super::git_steps::{
    add, add_all, branch, commit, detach, flag, gitlink, head, history, index_format, index_only,
    intent_to_add, merge, mv, rebase, rm, rm_cached, settle, shadow, stash, upstream,
    upstream_gone, upstream_moves, upstream_moves_in_time,
};
use super::lab::{Lab, TRACKED};
use super::rule_steps::{
    driver, enter_git, loud_attributes, modules, rule_file, upstream_in_bytes,
};

/// xorshift: the same cases on every run and platform.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }

    pub(crate) fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }

    pub(crate) fn tracked(&mut self) -> &'static str {
        TRACKED[self.below(TRACKED.len())].0
    }
}

pub(crate) struct Step {
    pub(crate) name: &'static str,
    pub(crate) run: fn(&mut Lab, &mut Rng) -> String,
}

pub(crate) const UNTRACKED: &[&str] = &[
    "new.txt",
    "dir/new.txt",
    "fresh/one.txt",
    "fresh/deep/two.txt",
    "fresh/.hidden",
    "x.log",
    "dir/sub/y.log",
    "build/out.o",
    "sp dir/f g.txt",
    "\u{c720}\u{b2c8}/\u{cf54}\u{b4dc}.txt",
    "important.txt",
    "zz/only.log",
];
const RULES: &[&str] = &[
    "*.txt",
    "/new.txt",
    "fresh/",
    "!important.txt",
    "dir/sub/",
    "*.o",
    "/dir/*.txt",
    "**/deep",
    "new*",
    "sp*",
    "fresh/*",
    "!fresh/one.txt",
    "\\!important.txt",
    "[a-c].txt",
];
const IGNORE_FILES: &[&str] = &[
    ".gitignore",
    ".git/info/exclude",
    "dir/.gitignore",
    "fresh/.gitignore",
];
const ATTRIBUTES: &[&str] = &[
    "* text=auto",
    "*.txt text",
    "*.txt eol=crlf",
    "*.txt eol=lf",
    "* text=auto eol=lf",
    "*.txt -text",
    "*.dat binary",
    "crlf.txt text",
    "*.txt filter=upper",
    "*.txt ident",
    "*.txt working-tree-encoding=UTF-16",
    "*.txt crlf",
];
const SETTINGS: &[(&str, &str)] = &[
    ("core.autocrlf", "true"),
    ("core.autocrlf", "input"),
    ("core.eol", "crlf"),
    ("core.safecrlf", "true"),
    ("core.quotePath", "false"),
    ("core.fileMode", "false"),
    ("core.symlinks", "false"),
    ("core.ignoreCase", "true"),
    ("core.trustctime", "false"),
    ("core.checkStat", "minimal"),
    ("core.untrackedCache", "true"),
    ("core.sparseCheckout", "true"),
    ("status.showUntrackedFiles", "no"),
    ("status.showUntrackedFiles", "all"),
    ("status.showStash", "true"),
    ("status.renames", "false"),
    ("status.renames", "copies"),
    ("diff.renames", "copies"),
    ("status.relativePaths", "false"),
    ("status.branch", "true"),
    ("status.short", "true"),
    ("status.aheadBehind", "false"),
    ("filter.upper.clean", "tr a-z A-Z"),
    ("branch.main.remote", "."),
    ("branch.main.merge", "refs/heads/side"),
    (
        "remote.origin.fetch",
        "+refs/heads/main:refs/remotes/origin/other",
    ),
];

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

/// Things in the work tree that are neither file, link nor directory, or
/// that cannot be read, and links to other places.
fn odd(lab: &mut Lab, rng: &mut Rng) -> String {
    let what = rng.below(6);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        match what {
            0 => {
                let _ = std::process::Command::new("mkfifo")
                    .arg(lab.path("pipe"))
                    .status();
            }
            1 => {
                lab.write("locked/file.txt", b"locked\n");
                let none = fs::Permissions::from_mode(0o000);
                let _ = fs::set_permissions(lab.path("locked"), none);
            }
            2 => drop(symlink("nowhere", lab.path("dangling"))),
            3 => drop(symlink("dir", lab.path("to-dir"))),
            4 => {
                // A link where a directory with tracked files was.
                lab.write("elsewhere/c.txt", b"charlie\n");
                let _ = fs::remove_dir_all(lab.path("dir"));
                drop(symlink("elsewhere", lab.path("dir")));
            }
            _ => lab.write("fresh/.git", b"gitdir: nowhere\n"),
        }
    }
    #[cfg(not(unix))]
    lab.write("fresh/.git", b"gitdir: nowhere\n");
    what.to_string()
}

/// Names that differ in case only, where the file system keeps them apart.
fn case(lab: &mut Lab, rng: &mut Rng) -> String {
    let path = rng.pick(&["A.TXT", "DIR/c.txt", "Dir/New.txt", "B.txt"]);
    lab.write(path, b"case\n");
    (*path).to_owned()
}

/// The forms are asked in a subdirectory from here on.
fn enter(lab: &mut Lab, rng: &mut Rng) -> String {
    lab.cwd = rng.pick(&["dir", "dir/sub", "fresh"]);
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
    step("enter git", enter_git),
];
