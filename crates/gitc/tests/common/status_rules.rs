//! `status` against the real git where git reads more than the files it
//! compares, and writes to stderr or dies over what it finds: ignore and
//! attribute files, filters and `.gitmodules`. What git reads without a
//! word must stay with the daemon. To cover a case, add a line.

use std::fs;

use super::cases::{Case, case, config, git, run, write};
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

/// A file of `size` bytes that starts with `head`, the rest of it zeros
/// the file system need not store.
fn large(harness: &Harness, path: &str, head: &str, size: u64) {
    write(harness, path, head);
    let path = harness.repo.path().join(path);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_len(size).unwrap();
}

/// What the daemon does where an ignore file is a directory: on Windows
/// git cannot open one, and says so.
const OPENS_DIRECTORIES: Expect = if cfg!(unix) { Native } else { Fallback };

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
        OPENS_DIRECTORIES,
    ),
    case(
        "ignore file is a directory with a file",
        |h| write(h, "dir/.gitignore/inside.txt", "x\n"),
        OPENS_DIRECTORIES,
    ),
    // git ignores, with a warning, a file of more than 100 MiB.
    case(
        "ignore file too large for git",
        |h| {
            write(h, "visible", "x\n");
            large(h, ".gitignore", "visible\n#", (100 << 20) + 1);
        },
        Fallback,
    ),
    case(
        "exclude file too large for git",
        |h| large(h, ".git/info/exclude", "visible\n#", (100 << 20) + 1),
        Fallback,
    ),
    case(
        "attributes file too large for git",
        |h| {
            large(h, ".gitattributes", "* -text\n#", 100 << 20);
            changed(h);
        },
        Fallback,
    ),
    case(
        "attributes too large for git, read from the index",
        |h| {
            large(h, ".gitattributes", "* -text\n#", 100 << 20);
            git(h, &["add", ".gitattributes"]);
            fs::remove_file(h.repo.path().join(".gitattributes")).unwrap();
            changed(h);
        },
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
    // Unlike attributes, which git takes from there (`index_attributes`).
    case(
        "ignore file only the index has, executable",
        |h| {
            write(h, ".gitignore", "*.log\n");
            git(h, &["add", ".gitignore"]);
            git(h, &["update-index", "--chmod=+x", ".gitignore"]);
            fs::remove_file(h.repo.path().join(".gitignore")).unwrap();
            write(h, "x.log", "not ignored\n");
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
    // git passes over an object that is no blob, whatever is in it. The
    // daemon leaves every entry that is not a plain file to git.
    case(
        "attributes in the index are a malformed commit",
        |h| {
            write(h, ".git/raw", "parent 12\n");
            let args = ["hash-object", "-t", "commit", "-w", "--literally"];
            let id = h.git(&[&args[..], &[".git/raw"]].concat()).stdout;
            let id = String::from_utf8(id).unwrap();
            let entry = format!("100755,{},.gitattributes", id.trim());
            git(h, &["update-index", "--add", "--cacheinfo", &entry]);
            changed(h);
        },
        Fallback,
    ),
    // A pattern in quotes. The rule makes a file with CRLF in the index
    // one git calls modified, so reading it another way would show.
    case(
        "attribute pattern in quotes",
        |h| {
            write(h, "with space.txt", "one\r\ntwo\r\n");
            write(h, "plain.txt", "one\r\ntwo\r\n");
            git(h, &["add", "."]);
            git(h, &["commit", "-q", "--no-gpg-sign", "-m", "crlf"]);
            let lines = "\"with space.txt\" text\n\"plain.txt\"\ttext eol=lf\n";
            write(h, ".gitattributes", lines);
            write(h, "with space.txt", "one\r\ntwo\r\n");
            write(h, "plain.txt", "one\r\ntwo\r\n");
        },
        Native,
    ),
    case(
        "attribute pattern in quotes with an escape",
        |h| {
            write(h, ".gitattributes", "\"tracked\\056txt\" -text\n");
            changed(h);
        },
        Fallback,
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
];

#[test]
fn rule_files_and_surroundings_match_git() {
    run(STATES, |_| {});
}

#[test]
fn racy_regular_file_with_ident_in_a_separate_tree() {
    let mut h = Harness::new(testkit::Fixture::Clean);
    h.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    write(&h, ".gitattributes", "link ident\n");
    git(&h, &["add", ".gitattributes"]);
    let tree = h.git(&["write-tree"]);
    assert!(tree.status.success());
    let tree = String::from_utf8(tree.stdout).unwrap();
    git(&h, &["rm", "-f", ".gitattributes"]);
    write(&h, "link", "$Id: abc $");
    git(&h, &["add", "link"]);
    git(&h, &["commit", "-qm", "raw ident"]);

    let root = h.repo.path();
    let index = root.join(".git/index");
    let bytes = fs::read(&index).unwrap();
    let stamp = fs::metadata(root.join("link")).unwrap().modified().unwrap();
    let restore = || {
        fs::write(&index, &bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&index)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    };
    for route in [Native, Fallback] {
        if route == Fallback {
            config(&h, "attr.tree", tree.trim());
        }
        for args in [&["status", "--porcelain=v2"][..], super::cases::DIFF] {
            restore();
            let oracle = h.git(args);
            assert!(oracle.status.success());
            assert_eq!(oracle.stderr, b"");
            if route == Native {
                assert_eq!(oracle.stdout, b"");
            } else if args == super::cases::DIFF {
                assert_eq!(oracle.stdout, b"M\0link\0");
            } else {
                assert!(
                    oracle
                        .stdout
                        .starts_with(b"1 .M N... 100644 100644 100644 ")
                );
                assert!(oracle.stdout.ends_with(b" link\n"));
            }
            restore();
            h.assert_route(args, route, Some(oracle));
        }
    }
}
