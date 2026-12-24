//! `status` against the real git: the states the daemon must answer
//! in-process, and a case for every condition under which it hands the
//! call back. `gitc` prints what git prints in all of them. To cover a
//! state or a condition, add a line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

#[path = "common/status_around.rs"]
mod around;
#[path = "common/status_cases.rs"]
mod cases;
mod common;
#[path = "common/status_index_attributes.rs"]
mod index_attributes;
#[path = "common/status_line_endings.rs"]
mod line_endings;
#[path = "common/quote_path.rs"]
mod quote_path;
#[path = "common/status_rule_shapes.rs"]
mod rule_shapes;
#[path = "common/status_rules.rs"]
mod rules;
#[path = "common/status_stat.rs"]
mod stat;
#[path = "common/status_zero_size.rs"]
mod zero_size;

use std::fs;

use cases::{Case, DESKTOP, QUIET, V1, V2_BRANCH, case, config, git, run, side_branch, write};
use common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

/// Every fixture, and what the daemon does with a status form there.
const FIXTURES: &[(Fixture, Expect)] = &[
    (Fixture::Clean, Native),
    (Fixture::Modified, Native),
    (Fixture::Staged, Native),
    (Fixture::Untracked, Native),
    (Fixture::Deleted, Native),
    (Fixture::DetachedHead, Native),
    (Fixture::AheadBehind, Native),
    (Fixture::SpecialPaths, Native),
    (Fixture::Merges, Native),
    (Fixture::PackedRefs, Native),
    (Fixture::LinkedWorktree, Native),
    // No upstream, so history is not walked.
    (Fixture::Shallow, Native),
    // git reads HEAD's commit and tree through the replace refs.
    (Fixture::Replaced, Fallback),
    // git looks for renames when something is added and something deleted.
    (Fixture::Renamed, Fallback),
    (Fixture::Unborn, Fallback),
    (Fixture::MergeConflict, Fallback),
    (Fixture::SubmoduleClean, Native),
    (Fixture::SubmoduleModified, Native),
    (Fixture::SparseIndex, Fallback),
    (Fixture::Reftable, Fallback),
    (Fixture::AmbiguousHead, Fallback),
];

#[test]
fn forms_match_git_in_every_fixture() {
    let spellings: &[&[&str]] = &[
        V2_BRANCH,
        &["status", "--porcelain"],
        &["status", "--porcelain", "-z"],
        DESKTOP,
        QUIET,
        &["status", "--porcelain=2"],
        &["status", "--branch", "--porcelain=v2", "-z"],
        &["status", "--porcelain=v2", "-uno"],
        &["status", "--porcelain=v2", "-unormal"],
        &["status", "--porcelain=v2", "-uall"],
        &["status", "--porcelain=v2", "--untracked-files=no"],
        &["status", "--porcelain=v2", "--untracked-files=normal"],
        // Without a format, `-z` is the first porcelain format.
        &["status", "-z"],
        &["status", "-z", "-uall"],
        &["status", "-uno", "-z"],
        &["status", "--untracked-files=normal", "-z"],
    ];
    // Not forms. git also accepts these; the daemon hands them back.
    let others: &[&[&str]] = &[
        &["status"],
        &["status", "-z", "-b"],
        &["status", "--porcelain=v2", "--show-stash"],
        &["status", "--porcelain=v2", "-u"],
        &["status", "--porcelain=v2", "--", "."],
    ];
    for &(fixture, expect) in FIXTURES {
        if fixture.skip_reason().is_some() {
            continue;
        }
        let harness = Harness::new(fixture);
        for args in spellings {
            harness.assert(args, expect);
        }
        for args in others {
            harness.assert(args, Fallback);
        }
    }
}

/// Changes above, beside and below a directory three levels down, and a
/// file that is deleted and has that directory's name... beside it.
fn below(harness: &Harness) {
    write(harness, "dir/deep/er/new.txt", "new\n");
    write(harness, "dir/deep/beside.txt", "new\n");
    write(harness, "dir/new.txt", "new\n");
    write(harness, "dirx/new.txt", "new\n");
    write(harness, "top new.txt", "new\n");
    write(harness, "tracked.txt", "changed\n");
}

