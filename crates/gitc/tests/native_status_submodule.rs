//! `status` and `diff` in a repository with a checked-out submodule,
//! against the real git: the states of a submodule the daemon must tell
//! in-process, where git would start a `git status` inside it, and the
//! conditions under which the whole call is git's. Every case runs all the
//! forms; `gitc` prints what git prints in each. To cover a state, add a
//! line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

#[path = "common/status_cases.rs"]
mod cases;
mod common;

use std::fs;
use std::path::Path;

use cases::{Case, DESKTOP, DIFF, QUIET, V1, case, config, git, run, write};
use common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

/// git in a directory below the repository.
fn git_in(harness: &Harness, dir: &str, args: &[&str]) {
    let mut git = harness.command("git");
    let done = git.current_dir(harness.repo.path().join(dir)).args(args);
    let done = done.output().unwrap();
    assert!(done.status.success(), "git {args:?} in {dir}: {done:?}");
}

fn commit_in(harness: &Harness, dir: &str) {
    let commit = ["commit", "-q", "--no-gpg-sign", "--allow-empty", "-am", "more"];
    git_in(harness, dir, &commit);
}

/// Another commit in the submodule than the one the index records.
fn new_commit(harness: &Harness) {
    commit_in(harness, "module");
}

fn modified(harness: &Harness) {
    write(harness, "module/tracked.txt", "module modified\n");
}

fn untracked(harness: &Harness) {
    write(harness, "module/new.txt", "new\n");
}

/// A submodule in the submodule, committed there and recorded here.
fn nested(harness: &Harness) {
    let source = harness.repo.path().join("module/tracked.txt");
    let source = source.parent().unwrap().to_str().unwrap().to_owned();
    let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    git_in(harness, "module", &[&add[..], &[&source, "inner"]].concat());
    commit_in(harness, "module");
    git(harness, &["add", "module"]);
    git(harness, &["commit", "-q", "--no-gpg-sign", "-m", "nested"]);
}

/// The stat data of an unchanged file in the submodule no longer matches
/// its index, which the status git runs there would write anew.
fn stale(harness: &Harness) {
    let path = harness.repo.path().join("module/tracked.txt");
    let content = fs::read(&path).unwrap();
    let old = fs::File::options().write(true).open(&path).unwrap();
    let before = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    old.set_modified(before).unwrap();
    git_in(harness, "module", &["update-index", "--refresh"]);
    fs::write(&path, content).unwrap();
}

/// The directory git keeps the submodule's repository in.
fn module_dir(harness: &Harness) -> &Path {
    harness.repo.path()
}

