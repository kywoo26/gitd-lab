//! What surrounds a `status` call, against the real git: the commit
//! graph it looks HEAD up in, the directory it is asked in, and what
//! `GIT_OPTIONAL_LOCKS` says about the index. To cover one, add a line.

use std::fs;

use super::cases::{Case, DESKTOP, QUIET, case, config, git, run, write};
use super::common::{Expect, Harness};

use Expect::{Fallback, Native};

/// The tracked file with its content and another time: git refreshes
/// its index entry, and writes the index if it may. `git diff` reads the
/// file for that and would warn about its line endings where the system
/// has them converted, once.
fn stale(harness: &Harness) {
    config(harness, "core.autocrlf", "false");
    let path = harness.repo.path().join("tracked.txt");
    let file = fs::File::options().write(true).open(path).unwrap();
    let then = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    file.set_modified(then).unwrap();
}

/// Moves the git directory, and leaves nothing to list in it but the lock
/// that git itself holds while it looks for untracked files.
fn move_git_dir(harness: &Harness, to: &str) {
    git(harness, &["init", "-q", "--separate-git-dir", to]);
    let rules = "/meta/*\n!/meta/index.lock\n";
    write(harness, &format!("{to}/info/exclude"), rules);
    write(harness, "new.txt", "new\n");
}

const STATES: &[Case] = &[
    Case {
        args: &["-c", "core.fsmonitor=", "status", "--porcelain", "-uall"],
        ..case(
            "git directory in the tree",
            |h| move_git_dir(h, "meta"),
            Fallback,
        )
    },
    Case {
        args: &["ls-files", "--others", "--exclude-standard", "-z", "--"],
        ..case(
            "git directory in the tree",
            |h| move_git_dir(h, "meta"),
            Fallback,
        )
    },
    Case {
        args: &["status", "--porcelain", "-uno"],
        ..case(
            "git directory in the tree",
            |h| move_git_dir(h, "meta"),
            Native,
        )
    },
    case(
        "git directory elsewhere",
        |h| move_git_dir(h, "../meta"),
        Native,
    ),
    Case {
        cwd: ".git/w",
        ..case(
            "git directory in the tree, all of it in a `.git`",
            |h| {
                write(h, ".git/w/new.txt", "new\n");
                let init = ["init", "-q", "--separate-git-dir", ".git/w/meta", ".git/w"];
                git(h, &init);
                let commit = ["commit", "-q", "--allow-empty", "-m", "base"];
                git(h, &[&["-C", ".git/w"], &commit[..]].concat());
            },
            Fallback,
        )
    },
    // The same directory, by another name than that of the work tree.
    #[cfg(unix)]
    case(
        "git directory in the tree, through a link",
        |h| {
            move_git_dir(h, "meta");
            std::os::unix::fs::symlink(h.repo.path(), h.repo.path().join("../link")).unwrap();
            write(h, ".git", "gitdir: ../link/meta\n");
        },
        Fallback,
    ),
    // git looks HEAD up in the commit graph, and reports one it cannot load.
    case(
        "commit graph",
        |h| git(h, &["commit-graph", "write", "--reachable"]),
        Native,
    ),
    case(
        "commit graph git cannot load",
        |h| write(h, ".git/objects/info/commit-graph", "no commit graph\n"),
        Fallback,
    ),
    // Inside `.git` there is no work tree to git.
    Case {
        cwd: ".git",
        args: DESKTOP,
        ..case("in the repository's directory", |_| {}, Fallback)
    },
    Case {
        cwd: ".git/objects",
        args: DESKTOP,
        ..case("below the repository's directory", |_| {}, Fallback)
    },
    // GIT_OPTIONAL_LOCKS is a boolean to git, which dies of another value
    // unless `--no-optional-locks` has replaced it.
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..case("optional locks: no boolean", |_| {}, Fallback)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        args: QUIET,
        ..case("optional locks: no boolean, switched off", |_| {}, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "1")],
        ..case("optional locks: on", |_| {}, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "0")],
        ..case("optional locks: off", |_| {}, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "")],
        ..case("optional locks: empty", stale, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "FALSE")],
        ..case("optional locks: FALSE", stale, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "00")],
        ..case("optional locks: 00", stale, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "Yes")],
        ..case("optional locks: Yes", |_| {}, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "2")],
        ..case("optional locks: 2", |_| {}, Native)
    },
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "08")],
        ..case("optional locks: no number", |_| {}, Fallback)
    },
];

#[test]
fn what_surrounds_the_call_matches_git() {
    run(STATES, |_| {});
}
