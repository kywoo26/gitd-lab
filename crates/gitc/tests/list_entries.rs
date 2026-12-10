//! Generated argument combinations and repository boundaries for name listings.

mod common;

use common::{Expect::*, Harness};
use std::fs;
use testkit::Fixture;

const TREE: &[&str] = &["-r", "--name-only", "-z", "HEAD"];
const OTHERS: &[&str] = &["--others", "--exclude-standard", "-z"];
const STAGE: &[&str] = &["--stage", "-z"];

#[test]
fn listing_fragments_agree_with_git() {
    for fixture in [
        Fixture::Clean,
        Fixture::SubmoduleClean,
        Fixture::MergeConflict,
    ] {
        let mut harness = Harness::new(fixture);
        fs::create_dir_all(harness.cwd.join(".git/info")).unwrap();
        for (path, contents) in [
            (".gitignore", "*.tmp\n!keep.tmp\n"),
            (".git/info/exclude", "exclude-me\n"),
            ("drop.tmp", ""),
            ("keep.tmp", ""),
            ("exclude-me", ""),
            ("with space 한글", ""),
        ] {
            fs::write(harness.cwd.join(path), contents).unwrap();
        }
        #[cfg(unix)]
        fs::write(harness.cwd.join("tab\tline\n\""), "").unwrap();
        let added = harness.git(&["add", "--", "with space 한글"]);
        assert!(added.status.success(), "{added:?}");
        if matches!(fixture, Fixture::Clean) {
            fs::create_dir(harness.cwd.join("dir")).unwrap();
            for name in ["dir.txt", "dir/한글"] {
                fs::write(harness.cwd.join(name), "").unwrap();
            }
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt as _;
                fs::write(
                    harness
                        .cwd
                        .join(std::ffi::OsStr::from_bytes(b"dir/raw-\xff")),
                    "",
                )
                .unwrap();
            }
            for args in [
                &["add", "--", "dir", "dir.txt"][..],
                &["commit", "-m", "tree names"],
            ] {
                let result = harness.git(args);
                assert!(result.status.success(), "{result:?}");
            }
        }

        for (command, flags) in [("ls-tree", TREE), ("ls-files", OTHERS), ("ls-files", STAGE)] {
            for seed in 1u64..=9 {
                harness.name = format!("{fixture:?}, seed {seed}");
                let mut state = seed;
                let mut next = || {
                    state = (state * 48271) % 2_147_483_647;
                    usize::try_from(state).unwrap()
                };
                let mut options = flags.to_vec();
                for _ in 0..next() % 5 {
                    let repeat = flags[next() % flags.len()];
                    if repeat != "HEAD" {
                        options.push(repeat);
                    }
                }
                for i in (1..options.len()).rev() {
                    options.swap(i, next() % (i + 1));
                }
                let mut args = vec![command];
                args.extend(options);
                let boundary = args.len();
                if flags != TREE || seed % 2 == 0 {
                    args.push("--");
                }
                if flags == STAGE {
                    args.extend(["tracked.txt", "with space 한글", "module", "missing"]);
                    args.push(args[boundary + 1 + next() % 4]);
                }
                harness.assert(&args, Native);
                args.insert(boundary, "--unsupported");
                harness.assert(&args, Fallback);
            }
        }
    }
}

#[test]
fn listings_leave_unsupported_paths_and_repository_states_to_git() {
    let harness = Harness::new(Fixture::SubmoduleClean);
    for args in [
        &["ls-tree", "-r", "--name-only", "-z", "HEAD", "--", "module"][..],
        &["ls-tree", "-r", "--name-only", "-z", "missing", "--"],
        &["ls-files", "--stage", "-z", "--", "module/a"],
        &["ls-files", "--stage", "-z", "--", "*.txt"],
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            "module",
        ],
    ] {
        harness.assert(args, Fallback);
    }
    for fixture in [Fixture::Unborn, Fixture::AmbiguousHead, Fixture::Replaced] {
        Harness::new(fixture).assert(
            &["ls-tree", "-r", "--name-only", "-z", "HEAD", "--"],
            Fallback,
        );
    }
    Harness::new(Fixture::SparseIndex).assert(
        &["ls-files", "--others", "--exclude-standard", "-z", "--"],
        Fallback,
    );
}