fn in_module_dir(harness: &Harness, path: &str, content: &str) {
    let path = module_dir(harness).join(".git/modules/module").join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

const fn dirty(name: &'static str, setup: fn(&Harness), expect: Expect) -> Case {
    Case {
        fixture: Fixture::SubmoduleClean,
        ..case(name, setup, expect)
    }
}

const STATES: &[Case] = &[
    // What git learns of a checked-out submodule.
    dirty("clean", |_| {}, Native),
    dirty("new commit", new_commit, Native),
    dirty("modified file", modified, Native),
    dirty("untracked file", untracked, Native),
    dirty(
        "new commit, modified and untracked",
        |h| {
            new_commit(h);
            modified(h);
            untracked(h);
        },
        Native,
    ),
    dirty(
        "staged inside",
        |h| {
            modified(h);
            git_in(h, "module", &["add", "tracked.txt"]);
        },
        Native,
    ),
    dirty(
        "deleted inside",
        |h| fs::remove_file(h.repo.path().join("module/tracked.txt")).unwrap(),
        Native,
    ),
    dirty(
        "ignored file inside",
        |h| {
            write(h, "module/.git/info/exclude", "");
            in_module_dir(h, "info/exclude", "*.log\n");
            write(h, "module/build.log", "log\n");
        },
        Native,
    ),
    dirty(
        "untracked files not shown inside",
        |h| {
            untracked(h);
            git_in(h, "module", &["config", "status.showUntrackedFiles", "no"]);
        },
        Native,
    ),
    // A submodule in the submodule.
    dirty("nested, clean", nested, Native),
    dirty(
        "nested with an untracked file",
        |h| {
            nested(h);
            write(h, "module/inner/new.txt", "new\n");
        },
        Native,
    ),
    dirty(
        "nested with a modified file",
        |h| {
            nested(h);
            write(h, "module/inner/tracked.txt", "inner modified\n");
        },
        Native,
    ),
    dirty(
        "nested at a new commit, with an untracked file beside it",
        |h| {
            nested(h);
            commit_in(h, "module/inner");
            untracked(h);
        },
        Native,
    ),
    // Not checked out, or gone.
    dirty(
        "not initialized",
        |h| git(h, &["submodule", "deinit", "-q", "-f", "module"]),
        Native,
    ),
    dirty(
        "directory gone",
        |h| fs::remove_dir_all(h.repo.path().join("module")).unwrap(),
        Native,
    ),
    // HEAD against the index: the commit alone.
    dirty(
        "new commit, staged",
        |h| {
            new_commit(h);
            git(h, &["add", "module"]);
        },
        Native,
    ),
    dirty(
        "new commit, staged, and another since",
        |h| {
            new_commit(h);
            git(h, &["add", "module"]);
            new_commit(h);
            untracked(h);
        },
        Native,
    ),
    dirty(
        "removed from the index",
        |h| git(h, &["rm", "-q", "--cached", "module"]),
        Native,
    ),
    Case {
        fixture: Fixture::SubmoduleModified,
        ..case("the fixture with a modified file", |_| {}, Native)
    },
    // The forms look at a submodule in their own ways.
    Case {
        args: DIFF,
        ..dirty("diff: modified file", modified, Native)
    },
    Case {
        args: DIFF,
        ..dirty("diff: untracked file", untracked, Native)
    },
    Case {
        args: V1,
        ..dirty("first format: untracked file", untracked, Native)
    },
    Case {
        args: &["status", "--porcelain=v2", "-uno"],
        ..dirty("no untracked files: untracked file", untracked, Native)
    },
    // A setting that makes git look at submodules in another way.
    dirty(
        "ignore in .gitmodules",
        |h| {
            modified(h);
            git(h, &["config", "-f", ".gitmodules", "submodule.module.ignore", "dirty"]);
        },
        Fallback,
    ),
    dirty(
        "ignore in the configuration",
        |h| {
            modified(h);
            config(h, "submodule.module.ignore", "all");
        },
        Fallback,
    ),
    dirty(
        "diff.ignoreSubmodules",
        |h| {
            untracked(h);
            config(h, "diff.ignoreSubmodules", "untracked");
        },
        Fallback,
    ),
    // What the status inside would say on stderr, or die of.
    #[cfg(unix)]
    dirty(
        "ignore file inside is a link",
        |h| std::os::unix::fs::symlink("missing", h.repo.path().join("module/.gitignore")).unwrap(),
        Fallback,
    ),
    dirty(
        "attribute name git rejects inside",
        |h| {
            write(h, "module/.gitattributes", "* [\n");
            modified(h);
        },
        Fallback,
    ),
    dirty(
        "commit graph git cannot load inside",
        |h| in_module_dir(h, "objects/info/commit-graph", "no commit graph\n"),
        Fallback,
    ),
];

/// Cases that turn on what the request says about locks.
const LOCKS: &[Case] = &[
    dirty("stale stat data inside", stale, Fallback),
    Case {
        args: QUIET,
        ..dirty("stale stat data inside, locks off", stale, Native)
    },
    Case {
        args: DESKTOP,
        ..dirty("stale stat data inside, locks off, -z", stale, Native)
    },
    Case {
        args: DIFF,
        ..dirty("diff: stale stat data inside", stale, Fallback)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "0")],
        ..dirty("diff: stale stat data inside, locks off", stale, Native)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..dirty("diff: no boolean for the locks", |_| {}, Fallback)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..dirty("diff: no boolean for the locks, new commit", new_commit, Native)
    },
];

/// The system's line endings are not what these cases are about.
fn without_system_line_endings(harness: &Harness) {
    config(harness, "core.autocrlf", "false");
}

#[test]
fn submodule_states_match_git() {
    run(STATES, without_system_line_endings);
}

#[test]
fn what_the_status_inside_may_write_matches_git() {
    run(LOCKS, without_system_line_endings);
}
