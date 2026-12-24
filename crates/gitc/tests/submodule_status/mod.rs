use std::io::Write as _;

use super::{Expect, Fixture, Harness, Stdio, assert_stdio};
use Expect::{Fallback, Native};

const SUB_STATUS: &[&str] = &["submodule", "status"];
const ENDED: &[&str] = &["submodule", "status", "--"];

#[test]
fn submodule_status_paths_and_options() {
    let mut harness = Harness::new(Fixture::SubmoduleModified);
    harness.assert(SUB_STATUS, Native);
    harness.assert(ENDED, Native);
    harness.assert(&["submodule", "status", "--", "module"], Fallback);
    harness.cwd = harness.repo.path().join("nested");
    std::fs::create_dir(&harness.cwd).unwrap();
    harness.assert(SUB_STATUS, Native);
    harness.assert(ENDED, Native);
    for arg in ["--recursive", "--cached", "module"] {
        harness.assert(&["submodule", "status", arg], Fallback);
    }
    harness.cwd = harness.repo.path().join("module");
    std::fs::remove_file(harness.cwd.join(".git")).unwrap();
    harness.assert(SUB_STATUS, Native);
}

#[test]
fn submodule_status_goes_by_leading_settings() {
    let harness = Harness::new(Fixture::SubmoduleClean);
    // A commit without a name, which git abbreviates.
    for args in [
        "remote remove origin",
        "commit -q --allow-empty -m next",
        "checkout -q --detach HEAD^",
        "config core.abbrev 9",
    ] {
        let args = ["-C", "module"].into_iter().chain(args.split(' '));
        let done = harness.git(&args.collect::<Vec<_>>());
        assert!(done.status.success(), "{done:?}");
    }
    for (setting, expect) in [
        ("core.abbrev=12", Native),
        ("core.abbrev=bogus", Fallback),
        ("submodule.module.active=false", Native),
    ] {
        harness.assert(&[&["-c", setting], SUB_STATUS].concat(), expect);
    }
}

#[rustfmt::skip]
const HISTORIES: &[(&str, Expect)] = &[
    ("", Native),
    ("tag -am release v1", Native),
    ("tag v1", Native),
    ("tag -am release v1 HEAD^", Fallback),
    ("tag v1 HEAD^;commit --allow-empty -qm next;commit --allow-empty -qm next", Fallback),
    ("tag v1;checkout --detach HEAD^", Fallback),
    ("tag -am release v1;tag v2", Fallback),
    ("branch ancestor HEAD^;checkout --detach;branch -D main", Fallback),
    ("checkout --detach HEAD^", Native),
    ("checkout --detach HEAD^;config core.abbrev 12", Native),
    ("checkout --detach HEAD^;config core.abbrev no", Native),
    ("update-ref refs/remotes/origin/main HEAD;checkout --detach;branch -D main", Native),
    ("merge", Native),
    ("old-layout", Native),
    ("symbolic-ref refs/heads/alias refs/heads/main;symbolic-ref HEAD refs/heads/alias", Native),
    ("bad-child-config", Fallback),
];
#[test]
fn submodule_status_history_by_index_state() {
    use std::fs;
    // Each history is crossed with uninitialized, matched, mismatched, and
    // unmerged gitlinks. Complex naming is deliberately handed back.
    for &(history, initialized) in HISTORIES {
        let mut harness = Harness::new(Fixture::SubmoduleClean);
        harness.name = history.to_owned();
        let git = |args: &[&str]| {
            let output = harness.git(args);
            assert!(output.status.success(), "{args:?}: {output:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let child = |args: &str| {
            git(&["-C", "module"]
                .into_iter()
                .chain(args.split_whitespace())
                .collect::<Vec<_>>())
        };
        let base = child("rev-parse HEAD");
        child("commit --allow-empty -qm next");
        match history {
            "merge" => {
                let merge = child("commit-tree HEAD^{tree} -p HEAD -p HEAD^ -m merge");
                child(&format!("reset --hard {merge}"));
            }
            "old-layout" => {
                let repo = harness.repo.path();
                let gitfile = repo.join("module/.git");
                fs::remove_file(&gitfile).unwrap();
                fs::rename(repo.join(".git/modules/module"), &gitfile).unwrap();
                git(&[
                    "config",
                    "--file",
                    "module/.git/config",
                    "--unset",
                    "core.worktree",
                ]);
            }
            "bad-child-config" | "" => (),
            _ => {
                for step in history.split(';') {
                    child(step);
                }
            }
        }
        let head = child("rev-parse HEAD");
        let alternate = if head == base {
            child("rev-parse main")
        } else {
            base
        };
        if history == "bad-child-config" {
            child("config core.abbrev bogus");
        }
        let stage = |oid: &str| {
            git(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{oid},module"),
            ])
        };
        for oid in [&head, &alternate] {
            stage(oid);
            harness.case.replace(oid.clone());
            assert_stdio(&harness, SUB_STATUS, initialized);
        }
        let mut index = harness
            .command("git")
            .args(["update-index", "--index-info"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            index.stdin.take().unwrap(),
            "0 {}\tmodule\n160000 {head} 1\tmodule\n160000 {alternate} 2\tmodule",
            "0".repeat(40)
        )
        .unwrap();
        assert!(index.wait().unwrap().success());
        harness.case.replace("unmerged".into());
        assert_stdio(&harness, SUB_STATUS, Native);

        stage(&head);
        harness.case.replace("uninitialized".into());
        fs::remove_dir_all(harness.repo.path().join("module")).unwrap();
        assert_stdio(&harness, SUB_STATUS, Native);
    }
}

mod gitdir_cases;

#[test]
fn accepts_unused_config_and_common_gitmodules_values() {
    let harness = Harness::new(Fixture::SubmoduleClean);
    for (key, value) in [
        ("submodule.module.unknown", "whatever"),
        ("submodule.module.update", "irrelevant"),
        ("core.fsmonitor", "false"),
        ("index.threads", "4"),
    ] {
        assert!(harness.git(&["config", key, value]).status.success());
    }

    let gitmodules = harness.repo.path().join(".gitmodules");
    let original = std::fs::read_to_string(&gitmodules).unwrap();
    std::fs::write(
        gitmodules,
        format!(
            "{original}[submodule \"module\"]\n path = module\n ignore = dirty\n update = none\n fetchRecurseSubmodules = on-demand\n unknown\n"
        ).replace('\n', "\r\n"),
    ).unwrap();
    harness.assert(&["rev-parse", "HEAD"], Native);
    assert_stdio(&harness, SUB_STATUS, Native);

    assert!(
        harness
            .git(&["config", "submodule.module.active", "false"])
            .status
            .success()
    );
    harness.case.replace("inactive".into());
    assert_stdio(&harness, SUB_STATUS, Native);
}

#[test]
fn index_order_and_exact_ref_ties_match_git() {
    let harness = Harness::new(Fixture::SubmoduleClean);
    let git = |args: &[&str]| {
        let output = harness.git(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let oid = git(&["-C", "module", "rev-parse", "HEAD"]);
    git(&["-C", "module", "branch", "aaa"]);
    for path in ["zzz", "aaa"] {
        git(&[
            "config",
            "-f",
            ".gitmodules",
            &format!("submodule.{path}.path"),
            path,
        ]);
        git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{oid},{path}"),
        ]);
    }
    let expected = format!("-{oid} aaa\n {oid} module (heads/aaa)\n-{oid} zzz");
    assert_eq!(git(SUB_STATUS), expected);
    assert_stdio(&harness, SUB_STATUS, Native);
}
