//! The ways applications name an object or a path (`bench/node/calls-apps.json`),
//! for every kind of path, from every kind of place.

use std::fs;

use super::common::{Expect, Harness};
use super::git;
use testkit::Fixture;

use Expect::{Fallback, Native};

const SUBMODULE: &str = "1111111111111111111111111111111111111111";

/// The committed files, their modes and sizes.
#[rustfmt::skip]
const FILES: &[(&str, &str, usize)] = &[
    ("top.txt", "100644", 4), ("empty", "100644", 0), ("run.sh", "100755", 2), ("link", "120000", 7),
    ("seven.bin", "100644", 1_234_567), ("eight.bin", "100644", 12_345_678),
    ("d/one.txt", "100644", 3), ("d/e/two.txt", "100644", 5), ("d/한 글.txt", "100644", 6),
    // As a pattern the first is the name of the second.
    ("pages/[id].tsx", "100644", 8), ("pages/i.tsx", "100644", 9),
    #[cfg(unix)] ("d/q\"t.txt", "100644", 10),
    #[cfg(unix)] ("d/*.txt", "100644", 11),
];

/// Paths that lead to no blob.
#[rustfmt::skip]
const OTHERS: &[&str] = &[
    "d", "d/e", "sub", "nope", "d/nope", "없는 파일", "top.txt/x", "d/one.txt/x/y", "sub/x", "pages/*.tsx",
];

const LISTINGS: &[&[&str]] = &[
    &["ls-tree", "HEAD"],
    &["ls-tree", "-z", "HEAD"],
    &["ls-tree", "linked", "--"],
    &["ls-files", "--others", "--exclude-standard"],
    &["ls-files", "--others", "--exclude-standard", "--"],
    &["ls-files", "--others", "--exclude-standard", "-z"],
];

/// A linked worktree and its main one at a commit of `FILES`, with
/// untracked files and a directory `d` in both.
fn lab() -> Harness {
    let h = Harness::new(Fixture::LinkedWorktree);
    let raw = h.cwd.join("raw");
    for (path, mode, size) in FILES {
        fs::write(&raw, "x".repeat(*size)).unwrap();
        let id = git(&h, &["hash-object", "-w", "--no-filters", "raw"]);
        let entry = format!("{mode},{id},{path}");
        git(&h, &["update-index", "--add", "--cacheinfo", &entry]);
    }
    fs::remove_file(raw).unwrap();
    let sub = format!("160000,{SUBMODULE},sub");
    git(&h, &["update-index", "--add", "--cacheinfo", &sub]);
    git(&h, &["commit", "-qm", "every kind of path"]);
    git(&h, &["-C", "../repo", "reset", "-q", "linked"]);
    for top in [h.cwd.clone(), h.cwd.join("../repo")] {
        fs::create_dir(top.join("d")).unwrap();
        fs::write(top.join("d/새 파일.txt"), "").unwrap();
        #[cfg(unix)]
        fs::write(top.join("tab\t\"quoted\""), "").unwrap();
    }
    h
}

