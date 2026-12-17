//! Fixed pairs and seeded combinations of revision and path arguments.

#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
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
        let mut state = 0x115_u64;
        for len in 3..=10 {
            let mut argv = vec!["rev-parse"];
            argv.extend((0..len).map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                [PATHS[0], PATHS[1], "HEAD"][(state % 3) as usize]
            }));
            h.assert(
                &argv,
                if argv.contains(&"HEAD") {
                    head
                } else {
                    Expect::Native
                },
            );
        }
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
                for args in [[a, b, "HEAD"], [a, "HEAD", b], ["HEAD", a, b]] {
                    h.assert(&["symbolic-ref", args[0], args[1], args[2]], Expect::Native);
                }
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
        h.case.replace(format!("{args:?}"));
        h.assert(&SYMBOLIC, route);
    }
    fs::write(h.cwd.join(".git/HEAD"), b"ref: refs/heads/main\n").unwrap();
    fs::write(h.cwd.join(".git/refs/heads/main"), "1".repeat(40) + "Z").unwrap();
    h.case.replace("malformed head".into());
    h.assert(&["rev-parse", PATHS[0], "HEAD"], Expect::Fallback);
    h.assert(&SYMBOLIC, Expect::Fallback);
}

#[test]
fn symbolic_head_leaves_worktree_qualified_names_to_git() {
    for (fixture, branch, stdout) in [
        (
            Fixture::Clean,
            "main-worktree/HEAD",
            "heads/main-worktree/HEAD\n",
        ),
        (
            Fixture::LinkedWorktree,
            "worktrees/linked/HEAD",
            "heads/worktrees/linked/HEAD\n",
        ),
    ] {
        let h = Harness::new(fixture);
        let rename = h.git(&["branch", "-m", branch]);
        assert!(rename.status.success(), "{rename:?}");
        let expected = h.git(&SYMBOLIC);
        assert!(expected.status.success());
        assert_eq!(expected.stderr, b"");
        assert_eq!(expected.stdout, stdout.as_bytes());
        h.assert_route(&SYMBOLIC, Expect::Fallback, Some(expected));
    }
}
