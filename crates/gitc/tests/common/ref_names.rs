#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
use super::{Fallback, Fixture, Harness, Native, compare_stdio, git_ok};

#[test]
fn shared_refs_and_worktree_heads_match_git() {
    let mut harness = Harness::new(Fixture::LinkedWorktree);
    let linked = harness.repo.path().to_owned();
    let main = linked.parent().unwrap().join("repo");
    for args in [
        &["remote", "add", "origin", "../unused.git"][..],
        &["update-ref", "refs/remotes/origin/main", "main"],
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
        &["branch", "topic"],
        &["branch", "--set-upstream-to=origin/main", "topic"],
        &["config", "extensions.worktreeConfig", "true"],
        &["config", "--worktree", "branch.linked.remote", "origin"],
        &[
            "config",
            "--worktree",
            "branch.linked.merge",
            "refs/heads/main",
        ],
    ] {
        git_ok(&harness, args);
    }
    for namespace in ["worktree", "bisect", "rewritten"] {
        let name = format!("refs/{namespace}/linked");
        git_ok(&harness, &["update-ref", &name, "HEAD"]);
        let name = format!("refs/{namespace}/main");
        git_ok(&harness, &["-C", "../repo", "update-ref", &name, "HEAD"]);
    }
    let cases: &[(&[&str], _)] = &[
        (
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
            Some(Native),
        ),
        (
            &[
                "for-each-ref",
                "--format=%(refname)%00%(symref)%00%(HEAD)",
                "refs/heads",
                "refs/remotes/origin",
            ],
            Some(Native),
        ),
        (
            &[
                "for-each-ref",
                "--format=%(upstream:remotename)%00%(upstream:remoteref)",
                "refs/heads/topic",
            ],
            Some(Native),
        ),
        (&["for-each-ref", "--format", super::TRACK], Some(Native)),
    ];
    for packed in [false, true] {
        if packed {
            git_ok(&harness, &["pack-refs", "--all"]);
        }
        for cwd in [&main, &linked] {
            harness.cwd.clone_from(cwd);
            harness.case.replace(format!("{cwd:?} packed={packed}"));
            compare_stdio(&harness, cases);
        }
    }
    git_ok(&harness, &["checkout", "--detach", "-q"]);
    compare_stdio(&harness, cases);
}

