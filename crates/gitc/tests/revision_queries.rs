//! Fixed pairs and seeded combinations of revision and path arguments.

#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
mod common;
#[path = "common/repo_location.rs"]
mod repo_location;
#[path = "common/rev_spellings.rs"]
mod rev_spellings;
#[path = "common/worktree_refs.rs"]
mod worktree_refs;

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

#[expect(clippy::unwrap_used, reason = "fixture setup must return UTF-8 output")]
fn git(h: &Harness, args: &[&str]) -> String {
    let output = h.git(args);
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn check_single_commit(h: &Harness, name: &str, expect: Expect) {
    h.assert(
        &["diff", "--name-status", "--no-renames", "-z", name],
        expect,
    );
    h.assert(
        &["log", "-1", "--format=%H%x00%s%x00%P", name, "--"],
        expect,
    );
}

#[test]
fn full_commit_id_in_diff() {
    let h = Harness::new(Fixture::Staged);
    let base = git(&h, &["rev-parse", "HEAD"]);
    git(&h, &["commit", "-m", "second"]);
    let head = git(&h, &["rev-parse", "HEAD"]);
    for name in [&base, &head] {
        for args in [
            ["diff", "--name-status", "--no-renames", "-z", name],
            ["diff", "--cached", "--name-only", name, "--"],
        ] {
            h.assert(&args, Expect::Native);
        }
    }
    fs::write(h.cwd.join(&base), "ambiguous path").unwrap();
    h.assert(&["diff", "--name-only", &base], Expect::Fallback);
    h.assert(&["diff", "--name-only", &base, "--"], Expect::Native);
}

#[test]
fn full_commit_id_in_log() {
    let h = Harness::new(Fixture::Staged);
    let base = git(&h, &["rev-parse", "HEAD"]);
    git(&h, &["commit", "-m", "second"]);
    let head = git(&h, &["rev-parse", "HEAD"]);
    for name in [&base, &head] {
        h.assert(
            &["log", "-1", "--format=%H%x00%s%x00%P", name, "--"],
            Expect::Native,
        );
    }
    git(&h, &["repack", "-ad"]);
    git(&h, &["commit-graph", "write", "--reachable"]);
    check_single_commit(&h, &base, Expect::Native);
    check_single_commit(&h, &head, Expect::Native);
}

#[test]
fn full_commit_id_excludes_non_commits_and_ambiguous_names() {
    let h = Harness::new(Fixture::Staged);
    git(&h, &["commit", "-m", "second"]);
    let head = git(&h, &["rev-parse", "HEAD"]);
    for name in [
        head.to_ascii_uppercase(),
        format!("{head:.12}"),
        "1".repeat(40),
        git(&h, &["rev-parse", "HEAD^{tree}"]),
        git(&h, &["rev-parse", "HEAD:tracked.txt"]),
    ] {
        check_single_commit(&h, &name, Expect::Fallback);
    }
    let check = |expect| {
        check_single_commit(&h, &head, expect);
        h.assert(&["cat-file", "-e", &format!("{head}^{{commit}}")], expect);
        h.assert(&["rev-list", "--count", &format!("{head}..main")], expect);
        h.assert(&["merge-base", "--is-ancestor", "main", &head], expect);
    };
    check(Expect::Native);
    for kind in ["heads", "tags"] {
        let same_name = format!("refs/{kind}/{head}");
        h.case.replace(same_name.clone());
        git(&h, &["update-ref", &same_name, "HEAD^"]);
        check(Expect::Fallback);
        git(&h, &["pack-refs", "--all", "--prune"]);
        check(Expect::Fallback);
        git(&h, &["update-ref", "-d", &same_name]);
    }
}

#[test]
fn full_commit_id_leaves_history_overrides_to_git() {
    for fixture in [Fixture::Shallow, Fixture::Replaced] {
        let h = Harness::new(fixture);
        let head = git(&h, &["rev-parse", "HEAD"]);
        check_single_commit(&h, &head, Expect::Fallback);
    }
}

#[test]
fn full_commit_id_checks_the_object_even_with_a_commit_graph() {
    let h = Harness::new(Fixture::Clean);
    let head = git(&h, &["rev-parse", "HEAD"]);
    git(&h, &["commit-graph", "write", "--reachable"]);
    let log = ["log", "-1", "--format=%H", &head, "--"];
    h.assert(&log, Expect::Native);
    let (dir, file) = head.split_at(2);
    let loose = h.cwd.join(".git/objects").join(dir).join(file);
    let saved = loose.with_extension("original");
    fs::rename(&loose, &saved).unwrap();
    h.assert(&log, Expect::Fallback);
    let mut corrupt = fs::read(saved).unwrap();
    corrupt.extend(b"trailing bytes");
    fs::write(loose, corrupt).unwrap();
    check_single_commit(&h, &head, Expect::Fallback);
}

#[test]
fn diff_checks_parent_lines_for_full_commit_id_branch_and_head() {
    let h = Harness::new(Fixture::Clean);
    let tree = git(&h, &["rev-parse", "HEAD^{tree}"]);
    let parent = git(&h, &["rev-parse", "HEAD"]);
    let head = h.cwd.join(".git/HEAD");
    for (parents, route, code) in [
        (parent.as_str(), Expect::Native, 0),
        ("zzzz", Expect::Fallback, 128),
        (tree.as_str(), Expect::Fallback, 128),
        (&format!("{parent}\nparent {tree}"), Expect::Fallback, 128),
    ] {
        let identity = "A <a@example.com> 1700000000 +0000";
        let raw = format!(
            "tree {tree}\nparent {parents}\nauthor {identity}\ncommitter {identity}\n\ntest\n"
        );
        fs::write(h.cwd.join("commit"), raw).unwrap();
        let id = git(
            &h,
            &["hash-object", "-t", "commit", "-w", "--literally", "commit"],
        );
        let check = |name: &str| {
            for prefix in [
                &["diff", "--name-only"][..],
                &["diff", "--cached", "--name-status", "-z", "--no-renames"],
            ] {
                let args = [prefix, &[name, "--"]].concat();
                let output = h.git(&args);
                assert_eq!(output.status.code(), Some(code), "{args:?} {output:?}");
                h.assert_route(&args, route, Some(output));
            }
        };
        check(&id);
        fs::write(h.cwd.join(".git/refs/heads/badp"), format!("{id}\n")).unwrap();
        fs::write(&head, "ref: refs/heads/badp\n").unwrap();
        check("badp");
        check("HEAD");
        fs::write(&head, format!("{id}\n")).unwrap();
        check("HEAD");
    }
}
