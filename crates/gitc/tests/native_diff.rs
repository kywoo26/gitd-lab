//! `diff --name-status -z --diff-filter=ADMR --` against the real git: the
//! states the daemon must answer in-process, and a case for every
//! condition under which it hands the call back. `gitc` prints what git
//! prints in all of them. To cover a state or a condition, add a line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

#[path = "common/status_cases.rs"]
mod cases;
mod common;

use std::fs;

use cases::{Case, DIFF, case, config, git, run, side_branch, write};
use common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

/// Every fixture, and what the daemon does with the form there. It needs
/// no HEAD, and what is staged is not its business.
const FIXTURES: &[(Fixture, Expect)] = &[
    (Fixture::Clean, Native),
    (Fixture::Modified, Native),
    (Fixture::Staged, Native),
    (Fixture::Untracked, Native),
    (Fixture::Deleted, Native),
    (Fixture::Renamed, Native),
    (Fixture::Unborn, Native),
    (Fixture::DetachedHead, Native),
    (Fixture::AheadBehind, Native),
    (Fixture::SpecialPaths, Native),
    (Fixture::Merges, Native),
    (Fixture::PackedRefs, Native),
    (Fixture::LinkedWorktree, Native),
    (Fixture::Shallow, Native),
    (Fixture::Replaced, Native),
    (Fixture::AmbiguousHead, Native),
    (Fixture::MergeConflict, Fallback),
    (Fixture::SubmoduleClean, Native),
    (Fixture::SubmoduleModified, Native),
    (Fixture::SparseIndex, Fallback),
    (Fixture::Reftable, Fallback),
];

/// `git diff` warns about a changed file whose line endings a checkout
/// would not give back, and what a checkout gives depends on
/// `core.autocrlf`, which Git for Windows sets for the whole system. The
/// tables say what happens without it; the cases about line endings set it
/// themselves.
fn without_system_line_endings(harness: &Harness) {
    config(harness, "core.autocrlf", "false");
}

#[test]
fn the_form_matches_git_in_every_fixture() {
    let spellings: &[&[&str]] = &[
        DIFF,
        &["diff", "--name-status", "-z", "--diff-filter=ADMR"],
        &["diff", "-z", "--diff-filter=ADMR", "--name-status", "--"],
        &[
            "--no-pager",
            "diff",
            "--diff-filter=ADMR",
            "--name-status",
            "-z",
        ],
    ];
    // Not the form. git also accepts these; the daemon hands them back.
    let others: &[&[&str]] = &[
        &["diff"],
        &["diff", "--name-status"],
        &["diff", "--name-status", "-z", "--diff-filter=ADM", "--"],
        &[
            "diff",
            "--name-status",
            "-z",
            "--diff-filter=ADMR",
            "--cached",
        ],
        &[
            "diff",
            "--name-status",
            "-z",
            "--diff-filter=ADMR",
            "--",
            ".",
        ],
    ];
    for &(fixture, expect) in FIXTURES {
        if fixture.skip_reason().is_some() {
            continue;
        }
        let harness = Harness::new(fixture);
        without_system_line_endings(&harness);
        for args in spellings {
            harness.assert(args, expect);
        }
        for args in others {
            harness.assert(args, Fallback);
        }
    }
}

const fn diff(name: &'static str, setup: fn(&Harness), expect: Expect) -> Case {
    Case {
        args: DIFF,
        ..case(name, setup, expect)
    }
}

