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
        if matches!(fixture, Fixture::SubmoduleClean) {
            harness.assert(&["ls-files", "--stage", "-z", "--", "module/a"], Fallback);
        }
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
            let commit = harness.git(&["commit", "-m", "special tree name"]);
            assert!(commit.status.success(), "{commit:?}");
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
fn depth_errors_and_raw_index_modes_fall_back_before_output() {
    use sha1::{Digest as _, Sha1};

    let harness = Harness::new(Fixture::Clean);
    fs::create_dir_all(harness.cwd.join("z/deep")).unwrap();
    fs::write(harness.cwd.join("z/deep/file"), "").unwrap();
    for args in [
        &["add", "z"][..],
        &["commit", "-m", "nested tree"],
        &["config", "core.maxTreeDepth", "1"],
        &["update-index", "--index-version", "2"],
    ] {
        let output = harness.git(args);
        assert!(output.status.success(), "{output:?}");
    }
    let args = ["ls-tree", "-r", "--name-only", "-z", "HEAD", "--"];
    let git = harness.git(&args);
    assert_eq!(git.status.code(), Some(1));
    assert_eq!(git.stdout, b"tracked.txt\0");
    assert!(
        git.stderr
            .starts_with(b"error: exceeded maximum allowed tree depth")
    );
    harness.assert_route(&args, Fallback, Some(git));

    let path = harness.cwd.join(".git/index");
    let mut index = fs::read(&path).unwrap();
    index.truncate(index.len() - 20);
    index[36..40].copy_from_slice(&0o100_664u32.to_be_bytes());
    index.extend_from_slice(&Sha1::digest(&index));
    fs::write(path, index).unwrap();
    let args = ["ls-files", "--stage", "-z", "--", "tracked.txt"];
    let git = harness.git(&args);
    assert!(git.stdout.starts_with(b"100664 "));
    harness.assert_route(&args, Fallback, Some(git));
}