#[test]
fn linked_ref_conflicts_and_corruption_delegate_before_output() {
    use std::fs;

    let harness = Harness::new(Fixture::LinkedWorktree);
    let common = harness.repo.path().parent().unwrap().join("repo/.git");
    let git_dir = common.join("worktrees/linked");
    let id = fs::read(common.join("refs/heads/linked")).unwrap();
    let args = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
    git_ok(&harness, &["branch", "SAVED_HEAD"]);
    compare_stdio(&harness, &[(&args, Some(Native))]);
    for (path, contents) in [
        (common.join("main"), &id[..]),
        (git_dir.join("SAVED_HEAD"), &id),
        (git_dir.join("refs/heads/main"), &id),
        (git_dir.join("refs/worktree/broken"), b"bad\n"),
        (common.join("refs/tags/broken"), b"bad\n"),
    ] {
        harness.case.replace(format!("{path:?}"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        compare_stdio(&harness, &[(&args, Some(Fallback))]);
        fs::remove_file(path).unwrap();
        compare_stdio(&harness, &[(&args, Some(Native))]);
    }
    #[cfg(unix)]
    {
        let refs = git_dir.join("refs");
        fs::rename(&refs, git_dir.join("saved-refs")).unwrap();
        std::os::unix::fs::symlink("saved-refs", refs).unwrap();
        compare_stdio(&harness, &[(&args, Some(Fallback))]);
    }
}

#[test]
fn generated_ref_name_formats() {
    let harness = Harness::new(Fixture::Clean);
    git_ok(&harness, &["tag", "main"]);
    git_ok(
        &harness,
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git_ok(&harness, &["pack-refs", "--all"]);
    git_ok(
        &harness,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let pieces = [
        "%(refname)",
        "%(refname:short)",
        "%(HEAD)",
        "%(symref)",
        "%(symref:short)",
        "%00",
    ];
    let mut formats = Vec::new();
    for a in pieces {
        for b in pieces {
            formats.push(format!("--format={a}{b}%00{a}"));
        }
    }
    // xorshift32 keeps this corpus reproducible on both OSes without a dependency.
    let mut seed = 0x117a_2440_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    for _ in 0..64 {
        let mut format = String::from("--format=");
        for _ in 0..=(next() % 24) {
            format.push_str(pieces[next() % pieces.len()]);
        }
        formats.push(format);
    }
    let argv: Vec<_> = formats
        .iter()
        .map(|f| {
            [
                "for-each-ref",
                f,
                "refs/remotes",
                "refs/tags",
                "refs/heads",
                "refs/heads/main",
            ]
        })
        .collect();
    let cases: Vec<_> = argv.iter().map(|args| (&args[..], Some(Native))).collect();
    for detached in [false, true] {
        if detached {
            git_ok(&harness, &["checkout", "--detach", "-q"]);
        }
        for strict in ["true", "false"] {
            harness.case.replace(format!("{detached} {strict}"));
            git_ok(&harness, &["config", "core.warnAmbiguousRefs", strict]);
            compare_stdio(&harness, &cases);
        }
    }
    harness.assert(&["for-each-ref", "--format=%(HEAD)%00%(absent)"], Fallback);
    git_ok(
        &harness,
        &["symbolic-ref", "refs/heads/dangling", "refs/heads/gone"],
    );
    harness.case.replace("dangling".into());
    harness.assert(&["for-each-ref", "--format=%(refname:short)"], Fallback);
}

#[test]
fn root_refs_and_chained_targets_delegate_before_output() {
    let harness = Harness::new(Fixture::Clean);
    git_ok(&harness, &["branch", "ORIG_HEAD"]);
    git_ok(&harness, &["update-ref", "ORIG_HEAD", "refs/heads/main"]);
    harness.assert(&["for-each-ref", "--format=%(refname:short)"], Fallback);

    git_ok(
        &harness,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    git_ok(
        &harness,
        &["symbolic-ref", "refs/heads/second", "refs/heads/alias"],
    );
    harness.assert(&["for-each-ref", "--format=%(symref)"], Fallback);
    Harness::new(Fixture::Unborn).assert(&["for-each-ref", "--format=%(HEAD)"], Native);
}

#[test]
fn included_config_controls_both_short_atoms() {
    let harness = Harness::new(Fixture::Clean);
    git_ok(&harness, &["tag", "main"]);
    git_ok(
        &harness,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    git_ok(
        &harness,
        &["symbolic-ref", "refs/remotes/chain/HEAD", "refs/tags/main"],
    );
    git_ok(&harness, &["config", "core.warnAmbiguousRefs", "false"]);
    for (file, value) in [(".git/strict.cfg", "true"), (".git/loose.cfg", "false")] {
        git_ok(
            &harness,
            &["config", "--file", file, "core.warnAmbiguousRefs", value],
        );
    }

    for (key, paths, direct, chained) in [
        (
            "includeIf.onbranch:main.path",
            &["strict.cfg"][..],
            Native,
            Fallback,
        ),
        (
            "includeIf.onbranch:alias.path",
            &["strict.cfg"][..],
            Native,
            Fallback,
        ),
        (
            "includeIf.onbranch:main.path",
            &["strict.cfg", "loose.cfg"][..],
            Fallback,
            Fallback,
        ),
        (
            "include.path",
            &["strict.cfg", "loose.cfg"][..],
            Fallback,
            Fallback,
        ),
        ("include.path", &["strict.cfg"][..], Native, Native),
    ] {
        for path in paths {
            git_ok(&harness, &["config", "--add", key, path]);
        }
        for (target, route) in [("refs/heads/main", direct), ("refs/heads/alias", chained)] {
            harness.case.replace(format!("{key} {paths:?} {target}"));
            git_ok(&harness, &["symbolic-ref", "HEAD", target]);
            for args in [
                &[
                    "for-each-ref",
                    "--format=%(refname:short)",
                    "refs/heads/main",
                    "refs/tags/main",
                ][..],
                &[
                    "for-each-ref",
                    "--format=%(symref:short)",
                    "refs/remotes/chain/HEAD",
                ],
            ] {
                compare_stdio(&harness, &[(args, Some(route))]);
                harness.assert(args, route);
            }
        }
        git_ok(&harness, &["config", "--unset-all", key]);
    }
}