const STATES: &[Case] = &[
    // Paths are from the top of the work tree wherever the call runs.
    Case {
        cwd: "dir",
        ..diff(
            "subdirectory",
            |h| {
                write(h, "dir/new.txt", "new\n");
                write(h, "tracked.txt", "changed\n");
            },
            Native,
        )
    },
    Case {
        cwd: "dir",
        ..diff(
            "diff.relative",
            |h| {
                write(h, "dir/new.txt", "new\n");
                write(h, "tracked.txt", "changed\n");
                config(h, "diff.relative", "true");
            },
            Fallback,
        )
    },
    diff(
        "diff.orderFile",
        |h| config(h, "diff.orderFile", "no-such-file"),
        Fallback,
    ),
    diff(
        "core.sparseCheckout",
        |h| config(h, "core.sparseCheckout", "true"),
        Fallback,
    ),
    diff(
        "core.fsmonitor hook",
        |h| config(h, "core.fsmonitor", "no-such-hook"),
        Fallback,
    ),
    diff(
        "relative core.attributesFile",
        |h| config(h, "core.attributesFile", "attrs"),
        Fallback,
    ),
    // What stops `status` but not this form.
    diff(
        "merge before its commit",
        |h| {
            side_branch(h);
            git(h, &["merge", "-q", "--no-ff", "--no-commit", "side"]);
            write(h, "tracked.txt", "changed\n");
        },
        Native,
    ),
    diff(
        "staged addition and deletion",
        |h| {
            write(h, "new.txt", "new\n");
            git(h, &["add", "new.txt"]);
            git(h, &["rm", "-q", "tracked.txt"]);
            write(h, "new.txt", "changed\n");
        },
        Native,
    ),
    diff(
        "status.showStash",
        |h| config(h, "status.showStash", "true"),
        Native,
    ),
    // The index.
    diff(
        "intent to add",
        |h| {
            write(h, "new.txt", "new\n");
            git(h, &["add", "-N", "new.txt"]);
        },
        Fallback,
    ),
    diff(
        "skip-worktree",
        |h| {
            git(h, &["update-index", "--skip-worktree", "tracked.txt"]);
        },
        Fallback,
    ),
    diff(
        "assume-unchanged",
        |h| {
            git(h, &["update-index", "--assume-unchanged", "tracked.txt"]);
        },
        Fallback,
    ),
    diff(
        "entries without stat data",
        |h| git(h, &["read-tree", "HEAD"]),
        Native,
    ),
    // Conversions. git compares what the file converts to, and warns on
    // stderr about line endings a checkout would not give back.
    diff(
        "line endings a checkout gives back",
        |h| {
            config(h, "core.autocrlf", "true");
            write(h, ".gitattributes", "*.txt text\n");
            write(h, "tracked.txt", "original\r\nmore\r\n");
        },
        Native,
    ),
    diff(
        "line endings git warns about",
        |h| {
            write(h, ".gitattributes", "*.txt text eol=lf\n");
            write(h, "tracked.txt", "original\r\nmore\r\n");
        },
        Fallback,
    ),
    diff(
        "line endings git warns about, core.safecrlf=false",
        |h| {
            config(h, "core.safecrlf", "false");
            write(h, ".gitattributes", "*.txt text eol=lf\n");
            write(h, "tracked.txt", "original\r\nmore\r\n");
        },
        Native,
    ),
    diff(
        "filter on a changed file",
        |h| {
            write(h, ".gitattributes", "*.txt filter=upper\n");
            config(h, "filter.upper.clean", "tr a-z A-Z");
            write(h, "tracked.txt", "ORIGINAL\n");
        },
        Fallback,
    ),
    // What git reads beside the files it compares (`status_rules`).
    diff(
        "attribute name git rejects",
        |h| {
            write(h, ".gitattributes", "* [\n");
            write(h, "tracked.txt", "ORIGINAL\n");
        },
        Fallback,
    ),
    diff(
        "negative attribute pattern",
        |h| {
            write(h, ".gitattributes", "!tracked.txt text\n");
            write(h, "tracked.txt", "changed\n");
        },
        Fallback,
    ),
    diff(
        "filter without a driver",
        |h| {
            write(h, ".gitattributes", "*.txt filter=missing\n");
            write(h, "tracked.txt", "changed\n");
        },
        Native,
    ),
    diff(
        "submodule setting git warns about",
        |h| {
            fs::create_dir(h.repo.path().join("sub")).unwrap();
            let head = h.repo.git(&["rev-parse", "HEAD"]).unwrap();
            let head = String::from_utf8(head.stdout).unwrap();
            let entry = format!("160000,{},sub", head.trim());
            git(h, &["update-index", "--add", "--cacheinfo", &entry]);
            let lines = "[submodule \"sub\"]\n\tpath = sub\n\turl = ./x\n\tignore = invalid\n";
            write(h, ".gitmodules", lines);
        },
        Fallback,
    ),
    // An ignore file is not this form's to read.
    diff(
        "ignore file is a directory with a file",
        |h| write(h, ".gitignore/inside", "x\n"),
        Native,
    ),
    Case {
        cwd: ".git",
        ..diff("in the repository's directory", |_| {}, Fallback)
    },
    // Only `status` reads the variable.
    Case {
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..diff("optional locks: no boolean", |_| {}, Native)
    },
    // Nor does `diff` look anything up in the commit graph.
    diff(
        "commit graph git cannot load",
        |h| write(h, ".git/objects/info/commit-graph", "no commit graph\n"),
        Native,
    ),
    // A path that is no longer a file.
    diff(
        "a file that became a directory",
        |h| {
            fs::remove_file(h.repo.path().join("tracked.txt")).unwrap();
            write(h, "tracked.txt/inside.txt", "inside\n");
        },
        Native,
    ),
    diff(
        "a file that became a repository",
        |h| {
            fs::remove_file(h.repo.path().join("tracked.txt")).unwrap();
            write(h, "tracked.txt/.git/HEAD", "ref: refs/heads/main\n");
        },
        Fallback,
    ),
];

