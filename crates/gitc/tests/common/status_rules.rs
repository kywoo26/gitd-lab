//! `status` against the real git where git reads more than the files it
//! compares, and writes to stderr or dies over what it finds: ignore and
//! attribute files, `.gitmodules`, the caller's directory and
//! `GIT_OPTIONAL_LOCKS`. What git reads without a word must stay with the
//! daemon. To cover a case, add a line.

use std::fs;

use super::cases::{Case, DESKTOP, QUIET, case, config, git, run, write};
use super::common::{Expect, Harness};

use Expect::{Fallback, Native};

/// Other bytes of the same length in the tracked file: git has to read it,
/// and reads the attributes of its directories to do so.
fn changed(harness: &Harness) {
    write(harness, "tracked.txt", "ORIGINAL\n");
}

/// A submodule entry whose directory is there and empty: not checked out.
fn submodule(harness: &Harness) {
    fs::create_dir(harness.repo.path().join("sub")).unwrap();
    let head = harness.repo.git(&["rev-parse", "HEAD"]).unwrap();
    let head = String::from_utf8(head.stdout).unwrap();
    let entry = format!("160000,{},sub", head.trim());
    git(harness, &["update-index", "--add", "--cacheinfo", &entry]);
    git(
        harness,
        &["commit", "-q", "--no-gpg-sign", "-m", "submodule"],
    );
}

fn modules(harness: &Harness, more: &str) {
    let lines = format!("[submodule \"sub\"]\n\tpath = sub\n\turl = ./unused\n{more}");
    write(harness, ".gitmodules", &lines);
}

#[cfg(unix)]
fn link(harness: &Harness, name: &str) {
    std::os::unix::fs::symlink("missing", harness.repo.path().join(name)).unwrap();
}

const STATES: &[Case] = &[
    // Ignore files. git does not follow a link, and says so.
    #[cfg(unix)]
    case("ignore file is a link", |h| link(h, ".gitignore"), Fallback),
    #[cfg(unix)]
    case(
        "ignore file is a link and itself ignored",
        |h| {
            link(h, ".gitignore");
            write(h, ".git/info/exclude", ".gitignore\n");
        },
        Fallback,
    ),
    #[cfg(unix)]
    Case {
        args: &["status", "--porcelain=v2", "-uno"],
        ..case(
            "ignore file is a link, untracked files not asked for",
            |h| link(h, ".gitignore"),
            Native,
        )
    },
    // Whether git can open the directory, and says so if not, depends on
    // the system.
    case(
        "ignore file is an empty directory",
        |h| fs::create_dir(h.repo.path().join(".gitignore")).unwrap(),
        Fallback,
    ),
    case(
        "ignore file is a directory with a file",
        |h| write(h, "dir/.gitignore/inside.txt", "x\n"),
        Fallback,
    ),
    case(
        "ignore files git reads",
        |h| {
            write(h, ".gitignore", "*.log\n!keep.log\n");
            write(h, "dir/.gitignore", "/build/\n");
            write(h, "dir/build/out.o", "ignored\n");
            write(h, "x.log", "ignored\n");
            write(h, "keep.log", "kept\n");
        },
        Native,
    ),
    // Attribute files, read when a file has to be.
    #[cfg(unix)]
    case(
        "attributes file is a link",
        |h| {
            link(h, ".gitattributes");
            changed(h);
        },
        Fallback,
    ),
    case(
        "attribute name git rejects",
        |h| {
            write(h, ".gitattributes", "* [\n");
            changed(h);
        },
        Fallback,
    ),
    case(
        "negative attribute pattern",
        |h| {
            write(h, ".gitattributes", "!tracked.txt text\n");
            changed(h);
        },
        Fallback,
    ),
    case(
        "attribute line git rejects in info/attributes",
        |h| {
            write(h, ".git/info/attributes", "*.txt te/xt\n");
            changed(h);
        },
        Fallback,
    ),
    case(
        "attributes git reads",
        |h| {
            let lines = "# rules\n[attr]mine -diff\n*.txt text !eol mine\n*.bin binary\n";
            write(h, ".gitattributes", lines);
            changed(h);
        },
        Native,
    ),
    // Filters. git runs a driver only if one is configured.
    case(
        "filter without a driver",
        |h| {
            write(h, ".gitattributes", "*.txt filter=missing\n");
            changed(h);
        },
        Native,
    ),
    case(
        "driver no attribute asks for",
        |h| {
            config(h, "filter.lfs.clean", "git-lfs clean -- %f");
            config(h, "filter.lfs.smudge", "git-lfs smudge -- %f");
            config(h, "filter.lfs.process", "git-lfs filter-process");
            config(h, "filter.lfs.required", "true");
            write(
                h,
                ".gitattributes",
                "*.bin filter=lfs diff=lfs merge=lfs -text\n",
            );
            changed(h);
        },
        Native,
    ),
    case(
        "filter with a driver",
        |h| {
            config(h, "filter.lfs.clean", "cat");
            write(h, ".gitattributes", "*.txt filter=lfs\n");
            changed(h);
        },
        Fallback,
    ),
    // Submodules that are not checked out: git still reads `.gitmodules`.
    case(
        "submodule not checked out",
        |h| {
            submodule(h);
            modules(h, "\tignore = dirty\n\tshallow = true\n");
        },
        Native,
    ),
    case(
        "submodule setting git warns about",
        |h| {
            submodule(h);
            modules(h, "\tignore = invalid\n");
        },
        Fallback,
    ),
    case(
        ".gitmodules git cannot parse",
        |h| {
            submodule(h);
            write(h, ".gitmodules", "[submodule incomplete\n");
        },
        Fallback,
    ),
    case("submodule without .gitmodules", submodule, Fallback),
    case(
        ".gitmodules without a submodule",
        |h| write(h, ".gitmodules", "[submodule incomplete\n"),
        Native,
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
        ..case("optional locks: empty", |_| {}, Fallback)
    },
];

#[test]
fn rule_files_and_surroundings_match_git() {
    run(STATES, |_| {});
}
