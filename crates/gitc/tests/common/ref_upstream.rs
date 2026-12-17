use std::fs;

use super::{Fallback, Fixture, Harness, Native, compare_stdio, git_ok};

const METADATA: &str = "%(upstream:remotename)%00%(upstream:remoteref)";

#[test]
fn generated_upstream_and_ref_formats() {
    let harness = Harness::new(Fixture::AheadBehind);
    for args in [
        &["remote", "add", "second", "../unused.git"][..],
        &[
            "config",
            "remote.second.fetch",
            "+refs/heads/review:refs/remotes/second/staging",
        ],
        &["update-ref", "refs/remotes/second/staging", "HEAD^"],
        &["branch", "review", "HEAD^"],
        &["config", "branch.review.remote", "second"],
        &["config", "branch.review.merge", "refs/heads/review"],
        &["branch", "local"],
        &["config", "branch.local.remote", "."],
        &["config", "branch.local.merge", "refs/heads/main"],
        &["branch", "gone"],
        &["config", "branch.gone.remote", "origin"],
        &["config", "branch.gone.merge", "refs/heads/deleted"],
        &["branch", "untracked"],
        &["branch", "no-mapping"],
        &["config", "branch.no-mapping.remote", "second"],
        &["config", "branch.no-mapping.merge", "refs/heads/unmapped"],
        &["tag", "main"],
        &["tag", "origin/main"],
        &["tag", "--no-sign", "-am", "release", "annotated"],
        &["pack-refs", "--all"],
        &[
            "symbolic-ref",
            "refs/remotes/second/HEAD",
            "refs/remotes/second/staging",
        ],
    ] {
        git_ok(&harness, args);
    }
    let upstream = [
        "%(upstream:short)",
        "%(upstream:track)",
        "%(upstream:remotename)",
        "%(upstream:remoteref)",
    ];
    let pieces = [
        "%(refname)",
        "%(refname:short)",
        "%(symref)",
        "%(symref:short)",
        "%(HEAD)",
        "%00",
        "%(objectname)",
        "%(*objectname)",
    ];
    let formats: Vec<_> = upstream
        .iter()
        .flat_map(|a| {
            pieces
                .iter()
                .flat_map(move |b| [format!("{a}{b}%00{a}"), format!("{b}{a}%00{b}")])
        })
        .collect();
    let argv: Vec<_> = formats
        .iter()
        .map(|f| {
            [
                "for-each-ref",
                "--format",
                f,
                "refs/heads",
                "refs/heads/main",
                "refs/remotes",
                "refs/tags",
            ]
        })
        .collect();
    let cases: Vec<_> = argv.iter().map(|args| (&args[..], Some(Native))).collect();
    for strict in ["true", "false"] {
        harness.case.replace(strict.into());
        git_ok(&harness, &["config", "core.warnAmbiguousRefs", strict]);
        compare_stdio(&harness, &cases);
    }
    harness.assert(
        &["for-each-ref", "--format", METADATA, "refs/heads"],
        Native,
    );
    for unsupported in [
        "%(upstream:remotename)%00%(upstream:trackshort)",
        "%(upstream:remoteref)%00%(push:remoteref)",
    ] {
        harness.assert(&["for-each-ref", "--format", unsupported], Fallback);
    }
}

#[test]
fn metadata_does_not_walk_history_but_checks_remote_configuration() {
    let harness = Harness::new(Fixture::AheadBehind);
    let git_dir = harness.repo.path().join(".git");
    fs::write(git_dir.join("objects/info/commit-graph"), b"corrupt").unwrap();
    let args = ["for-each-ref", "--format", METADATA, "refs/heads"];
    harness.assert(&args, Native);

    // A malformed refspec on an unrelated remote still triggers a Git diagnostic.
    git_ok(&harness, &["config", "remote.second.fetch", "+"]);
    harness.case.replace("bad fetch".into());
    harness.assert(&args, Fallback);
    git_ok(&harness, &["config", "--unset", "remote.second.fetch"]);
    harness.case.replace("includes".into());

    // Several include paths in one section can reverse configuration precedence.
    for (file, remote) in [("first.cfg", "unused"), ("second.cfg", "origin")] {
        fs::write(
            git_dir.join(file),
            format!("[branch \"main\"]\n remote = {remote}\n"),
        )
        .unwrap();
        git_ok(&harness, &["config", "--add", "include.path", file]);
    }
    harness.assert(&args, Fallback);
}

#[test]
fn nul_in_upstream_configuration_falls_back_before_output() {
    let harness = Harness::new(Fixture::AheadBehind);
    let config = harness.repo.path().join(".git/config");
    let original = fs::read(&config).unwrap();
    let args = ["for-each-ref", "--format", METADATA, "refs/heads/main"];
    for suffix in [
        &b"\n[branch \"main\"]\n remote = origin\0junk\n"[..],
        &b"\n[remote \"origin\"]\n fetch = +refs/heads/*:refs/remotes/origin/*\0junk\n"[..],
    ] {
        let mut raw = original.clone();
        raw.extend_from_slice(suffix);
        harness.case.replace(format!("{suffix:?}"));
        fs::write(&config, raw).unwrap();
        harness.assert(&args, Fallback);
    }
}