#[test]
fn states_and_conditions_match_git() {
    run(STATES, without_system_line_endings);
}

/// Generate every order of the selected diff arguments.
fn permutations<'a>(args: &mut [&'a str], at: usize, run: &mut impl FnMut(&[&'a str])) {
    if at == args.len() {
        run(args);
    } else {
        for next in at..args.len() {
            args.swap(at, next);
            permutations(args, at + 1, run);
            args.swap(at, next);
        }
    }
}

#[test]
fn tree_diff_option_orders() {
    let h = Harness::new(Fixture::Clean);
    without_system_line_endings(&h);
    write(&h, "한 with space.txt", "staged\n");
    git(&h, &["add", "--all"]);
    let switches = ["--cached", "--no-renames", "-z"];
    for format in ["--name-only", "--name-status"] {
        for mask in 0..1 << switches.len() {
            let mut options = vec![format, "HEAD"];
            options.extend(
                switches
                    .into_iter()
                    .enumerate()
                    .filter_map(|(bit, arg)| (mask & (1 << bit) != 0).then_some(arg)),
            );
            permutations(&mut options, 0, &mut |options| {
                let mut args = vec!["diff"];
                args.extend_from_slice(options);
                h.assert(&args, Native);
                args.push("--");
                h.assert(&args, Native);
            });
        }
    }
}

/// Unchanged once converted: git lists nothing and rewrites the index. The
/// daemon is asked first, since git from 2.98 on then leaves an index that
/// has the file as it is.
#[test]
fn only_the_line_endings_differ() {
    let h = Harness::new(Fixture::Clean);
    config(&h, "core.autocrlf", "true");
    write(&h, "tracked.txt", "original\r\n");
    h.assert_route(DIFF, Fallback, None);
}

#[test]
fn tree_diff_index_and_worktree_states() {
    for staged in ["clean", "edit", "add", "rename"] {
        for worktree in ["clean", "edit", "delete", "untracked"] {
            let mut h = Harness::new(Fixture::Clean);
            h.name = format!("{staged} index / {worktree} worktree");
            without_system_line_endings(&h);
            match staged {
                "edit" => write(&h, "tracked.txt", "staged\n"),
                "add" => write(&h, "한 with space.txt", "added\n"),
                "rename" => git(&h, &["mv", "tracked.txt", "한 with space.txt"]),
                _ => {}
            }
            git(&h, &["add", "--all"]);
            let tracked = if staged == "rename" {
                "한 with space.txt"
            } else {
                "tracked.txt"
            };
            match worktree {
                "edit" => write(&h, tracked, "original\nmore\n"),
                "delete" => fs::remove_file(h.repo.path().join(tracked)).unwrap(),
                "untracked" => write(&h, "untracked.txt", "untracked\n"),
                _ => {}
            }
            for cached in [false, true] {
                for (format, nul) in [("--name-only", false), ("--name-status", true)] {
                    let mut args = vec!["diff", format, "--no-renames"];
                    args.extend(cached.then_some("--cached"));
                    args.extend(nul.then_some("-z"));
                    args.push(if cached { "HEAD" } else { "main" });
                    args.extend(cached.then_some("--"));
                    let expect = if !cached && staged == "edit" && worktree == "edit" {
                        Fallback
                    } else {
                        Native
                    };
                    h.assert_route(&args, expect, None);
                }
            }
        }
    }
}

#[test]
fn tree_diff_delegates_unsupported_pieces_and_states() {
    const CACHED: &[&str] = &["diff", "--cached", "--name-only", "HEAD", "--"];
    const BASE: &[&str] = &["diff", "--name-status", "--no-renames", "-z", "main"];
    let h = Harness::new(Fixture::Clean);
    without_system_line_endings(&h);
    for args in [
        &["diff", "HEAD"][..],
        &["diff", "--name-only", "--patch", "HEAD"],
        &["diff", "--name-only", "--exit-code", "HEAD"],
        &[
            "diff",
            "--cached",
            "--name-only",
            "HEAD",
            "--",
            "tracked.txt",
        ],
        &["diff", "--name-status", "--name-only", "HEAD"],
        &["diff", "--name-status", "-z", "missing-branch"],
    ] {
        h.assert(args, Fallback);
    }
    git(&h, &["mv", "tracked.txt", "renamed.txt"]);
    h.case.replace("renamed".into());
    h.assert(CACHED, Fallback);
    config(&h, "diff.renames", "false");
    h.case.replace("renames off".into());
    h.assert(CACHED, Native);
    write(&h, "main", "name also in worktree\n");
    h.case.replace("ambiguous path".into());
    h.assert(BASE, Fallback);
    let mut disambiguated = BASE.to_vec();
    disambiguated.push("--");
    h.assert(&disambiguated, Native);
    config(&h, "core.quotePath", "false");
    write(&h, "한.txt", "quoted only when configured\n");
    git(&h, &["add", "main", "한.txt"]);
    h.case.replace("unicode".into());
    h.assert(CACHED, Native);
    git(&h, &["update-index", "--assume-unchanged", "renamed.txt"]);
    h.case.replace("assume unchanged".into());
    h.assert(CACHED, Fallback);
}

#[test]
fn tree_diff_repository_boundaries() {
    const CACHED: &[&str] = &["diff", "--cached", "--name-only", "HEAD", "--"];
    let h = Harness::new(Fixture::Clean);
    without_system_line_endings(&h);
    write(&h, "deep/a/b/c/d", "deep\n");
    git(&h, &["add", "deep"]);
    git(&h, &["commit", "-qm", "deep"]);
    git(&h, &["rm", "-qr", "deep"]);
    config(&h, "core.maxTreeDepth", "1");
    h.assert(CACHED, Fallback);
    git(&h, &["config", "--unset", "core.maxTreeDepth"]);
    let head = h.git(&["rev-parse", "HEAD"]);
    let graft = std::str::from_utf8(&head.stdout).unwrap();
    for (path, contents) in [(".git/shallow", "bad\n"), (".git/info/grafts", graft)] {
        write(&h, path, contents);
        h.case.replace(path.into());
        h.assert(CACHED, Fallback);
        fs::remove_file(h.repo.path().join(path)).unwrap();
    }

    write(&h, "tracked.txt", "longer than the committed contents\n");
    let blob = h.git(&["rev-parse", "HEAD:tracked.txt"]);
    let (dir, name) = std::str::from_utf8(&blob.stdout)
        .unwrap()
        .trim()
        .split_at(2);
    let loose = h.repo.path().join(".git/objects").join(dir).join(name);
    let saved = loose.with_extension("saved");
    fs::rename(&loose, &saved).unwrap();
    h.case.replace("missing blob".into());
    h.assert_route(
        &["diff", "--name-status", "--no-renames", "-z", "HEAD"],
        Fallback,
        None,
    );
    fs::rename(saved, loose).unwrap();
    git(&h, &["reset", "--hard", "-q"]);
    side_branch(&h);
    git(&h, &["checkout", "-q", "side"]);
    git(&h, &["rm", "-q", "tracked.txt"]);
    write(&h, "tracked.txt/inside.txt", "directory replaces file\n");
    git(&h, &["add", "--all"]);
    let args = ["diff", "--name-status", "--no-renames", "-z", "main", "--"];
    h.case.replace("directory".into());
    h.assert(&args, Native);
    git(&h, &["tag", "main", "HEAD"]);
    h.case.replace("ambiguous tag".into());
    h.assert(&args, Fallback);
    git(&h, &["tag", "-d", "main"]);

    // Git prints a diagnostic for unknown optional index extensions.
    let index = h.repo.path().join(".git/index");
    let mut bytes = fs::read(&index).unwrap();
    bytes.truncate(bytes.len() - 20);
    bytes.extend(b"TEST\0\0\0\0");
    bytes.extend([0; 20]);
    fs::write(index, bytes).unwrap();
    h.case.replace("optional extension".into());
    h.assert_route(&args, Fallback, None);
}

#[cfg(unix)]
#[test]
fn tree_diff_loose_replace_symlink_falls_back() {
    let h = Harness::new(Fixture::Clean);
    without_system_line_endings(&h);
    side_branch(&h);
    let head = h.git(&["rev-parse", "HEAD"]);
    let oid = std::str::from_utf8(&head.stdout).unwrap().trim();
    let replace = h.repo.path().join(".git/refs/replace");
    fs::create_dir(&replace).unwrap();
    std::os::unix::fs::symlink("../../refs/heads/side", replace.join(oid)).unwrap();
    for (format, stdout) in [
        ("--name-only", "side.txt\n"),
        ("--name-status", "D\tside.txt\n"),
    ] {
        let args = ["diff", "--cached", format, "HEAD", "--"];
        let oracle = h.git(&args);
        assert_eq!(oracle.stdout, stdout.as_bytes());
        h.assert_route(&args, Fallback, Some(oracle));
    }
}
