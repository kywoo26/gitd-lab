//! Where `rev-parse` says the repository is, asked from every kind of place.

use std::{fs, path::Path};

use super::common::{Expect, Harness};
use testkit::Fixture;

const COMMON: &str = "--git-common-dir";
const SUPER: &str = "--show-superproject-working-tree";
const ABSOLUTE: &str = "--path-format=absolute";

/// Each option by itself, and what applications ask
/// (`bench/node/calls-apps.json`).
#[rustfmt::skip]
const CALLS: &[&[&str]] = &[
    &["--show-toplevel"], &["--git-dir"], &[COMMON], &["--is-inside-work-tree"], &["--is-bare-repository"],
    &["--show-cdup"], &["--show-prefix"], &[SUPER], &[ABSOLUTE, "--git-dir"], &[ABSOLUTE, COMMON],
    &["--git-dir", COMMON, SUPER],
    &["--is-bare-repository", "--show-cdup", "--git-dir"],
    &["--show-toplevel", "--git-dir", COMMON, SUPER],
    &["--is-inside-work-tree", "--is-bare-repository"],
    &["--git-dir", COMMON, "--show-toplevel"],
    &[ABSOLUTE, "--show-toplevel", "--absolute-git-dir", COMMON, SUPER],
    &["--is-inside-work-tree", "--show-cdup", "--absolute-git-dir"],
    &["--show-prefix", "HEAD", "--git-dir", "main", "--show-prefix"],
];

/// A place, and the options that are git's to answer there.
#[rustfmt::skip]
const PLACES: &[(&str, &[&str])] = &[
    ("main", &[]), ("main/d 1/한글", &[]),
    ("linked", &[]), ("linked/d 1/한글", &[]),
    ("super", &[]), ("super/sub", &[SUPER]), ("super/sub/d 1/한글", &[SUPER]),
    ("super/lib/sub", &[SUPER]),
    ("super/other", &[SUPER]), ("super/other/d 1/한글", &[SUPER]),
    ("bare.git/inside", &[SUPER]),
    // git names the common directory in another way below the top.
    ("moved", &[]), ("moved/d 1/한글", &[COMMON]),
    // And everywhere where a `commondir` does, though it names `.git`.
    ("named", &[COMMON]), ("named/d 1/한글", &[COMMON]),
    ("main/.git", &["--"]), ("main/.git/worktrees/linked", &["--"]), ("", &["--"]),
    // Every command is git's in a repository that is bare for gix.
    ("bare.git", &["--"]), ("of bare", &["--"]),
    #[cfg(unix)] ("line\nend", &[]),
    #[cfg(unix)] ("line\nend/d 1/한글", &[]),
    #[cfg(unix)] ("link", &["--"]),
];

#[test]
fn location_options_match_git_in_every_place_or_fall_back() {
    let mut h = Harness::new(Fixture::Clean);
    // The fixture is inside the repository of this project.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let root = root.to_str().unwrap().trim_start_matches(r"\\?\");
    let root = Path::new(root).join("공백 é ' 한글");
    fs::create_dir(&root).unwrap();
    let mut git = |place: &str, args: &[&str]| {
        h.cwd = root.join(place);
        let output = h.git(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
    };
    let mut commit = |place: &str| {
        git("", &["init", "-q", "--initial-branch=main", place]);
        git(place, &["commit", "-q", "--allow-empty", "-m", "base"]);
    };
    for place in ["main", "super", "super/other", "moved", "named"] {
        commit(place);
    }
    #[cfg(unix)]
    commit("line\nend");
    git("main", &["worktree", "add", "-q", "../linked"]);
    git("", &["clone", "-q", "--bare", "main", "bare.git"]);
    git("bare.git", &["worktree", "add", "-q", "../of bare", "main"]);
    git("bare.git", &["clone", "-q", "../main", "inside"]);
    for path in ["sub", "lib/sub"] {
        let submodule = ["submodule", "add", "-q", "../main", path];
        let allowed = ["-c", "protocol.file.allow=always"];
        git("super", &[&allowed[..], &submodule].concat());
    }
    let moved = root.join("moved");
    git(
        "moved",
        &["config", "core.worktree", moved.to_str().unwrap()],
    );
    fs::write(root.join("named/.git/commondir"), ".\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join("main"), root.join("link")).unwrap();

    for (place, left) in PLACES {
        h.cwd = root.join(place);
        if place.ends_with("한글") {
            fs::create_dir_all(&h.cwd).unwrap();
        }
        (*place).clone_into(&mut h.name);
        for call in CALLS {
            let whole = call.contains(&ABSOLUTE) && *left == [COMMON];
            let left = !whole && call.iter().any(|arg| left.contains(arg)) || *left == ["--"];
            let expect = if left {
                Expect::Fallback
            } else {
                Expect::Native
            };
            h.assert(&[&["rev-parse"], *call].concat(), expect);
        }
    }
}
