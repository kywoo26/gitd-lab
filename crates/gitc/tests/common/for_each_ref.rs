//! Table and generated parity cases for the ref formats.

#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

use std::{
    fs,
    io::BufReader,
    process::{Output, Stdio},
};

use gitd_proto::{
    client::{self, Outcome},
    frame::Route,
};
use testkit::{Fixture, assert_git_eq};

use super::common::{Expect, Harness, gitd};
use Expect::{Fallback, Native};

const TRACK: &str = "%(refname)%00%(upstream:short)%00%(objectname)%00%(upstream:track)%00%(upstream:remotename)%00%(upstream:remoteref)";

#[test]
fn upstream_format_through_gitc_and_daemon() {
    for (fixture, expected) in [
        (Fixture::Clean, Native),
        (Fixture::AheadBehind, Native),
        (Fixture::PackedRefs, Native),
        (Fixture::DetachedHead, Native),
        (Fixture::Unborn, Native),
        (Fixture::LinkedWorktree, Fallback),
        (Fixture::Reftable, Fallback),
        (Fixture::Replaced, Fallback),
    ] {
        let harness = Harness::new(fixture);
        harness.assert(
            &[
                "for-each-ref",
                "--format",
                TRACK,
                "refs/heads",
                "refs/remotes",
            ],
            expected,
        );
    }
}

fn git_ok(harness: &Harness, args: &[&str]) {
    let git = harness.git(args);
    assert!(git.status.success(), "git {args:?}: {git:?}");
}

fn compare_stdio(harness: &Harness, cases: &[(&[&str], Option<Expect>)]) {
    let mut helper = harness
        .command(gitd())
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to_helper = helper.stdin.take().unwrap();
    let mut from_helper = BufReader::new(helper.stdout.take().unwrap());
    for &(args, expected) in cases {
        let git = harness.git(args);
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let outcome = client::exchange(
            &mut to_helper,
            &mut from_helper,
            &harness.request(args),
            &mut stdout,
            &mut stderr,
        )
        .unwrap();
        match outcome {
            Outcome::Fallback => {
                assert_ne!(expected, Some(Native), "{} {args:?}: {git:?}", harness.name);
            }
            Outcome::Exit {
                code,
                route: Route::Native,
            } => {
                assert_ne!(expected, Some(Fallback), "{} {args:?}", harness.name);
                assert_eq!(git.status.code(), Some(code), "{} {args:?}", harness.name);
                assert_git_eq(
                    &harness.name,
                    args,
                    &git,
                    &Output {
                        status: git.status,
                        stdout,
                        stderr,
                    },
                );
            }
            other => panic!("{} {args:?}: {other:?}", harness.name),
        }
    }
    drop(to_helper);
    assert!(helper.wait().unwrap().success());
}

#[test]
fn a_commit_graph_can_emit_diagnostics_during_tracking() {
    let harness = Harness::new(Fixture::AheadBehind);
    let graph = harness.repo.path().join(".git/objects/info/commit-graph");
    fs::write(graph, b"corrupt").unwrap();
    let args = ["for-each-ref", "--format", TRACK];
    compare_stdio(&harness, &[(&args, Some(Fallback))]);
    git_ok(&harness, &["config", "core.commitGraph", "false"]);
    compare_stdio(&harness, &[(&args, Some(Native))]);
}

#[test]
fn a_multi_pack_index_can_emit_diagnostics_during_tracking() {
    let harness = Harness::new(Fixture::AheadBehind);
    let midx = harness
        .repo
        .path()
        .join(".git/objects/pack/multi-pack-index");
    fs::write(midx, b"corrupt").unwrap();
    let args = ["for-each-ref", "--format", TRACK];
    compare_stdio(&harness, &[(&args, Some(Fallback))]);
    git_ok(&harness, &["config", "core.multiPackIndex", "false"]);
    compare_stdio(&harness, &[(&args, Some(Native))]);
}

#[cfg(not(target_os = "macos"))]
#[test]
fn git_does_not_precompose_ref_names_off_macos() {
    let harness = Harness::new(Fixture::Clean);
    git_ok(&harness, &["branch", "cafe\u{301}"]);
    let args = ["for-each-ref", "--format", TRACK];
    compare_stdio(&harness, &[(&args, Some(Native))]);
    git_ok(&harness, &["config", "core.precomposeUnicode", "true"]);
    compare_stdio(&harness, &[(&args, Some(Fallback))]);
}

const UPSTREAMS: &[(&str, &str, &str, Option<Expect>)] = &[
    ("origin", "refs/heads/main", "", Some(Native)),
    ("origin", "refs/heads/missing", "", Some(Native)),
    (".", "refs/heads/nested/side", "", Some(Native)),
    ("unknown", "refs/heads/main", "", Some(Native)),
    ("", "refs/heads/main", "", Some(Native)),
    (
        "named",
        "refs/heads/main",
        "[remote \"named\"]\n fetch = +refs/heads/main:refs/remotes/origin/main",
        Some(Native),
    ),
    (
        "named",
        "refs/heads/main",
        "[remote \"named\"]\n fetch = garbage",
        Some(Fallback),
    ),
    (
        "origin",
        "refs/heads/main",
        "[remote \"origin\"]\n fetch = ^refs/heads/main",
        None,
    ),
    (
        "origin",
        "refs/heads/main",
        "[branch \"main\"]\n merge = refs/heads/missing",
        None,
    ),
    (
        "origin",
        "refs/heads/main",
        "[transfer]\n credentialsInUrl = broken",
        Some(Fallback),
    ),
];