#[test]
fn every_path_is_answered_as_git_answers_it_or_left_to_it() {
    let mut h = lab();
    let linked = h.cwd.clone();
    let main = linked.with_file_name("repo");
    let head = git(&h, &["rev-parse", "HEAD"]);
    let others = OTHERS.iter().map(|path| (*path, false));
    let paths: Vec<_> = (FILES.iter().map(|(path, ..)| (*path, true)))
        .chain(others)
        .collect();
    for (at, below, quoted) in [
        (&linked, false, "true"),
        (&linked, false, "false"),
        (&linked, true, "true"),
        (&main, false, "false"),
        (&main, true, "false"),
    ] {
        h.cwd = if below { at.join("d") } else { at.clone() };
        h.case
            .replace(format!("{}, {quoted}", h.cwd.ends_with("d")));
        git(&h, &["config", "core.quotePath", quoted]);
        // Below the top git prints names from the directory.
        let listed = if below { Fallback } else { Native };
        for listing in LISTINGS {
            h.assert(listing, listed);
        }
        for &(path, blob) in &paths {
            let shown = if blob { Native } else { Fallback };
            for args in [
                &["ls-tree", "-l", "HEAD", "--", path][..],
                &["ls-tree", "-lz", &head, "--", path],
                &["ls-tree", "-z", "-l", "linked", "--", path],
            ] {
                h.assert(args, listed);
            }
            // git is asked about what is below a submodule.
            let staged = if path == "sub/x" { Fallback } else { listed };
            let literal = format!(":(literal){path}");
            h.assert(&["ls-files", "--stage", "--", &literal], staged);
            h.assert(&["ls-files", "-z", "--stage", "--", &literal], staged);

            let name = format!("HEAD:{path}");
            h.assert(&["show", &name, "--"], shown);
            if blob {
                let id = git(&h, &["rev-parse", &name]);
                h.assert(&["cat-file", "-s", &id], Native);
            }
            let here = path.strip_prefix("d/").filter(|_| below);
            let shown = if below && here.is_none() {
                Fallback
            } else {
                shown
            };
            let name = format!("HEAD:./{}", here.unwrap_or(path));
            h.assert(&["show", &name], shown);
            h.assert(&["show", "--textconv", &name, "--"], shown);
        }
    }
}

#[test]
fn an_object_is_named_by_its_id_and_a_tree_by_what_leads_to_it() {
    let h = Harness::new(Fixture::Clean);
    let id = |name: &str| git(&h, &["rev-parse", name]);
    git(&h, &["tag", "-am", "one", "v1"]);
    git(&h, &["tag", "-am", "two", "v2", "v1"]);
    git(&h, &["tag", "-am", "blob", "file", "HEAD:tracked.txt"]);
    let (commit, tree) = (id("HEAD"), id("HEAD^{tree}"));
    let (blob, tag) = (id("HEAD:tracked.txt"), id("v2"));
    let empty = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    let lost = git(&h, &["commit-tree", &tree, "-m", "lost"]);
    for (name, sized, leads) in [
        (&*commit, Native, Native),
        (&lost, Native, Native),
        (&tree, Native, Native),
        (&tag, Native, Native),
        (&blob, Native, Fallback),
        // Always there to git.
        (empty, Native, Native),
        (SUBMODULE, Fallback, Fallback),
        ("HEAD", Fallback, Native),
        ("main", Fallback, Native),
        ("v2", Fallback, Native),
        ("file", Fallback, Fallback),
        ("nowhere", Fallback, Fallback),
    ] {
        h.assert(&["cat-file", "-s", name], sized);
        h.assert(&["cat-file", "-e", &format!("{name}^{{tree}}")], leads);
    }
    // git warns of a ref that looks like an ID.
    for name in [&commit, &blob] {
        git(&h, &["update-ref", &format!("refs/heads/{name}"), "HEAD"]);
        let tree = format!("{name}^{{tree}}");
        let size = ["cat-file", "-s", name];
        assert!(h.git(&size).stderr.starts_with(b"warning: refname"));
        for args in [&size[..], &["cat-file", "-e", &tree], &["ls-tree", name]] {
            h.assert(args, Fallback);
        }
    }
    // A tag that calls the commit a tree, and the commit under another ID.
    let text = format!("object {commit}\ntype tree\ntag a\ntagger A <a@example.com> 1 +0000\n\n");
    fs::write(h.cwd.join("raw"), text).unwrap();
    let lying = git(
        &h,
        &["hash-object", "-t", "tag", "-w", "--literally", "raw"],
    );
    let loose = |id: &str| {
        let (dir, file) = id.split_at(2);
        h.cwd.join(".git/objects").join(dir).join(file)
    };
    fs::create_dir_all(loose(SUBMODULE).parent().unwrap()).unwrap();
    fs::copy(loose(&commit), loose(SUBMODULE)).unwrap();
    for name in [&*lying, SUBMODULE] {
        h.assert(&["cat-file", "-e", &format!("{name}^{{tree}}")], Fallback);
    }
}

