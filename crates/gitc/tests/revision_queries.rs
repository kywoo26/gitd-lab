//! Ordered combinations of revision, path and symbolic-ref arguments.

mod common;

use std::fs;

use common::{Expect, Harness};
use testkit::Fixture;

const PATHS: [&str; 2] = ["--show-toplevel", "--absolute-git-dir"];
const SYMBOLIC: [&str; 4] = ["symbolic-ref", "--quiet", "--short", "HEAD"];

#[test]
fn path_queries_are_ordered_and_fall_back_as_a_unit() {
    for (fixture, head) in [
        (Fixture::Clean, Expect::Native),
        (Fixture::LinkedWorktree, Expect::Native),
        (Fixture::DetachedHead, Expect::Native),
        (Fixture::Unborn, Expect::Fallback),
        (Fixture::AmbiguousHead, Expect::Fallback),
    ] {
        let mut h = Harness::new(fixture);
        if matches!(fixture, Fixture::Clean) {
            let renamed = h.cwd.with_file_name(if cfg!(unix) {
                "공백 é ' \nback\\slash"
            } else {
                "공백 é ' repo"
            });
            fs::rename(&h.cwd, &renamed).unwrap();
            h.cwd = renamed;
        }
        h.cwd = h.cwd.join("sub");
        fs::create_dir(&h.cwd).unwrap();
        for path in PATHS {
            h.assert(&["rev-parse", path], Expect::Native);
            for next in PATHS.into_iter().chain(["HEAD", "--sq", "--"]) {
                let route = match next {
                    "HEAD" => head,
                    "--sq" | "--" => Expect::Fallback,
                    _ => Expect::Native,
                };
                for pair in [[path, next], [next, path]] {
                    h.assert(&["rev-parse", pair[0], pair[1]], route);
                }
            }
        }
    }
    let mut h = Harness::new(Fixture::Clean);
    h.cwd = h.cwd.join(".git/objects");
    h.assert(&["rev-parse", PATHS[1], PATHS[0]], Expect::Fallback);

    #[cfg(unix)]
    {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt as _};

        h.cwd = h.repo.path().to_owned();
        let pointer = b"git-data-\xff";
        let dot_git = h.cwd.join(".git");
        fs::rename(&dot_git, h.cwd.join(OsStr::from_bytes(pointer))).unwrap();
        fs::write(&dot_git, [b"gitdir: ", pointer.as_slice(), b"\n"].concat()).unwrap();
        h.assert(&["rev-parse", PATHS[0], PATHS[1]], Expect::Fallback);
    }
}

#[test]
fn symbolic_head_combinations_match_git() {
    for fixture in [
        Fixture::Clean,
        Fixture::DetachedHead,
        Fixture::Unborn,
        Fixture::LinkedWorktree,
        Fixture::PackedRefs,
        Fixture::AmbiguousHead,
    ] {
        let h = Harness::new(fixture);
        for quiet in ["--quiet", "-q"] {
            for [a, b] in [[quiet, "--short"], ["--short", quiet]] {
                h.assert(&["symbolic-ref", a, b, "HEAD"], Expect::Native);
                h.assert(&["symbolic-ref", a, "HEAD", b], Expect::Native);
            }
        }
        for extra in ["--no-recurse", "--quiet", "--"] {
            h.assert(
                &["symbolic-ref", extra, "--quiet", "--short", "HEAD"],
                Expect::Fallback,
            );
        }
    }

    let h = Harness::new(Fixture::Clean);
    for (args, route) in [
        (&["tag", "main"][..], Expect::Fallback),
        (&["tag", "-d", "main"], Expect::Native),
        (
            &["symbolic-ref", "refs/heads/main", "refs/heads/missing"],
            Expect::Fallback,
        ),
    ] {
        assert!(h.git(args).status.success(), "{args:?}");
        h.assert(&SYMBOLIC, route);
    }
    fs::write(h.cwd.join(".git/HEAD"), b"ref: refs/heads/main\n").unwrap();
    fs::write(h.cwd.join(".git/refs/heads/main"), "1".repeat(40) + "Z").unwrap();
    h.assert(&["rev-parse", PATHS[0], "HEAD"], Expect::Fallback);
    h.assert(&SYMBOLIC, Expect::Fallback);
}
