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
#[path = "status_submodule/conditions.rs"]
mod conditions;
#[path = "common/status_line_endings.rs"]
mod line_endings;
#[path = "status_submodule/options.rs"]
mod options;

use std::fs;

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
    let commit = [
        "commit",
        "-q",
        "--no-gpg-sign",
        "--allow-empty",
        "-am",
        "more",
    ];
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

/// Check out an indexed link as a file and put its timestamp exactly at
/// the child index timestamp, independently of filesystem and clone speed.
fn racy_link(h: &Harness) {
    git_in(h, "module", &["config", "core.symlinks", "false"]);
    write(h, "module/link", "$Id: abc $");
    let blob = h.git(&["-C", "module", "hash-object", "-w", "link"]);
    assert!(blob.status.success());
    let oid = std::str::from_utf8(&blob.stdout).unwrap().trim();
    git_in(
        h,
        "module",
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{oid},link"),
        ],
    );
    git_in(
        h,
        "module",
        &["update-index", "--refresh", "--force-write-index"],
    );
    commit_in(h, "module");
    git(h, &["add", "module"]);
    git(h, &["commit", "-qm", "record link"]);
    let stamp = h
        .repo
        .path()
        .join("module/link")
        .metadata()
        .unwrap()
        .modified()
        .unwrap();
    fs::File::options()
        .write(true)
        .open(h.repo.path().join(".git/modules/module/index"))
        .unwrap()
        .set_modified(stamp)
        .unwrap();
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

fn in_module_dir(harness: &Harness, path: &str, content: &str) {
    let path = harness.repo.path().join(".git/modules/module").join(path);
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
    dirty("racy plain-file link inside", racy_link, Native),
    dirty("diverged superproject", cases::side_branch, Native),
    dirty("new commit", new_commit, Native),
    dirty(
        "HEAD through another symbolic ref",
        |h| {
            new_commit(h);
            let alias = ["symbolic-ref", "refs/heads/alias", "refs/heads/main"];
            git_in(h, "module", &alias);
            git_in(h, "module", &["symbolic-ref", "HEAD", "refs/heads/alias"]);
        },
        Native,
    ),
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
];

/// The system's line endings are not what these cases are about.
fn without_system_line_endings(harness: &Harness) {
    config(harness, "core.autocrlf", "false");
}

#[test]
fn submodule_states_match_git() {
    for state in STATES {
        for locks in [false, true] {
            let mut h = Harness::new(state.fixture);
            h.name = format!("{} locks off={locks}", state.name);
            if locks {
                h.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
            }
            without_system_line_endings(&h);
            (state.setup)(&h);
            for args in [cases::V2_BRANCH, DESKTOP, V1, DIFF] {
                h.assert(args, Native);
            }
        }
    }
    run(conditions::REFUSALS, without_system_line_endings);
}

/// git hands the caller's `-c` on to the status it runs inside.
#[test]
fn leading_settings_reach_the_status_inside() {
    let h = Harness::new(Fixture::SubmoduleClean);
    without_system_line_endings(&h);
    nested(&h);
    untracked(&h);
    write(&h, "module/inner/new.txt", "new\n");
    write(&h, "ignore", "new.txt\n");
    let ignore = h.repo.path().join("ignore");
    let ignore = format!("core.excludesFile={}", ignore.display());
    let none = "status.showUntrackedFiles=no";
    let cases: &[(&[&str], Expect)] = &[
        (&[none], Native),
        (&[none, "status.showUntrackedFiles=all"], Native),
        (&[&ignore, r#"core.editor="a b" c"#], Native),
        // Only the status inside a diff reads this one, overridden or not.
        (&["status.branch=bogus", "status.branch=false"], Fallback),
        (&["color.status.header=bogus"], Fallback),
    ];
    for opposite in ["all", "no"] {
        for (settings, expect) in cases {
            for args in [cases::V2_BRANCH, DESKTOP, V1, DIFF] {
                let settings = settings.iter().flat_map(|setting| ["-c", *setting]);
                let argv: Vec<&str> = settings.chain(args.iter().copied()).collect();
                h.assert(&argv, *expect);
            }
        }
        let inside = ["config", "status.showUntrackedFiles", opposite];
        git_in(&h, "module", &inside);
        modified(&h);
    }
}

#[test]
fn files_inside_that_differ_in_line_endings_match_git() {
    let harness = Harness::new(Fixture::SubmoduleClean);
    without_system_line_endings(&harness);
    let forms = [V1, cases::V2_BRANCH, DESKTOP, DIFF];
    line_endings::check(&harness, "module", "tracked.txt", &forms);
}

#[test]
fn what_the_status_inside_may_write_matches_git() {
    for case in conditions::LOCKS {
        let mut h = Harness::new(case.fixture);
        case.name.clone_into(&mut h.name);
        h.env = case
            .env
            .iter()
            .map(|&(k, v)| (k.into(), v.into()))
            .collect();
        without_system_line_endings(&h);
        (case.setup)(&h);
        h.assert_route(case.args, case.expect, None);
    }
}