/// git writes a mode it no longer makes as the one it stands for.
#[test]
fn modes_of_old_trees_are_written_as_git_writes_them() {
    let h = Harness::new(Fixture::Clean);
    let blob = git(&h, &["rev-parse", "HEAD:tracked.txt"]);
    let modes = [("100664", "a"), ("100600", "b"), ("100775", "c")];
    let entries = modes.map(|(mode, name)| format!("{mode} blob {blob}\t{name}\n"));
    let file = h.cwd.join("entries");
    fs::write(&file, entries.concat()).unwrap();
    let mut mktree = h.command("git");
    mktree.arg("mktree").stdin(fs::File::open(file).unwrap());
    let tree = String::from_utf8(mktree.output().unwrap().stdout).unwrap();
    let commit = git(&h, &["commit-tree", tree.trim(), "-m", "old"]);
    let raw = h.git(&["cat-file", "tree", tree.trim()]).stdout;
    assert!(raw.starts_with(b"100664 a\0"));
    h.assert(&["ls-tree", &commit], Native);
    for (_, name) in modes {
        h.assert(&["ls-tree", "-l", &commit, "--", name], Native);
        h.assert(&["show", &format!("{commit}:./{name}"), "--"], Native);
    }
}

/// A file has the name of the argument as it is written. After a `--` git
/// does not look for one.
#[cfg(unix)]
#[test]
fn a_file_of_the_name_matters_without_the_separator() {
    let mut h = lab();
    let top = h.cwd.clone();
    for (directory, path) in [(top.clone(), "top.txt"), (top.join("d"), "one.txt")] {
        h.cwd = directory;
        let name = format!("HEAD:./{path}");
        h.assert(&["show", &name], Native);
        fs::create_dir(h.cwd.join("HEAD:.")).unwrap();
        fs::write(h.cwd.join(&name), "file").unwrap();
        h.assert(&["show", &name], Fallback);
        h.assert(&["show", "--textconv", &name], Fallback);
        h.assert(&["show", &name, "--"], Native);
    }
}

#[test]
fn a_path_from_the_directory_is_looked_up_from_the_top() {
    let mut h = lab();
    let textconv = ["show", "--textconv", "HEAD:./one.txt", "--"];
    git(&h, &["config", "diff.upper.textconv", "echo converted #"]);
    h.cwd.push("d");
    h.assert(&textconv, Native);
    fs::write(h.cwd.join(".gitattributes"), "one.txt diff=upper\n").unwrap();
    h.assert(&textconv, Fallback);
    h.assert(&["show", "HEAD:./one.txt"], Native);
    // The directory git runs in is the one behind the link.
    #[cfg(unix)]
    {
        let link = h.cwd.with_file_name("pages");
        std::os::unix::fs::symlink("d", &link).unwrap();
        h.cwd = link;
        h.assert(&["show", "HEAD:./i.tsx", "--"], Fallback);
    }
}

/// With what each application puts before the call, over a repository that
/// says otherwise.
#[test]
fn applications_are_answered() {
    let h = lab();
    let head = git(&h, &["rev-parse", "HEAD"]);
    git(&h, &["config", "log.showSignature", "true"]);
    let literal = ":(literal)pages/[id].tsx";
    let tree = format!("{head}^{{tree}}");
    let quoted = [
        ["-c", "core.fsmonitor=false"],
        ["-c", "core.quotePath=true"],
    ];
    let untracked = ["ls-files", "--others", "--exclude-standard"];
    git(&h, &["config", "core.quotePath", "false"]);
    for args in [
        &["ls-tree", "-l", "HEAD", "--", "d/한 글.txt"][..],
        &["ls-tree", "-lz", "HEAD", "--", "d/한 글.txt"],
        &["ls-files", "-z", "--stage", "--", literal],
        &[
            "-c",
            "log.showSignature=false",
            "show",
            "--textconv",
            "HEAD:./d/한 글.txt",
            "--",
        ],
        &["-c", "core.quotepath=off", "ls-tree", &head],
        &[&quoted.concat()[..], &untracked].concat(),
        &["cat-file", "-e", &tree],
    ] {
        h.assert(args, Native);
    }
}