const STATES: &[Case] = &[
    // Paths are relative to the caller's directory unless `-z` is given.
    Case {
        cwd: "dir",
        ..case("subdirectory", below, Native)
    },
    // Windows has no file names with a quote in them.
    #[cfg(unix)]
    Case {
        fixture: Fixture::SpecialPaths,
        cwd: "dir",
        ..case("subdirectory, names git quotes", below, Native)
    },
    Case {
        cwd: "dir/deep/er",
        ..case("three directories down", below, Native)
    },
    Case {
        cwd: "dir",
        ..case(
            "subdirectory, status.relativePaths off",
            |h| {
                below(h);
                config(h, "status.relativePaths", "false");
            },
            Native,
        )
    },
    // Names that make a directory look like a repository's own are not
    // enough to be one.
    Case {
        cwd: "dir",
        args: DESKTOP,
        ..case(
            "subdirectory with files named HEAD and objects",
            |h| {
                write(h, "dir/HEAD", "ordinary\n");
                write(h, "dir/objects", "ordinary\n");
            },
            Native,
        )
    },
    Case {
        cwd: "dir",
        args: DESKTOP,
        ..case(
            "subdirectory, -z",
            |h| write(h, "dir/new.txt", "new\n"),
            Native,
        )
    },
    case(
        "status.showStash",
        |h| config(h, "status.showStash", "true"),
        Fallback,
    ),
    case(
        "status.showUntrackedFiles=no",
        |h| {
            write(h, "new.txt", "new\n");
            config(h, "status.showUntrackedFiles", "no");
        },
        Native,
    ),
    case(
        "status.showUntrackedFiles git rejects",
        |h| {
            config(h, "status.showUntrackedFiles", "bogus");
        },
        Fallback,
    ),
    case(
        "core.quotePath=false",
        |h| {
            write(h, "\u{d55c}\u{ae00}.txt", "new\n");
            config(h, "core.quotePath", "false");
        },
        Native,
    ),
    case(
        "core.sparseCheckout",
        |h| config(h, "core.sparseCheckout", "true"),
        Fallback,
    ),
    case(
        "core.fsmonitor hook",
        |h| config(h, "core.fsmonitor", "no-such-hook"),
        Fallback,
    ),
    case(
        "diff.orderFile",
        |h| config(h, "diff.orderFile", "no-such-file"),
        Fallback,
    ),
    case(
        "core.fsmonitor=false",
        |h| config(h, "core.fsmonitor", "false"),
        Native,
    ),
    case(
        "relative core.excludesFile",
        |h| config(h, "core.excludesFile", "ignore"),
        Fallback,
    ),
    case(
        "relative core.attributesFile",
        |h| config(h, "core.attributesFile", "attrs"),
        Fallback,
    ),
    case(
        "core.excludesFile",
        |h| {
            let file = h.repo.path().parent().unwrap().join("ignore");
            fs::write(&file, "*.tmp\n").unwrap();
            config(h, "core.excludesFile", file.to_str().unwrap());
            write(h, "x.tmp", "ignored\n");
            write(h, "new.txt", "new\n");
        },
        Native,
    ),
    // Something under way.
    case(
        "merge before its commit",
        |h| {
            side_branch(h);
            git(h, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
        },
        Fallback,
    ),
    case("bisect", |h| git(h, &["bisect", "start"]), Fallback),
    case(
        "rebase directory",
        |h| {
            fs::create_dir(h.repo.path().join(".git/rebase-merge")).unwrap();
        },
        Fallback,
    ),
    // The index.
    case(
        "split index",
        |h| git(h, &["update-index", "--split-index"]),
        Native,
    ),
    case(
        "intent to add",
        |h| {
            write(h, "new.txt", "new\n");
            git(h, &["add", "-N", "new.txt"]);
        },
        Fallback,
    ),
    case(
        "skip-worktree",
        |h| {
            git(h, &["update-index", "--skip-worktree", "tracked.txt"]);
        },
        Fallback,
    ),
    case(
        "assume-unchanged",
        |h| {
            git(h, &["update-index", "--assume-unchanged", "tracked.txt"]);
        },
        Fallback,
    ),
    case(
        "entries without stat data",
        |h| git(h, &["read-tree", "HEAD"]),
        Native,
    ),
    case(
        "index version 4",
        |h| git(h, &["update-index", "--index-version", "4"]),
        Native,
    ),
    case(
        "untracked cache",
        |h| git(h, &["update-index", "--untracked-cache"]),
        Native,
    ),
    // Renames and copies.
    case(
        "staged addition",
        |h| {
            write(h, "new.txt", "new\n");
            git(h, &["add", "new.txt"]);
        },
        Native,
    ),
    case(
        "staged addition and deletion",
        |h| {
            write(h, "new.txt", "new\n");
            git(h, &["add", "new.txt"]);
            git(h, &["rm", "-q", "tracked.txt"]);
        },
        Fallback,
    ),
    case(
        "copies wanted",
        |h| {
            config(h, "status.renames", "copies");
            write(h, "new.txt", "original\n");
            write(h, "tracked.txt", "original\nmore\n");
            git(h, &["add", "--all"]);
        },
        Fallback,
    ),
    // Conversions.
    case(
        "line endings",
        |h| {
            config(h, "core.autocrlf", "true");
            write(h, ".gitattributes", "*.txt text\n");
            write(h, "tracked.txt", "original\r\nmore\r\n");
        },
        Native,
    ),
    case(
        "filter on a changed file",
        |h| {
            write(h, ".gitattributes", "*.txt filter=upper\n");
            config(h, "filter.upper.clean", "tr a-z A-Z");
            write(h, "tracked.txt", "ORIGINAL\n");
        },
        Fallback,
    ),
    case(
        "ident on a changed file",
        |h| {
            write(h, ".git/info/attributes", "*.txt ident\n");
            write(h, "tracked.txt", "$Id: x $\n");
        },
        Fallback,
    ),
    case(
        "encoding on a changed file",
        |h| {
            write(
                h,
                ".gitattributes",
                "*.txt working-tree-encoding=ISO-8859-1\n",
            );
            write(h, "tracked.txt", "changed!\n");
        },
        Fallback,
    ),
    // Untracked directories.
    case(
        "a file that became a directory",
        |h| {
            fs::remove_file(h.repo.path().join("tracked.txt")).unwrap();
            write(h, "tracked.txt/inside.txt", "inside\n");
        },
        Native,
    ),
    case(
        "a file that became a repository",
        |h| {
            fs::remove_file(h.repo.path().join("tracked.txt")).unwrap();
            write(h, "tracked.txt/.git/HEAD", "ref: refs/heads/main\n");
        },
        Fallback,
    ),
    case(
        "untracked directory with ignored files",
        |h| {
            write(h, ".gitignore", "*.o\n");
            write(h, "new/deep/out.o", "ignored\n");
            write(h, "new/file.txt", "new\n");
        },
        Native,
    ),
    case(
        "repository in an untracked directory",
        |h| {
            fs::create_dir_all(h.repo.path().join("new/nested")).unwrap();
            let init = h
                .repo
                .command("git")
                .arg("init")
                .arg("-q")
                .arg("new/nested")
                .output();
            assert!(init.unwrap().status.success());
        },
        Native,
    ),
];

#[test]
fn states_and_conditions_match_git() {
    run(STATES, |_| {});
}

#[test]
fn files_that_differ_in_line_endings_match_git() {
    let harness = Harness::new(Fixture::Clean);
    line_endings::check(&harness, ".", "tracked.txt", &[V1, V2_BRANCH, DESKTOP]);
}

#[test]
fn attributes_only_the_index_has_match_git() {
    for dir in ["", "dir/"] {
        index_attributes::check(&Harness::new(Fixture::Clean), dir);
    }
}

/// `status` parses sections the other forms do not read. A key in them
/// that no command knows costs no form its answer.
#[test]
fn unknown_keys_in_the_sections_of_status_cost_no_form_its_answer() {
    let harness = Harness::new(Fixture::Modified);
    // With the system-wide `core.autocrlf` of Git for Windows, `git diff`
    // warns about the changed file and the call is git's.
    config(&harness, "core.autocrlf", "false");
    for key in [
        "status.somethingNew",
        "status.color.somethingNew",
        "color.status.somethingNew",
        "column.somethingNew",
    ] {
        config(&harness, key, "1");
    }
    for (_, args) in gitd_proto::form::examples() {
        harness.assert(args, Native);
    }
    harness.assert(DESKTOP, Native);
}