#[test]
fn generated_upstreams_match_git_or_fall_back_before_output() {
    for layout in ["loose", "packed", "mixed"] {
        let mut harness = Harness::new(Fixture::AheadBehind);
        git_ok(&harness, &["branch", "nested/side", "HEAD^"]);
        git_ok(&harness, &["tag", "base", "HEAD^"]);
        git_ok(&harness, &["config", "--remove-section", "branch.main"]);
        if layout != "loose" {
            git_ok(&harness, &["pack-refs", "--all"]);
        }
        if layout != "packed" {
            git_ok(
                &harness,
                &[
                    "symbolic-ref",
                    "refs/remotes/origin/HEAD",
                    "refs/remotes/origin/main",
                ],
            );
        }
        let dotgit = harness.repo.path().join(".git");
        let config = dotgit.join("config");
        let base = fs::read_to_string(&config).unwrap();
        let format = format!("--format={TRACK}");
        let prefix = [
            "for-each-ref",
            format.as_str(),
            "refs/remotes",
            "refs/heads/",
        ];
        let glob = [
            "for-each-ref",
            "refs/heads/**/*",
            "refs/tags/[ab]*",
            "--format",
            TRACK,
        ];
        let id = |revision| {
            let output = harness.git(&["rev-parse", revision]);
            assert!(output.status.success());
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        let (local, remote, common) = (id("HEAD"), id("refs/remotes/origin/main"), id("HEAD^"));
        for (ours, theirs) in [
            (&remote, &remote),
            (&common, &remote),
            (&local, &common),
            (&local, &remote),
        ] {
            git_ok(
                &harness,
                &["update-ref", "refs/remotes/origin/main", theirs],
            );
            git_ok(&harness, &["update-ref", "refs/heads/main", ours]);
            if layout == "packed" {
                git_ok(&harness, &["pack-refs", "--all"]);
            }
            for &(remote, merge, extra, expected) in UPSTREAMS {
                let remote = if remote.is_empty() {
                    String::new()
                } else {
                    format!(" remote = {remote}\n")
                };
                fs::write(
                    &config,
                    format!("{base}\n[branch \"main\"]\n{remote} merge = {merge}\n{extra}\n"),
                )
                .unwrap();
                harness.name = format!("{layout} {ours}...{theirs} {remote:?} {merge} {extra:?}");
                compare_stdio(&harness, &[(&prefix, expected), (&glob, expected)]);
            }
        }
        fs::write(&config, base).unwrap();
        let bad = dotgit.join("refs/heads/broken");
        fs::create_dir_all(bad.parent().unwrap()).unwrap();
        for contents in [
            "broken".to_owned(),
            "ref: refs/heads/gone\n".to_owned(),
            format!(
                "{}garbage\n",
                String::from_utf8(harness.git(&["rev-parse", "HEAD"]).stdout)
                    .unwrap()
                    .trim()
            ),
        ] {
            fs::write(&bad, contents).unwrap();
            compare_stdio(&harness, &[(&prefix, Some(Fallback))]);
        }
    }
}

const OBJECTS: &str = "%(refname)%00%(objectname)%00%(*objectname)";

#[test]
fn object_format_matches_git_across_ref_storage_and_tag_kinds() {
    for layout in ["loose", "packed", "mixed"] {
        let mut harness = Harness::new(Fixture::Clean);
        harness.name = format!("object refs, {layout}");
        for (name, target) in [
            ("annotated", "HEAD"),
            ("nested", "annotated"),
            ("nested-again", "nested"),
            ("tree", "HEAD^{tree}"),
            ("blob", "HEAD:tracked.txt"),
        ] {
            git_ok(
                &harness,
                &["tag", "--no-sign", "-a", "-m", "tag", name, target],
            );
        }
        git_ok(&harness, &["tag", "lightweight", "HEAD"]);
        if layout != "loose" {
            git_ok(&harness, &["pack-refs", "--all"]);
        }
        if layout != "packed" {
            git_ok(
                &harness,
                &["symbolic-ref", "refs/tags/alias", "refs/tags/nested"],
            );
        }
        if layout == "mixed" {
            git_ok(&harness, &["tag", "-f", "lightweight", "HEAD:tracked.txt"]);
        }
        let equals = format!("--format={OBJECTS}");
        compare_stdio(
            &harness,
            &[
                (&["for-each-ref", "--format", OBJECTS], Some(Native)),
                (
                    &["for-each-ref", &equals, "refs/tags", "refs/heads"],
                    Some(Native),
                ),
                (&["for-each-ref", &equals, "refs/tags/nest*"], Some(Native)),
            ],
        );
        harness.assert(&["for-each-ref", "--format", OBJECTS], Native);
    }
}

#[test]
fn bad_tag_target_falls_back_before_any_rows() {
    let harness = Harness::new(Fixture::Clean);
    let path = harness.repo.path().join("bad-tag");
    fs::write(
        &path,
        b"object 1111111111111111111111111111111111111111\ntype commit\ntag bad\n\nmessage\n",
    )
    .unwrap();
    let args = ["hash-object", "-t", "tag", "-w", "--literally", "bad-tag"];
    let git = harness.git(&args);
    assert!(git.status.success(), "git {args:?}: {git:?}");
    let hash = String::from_utf8(git.stdout).unwrap();
    git_ok(&harness, &["update-ref", "refs/tags/bad", hash.trim()]);
    compare_stdio(
        &harness,
        &[(&["for-each-ref", "--format", OBJECTS], Some(Fallback))],
    );
}
