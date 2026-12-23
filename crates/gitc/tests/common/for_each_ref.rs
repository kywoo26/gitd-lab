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
        (Fixture::PackedRefsCrlf, Fallback),
        (Fixture::DetachedHead, Native),
        (Fixture::Unborn, Native),
        (Fixture::LinkedWorktree, Native),
        (Fixture::Reftable, Fallback),
        (Fixture::Replaced, Fallback),
    ] {
        if fixture.skip_reason().is_some() {
            continue;
        }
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
                assert!(stdout.is_empty() && stderr.is_empty(), "{args:?}");
            }
            Outcome::Exit {
                code,
                route: Route::Native,
            } => {
                assert_ne!(expected, Some(Fallback), "{} {args:?}", harness.name);
                assert_eq!(git.status.code(), Some(code), "{} {args:?}", harness.name);
                assert_git_eq(
                    ("stdio", harness.context()),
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

#[test]
fn only_the_upstream_format_validates_remote_config() {
    let harness = Harness::new(Fixture::AheadBehind);
    let tracking = ["for-each-ref", "--format", TRACK];
    let rev = ["rev-parse", "HEAD"];
    let log = ["log", "-n", "1", "--format=%H"];
    let native = [
        (&rev[..], Some(Native)),
        (&log[..], Some(Native)),
        (&tracking[..], Some(Native)),
    ];
    for (key, value) in [
        ("gh-resolved", "base"),
        ("push", "refs/heads/*:refs/heads/*"),
        ("pushurl", "file:///unused"),
        ("lfsurl", "https://example.invalid/lfs"),
        ("tagOpt", "--no-tags"),
        ("prune", "yes"),
    ] {
        git_ok(
            &harness,
            &["config", &format!("remote.origin.{key}"), value],
        );
    }
    compare_stdio(&harness, &native);
    git_ok(
        &harness,
        &[
            "config",
            "remote.origin.push",
            "refs/heads/*:refs/heads/main",
        ],
    );
    harness.case.replace("bad push".into());
    compare_stdio(
        &harness,
        &[native[0], native[1], (&tracking, Some(Fallback))],
    );
}

#[test]
fn normal_single_and_split_graphs_allow_tracking() {
    for split in [false, true] {
        let harness = Harness::new(Fixture::AheadBehind);
        harness.case.replace(format!("split {split}"));
        let mut write = vec!["commit-graph", "write", "--reachable"];
        if split {
            write.push("--split=no-merge");
        }
        git_ok(&harness, &write);
        let args = ["for-each-ref", "--format", TRACK, "refs/heads"];
        compare_stdio(&harness, &[(&args, Some(Native))]);
        git_ok(
            &harness,
            &["commit", "--allow-empty", "-qm", "not in the graph"],
        );
        harness.case.replace(format!("split {split} + commit"));
        compare_stdio(&harness, &[(&args, Some(Native))]);
        if split {
            git_ok(&harness, &write);
            harness.case.replace("second layer".into());
            compare_stdio(&harness, &[(&args, Some(Native))]);
        }
    }
}

#[test]
fn tracking_counts_one_exclusive_commit_with_five_thousand_ancestors() {
    use std::io::Write as _;

    let harness = Harness::new(Fixture::AheadBehind);
    let mut import = harness
        .command("git")
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = import.stdin.take().unwrap();
    for index in 1..=5000 {
        write!(
            stdin,
            "commit refs/heads/long\ncommitter t <t@t> {index} +0000\ndata 0\n\n"
        )
        .unwrap();
    }
    drop(stdin);
    assert!(import.wait().unwrap().success());
    git_ok(
        &harness,
        &["update-ref", "refs/remotes/origin/long", "long~1"],
    );
    git_ok(
        &harness,
        &["branch", "--set-upstream-to=origin/long", "long"],
    );
    let args = ["for-each-ref", "--format", TRACK, "refs/heads/long"];
    compare_stdio(&harness, &[(&args, Some(Native))]);
    git_ok(&harness, &["commit-graph", "write", "--reachable"]);
    harness.case.replace("graph".into());
    compare_stdio(&harness, &[(&args, Some(Native))]);
}

#[test]
fn packed_refs_variants_use_the_common_repository_gate() {
    let harness = Harness::new(Fixture::PackedRefs);
    let packed = harness.repo.path().join(".git/packed-refs");
    let original = fs::read_to_string(&packed).unwrap();
    let [header, first, second, peel]: [&str; 4] =
        original.lines().collect::<Vec<_>>().try_into().unwrap();
    let tracking = ["for-each-ref", "--format", TRACK];
    for (contents, expected) in [
        (format!("{first}\n{second}\n{peel}\n"), Native),
        (format!("{header}\n{first}\n{second}\n{peel}\r\n"), Fallback),
        (format!("# unknown\n{first}\n{second}\n{peel}\n"), Fallback),
        (format!("{header}\n{first}\n\n{second}\n{peel}\n"), Fallback),
        (format!("{header}\n{second}\n{peel}\n{first}\n"), Fallback),
        (format!("{header}\n{first}\n{second}\n{peel} \n"), Fallback),
    ] {
        fs::write(&packed, contents).unwrap();
        compare_stdio(
            &harness,
            &[
                (&tracking, Some(expected)),
                (&["rev-parse", "HEAD"], Some(expected)),
                (&["log", "-n", "1", "--format=%H"], Some(expected)),
            ],
        );
    }
}

#[test]
fn a_shared_boundary_with_a_non_commit_object_falls_back() {
    let harness = Harness::new(Fixture::AheadBehind);
    let tree = harness.git(&["rev-parse", "HEAD^{tree}"]);
    assert!(tree.status.success());
    let tree = String::from_utf8(tree.stdout).unwrap();
    let tree = tree.trim();
    git_ok(&harness, &["update-ref", "refs/remotes/origin/main", tree]);
    fs::write(
        harness.repo.path().join("bad-parent"),
        format!(
            "tree {tree}\nparent {tree}\nauthor t <t@t> 1 +0000\ncommitter t <t@t> 1 +0000\n\nx\n"
        ),
    )
    .unwrap();
    let git = harness.git(&[
        "hash-object",
        "-t",
        "commit",
        "-w",
        "--literally",
        "bad-parent",
    ]);
    assert!(git.status.success(), "{git:?}");
    fs::write(harness.repo.path().join(".git/refs/heads/main"), git.stdout).unwrap();
    compare_stdio(
        &harness,
        &[(&["for-each-ref", "--format", TRACK], Some(Fallback))],
    );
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

#[test]
fn malformed_commit_links_fall_back_before_any_rows() {
    let harness = Harness::new(Fixture::Clean);
    git_ok(&harness, &["tag", "blob", "HEAD:tracked.txt"]);
    let id = |revision| {
        let git = harness.git(&["rev-parse", revision]);
        assert!(git.status.success(), "{git:?}");
        String::from_utf8(git.stdout).unwrap().trim().to_owned()
    };
    let (tree, blob, commit) = (id("HEAD^{tree}"), id("HEAD:tracked.txt"), id("HEAD"));
    let missing = "1111111111111111111111111111111111111111";
    let path = harness.repo.path().join("bad-commit");
    let bad_ref = harness.repo.path().join(".git/refs/heads/z-broken");
    let args = ["for-each-ref", "--format", OBJECTS];
    for (tree, parent) in [
        (tree.as_str(), tree.as_str()),
        (&blob, &commit),
        (&commit, &commit),
        (missing, &commit),
        // The empty tree, which git knows without an object.
        ("4b825dc642cb6eb9a060e54bf8d69288fbee4904", &commit),
        (&tree, missing),
    ] {
        fs::write(
            &path,
            format!("tree {tree}\nparent {parent}\nauthor t <t@t> 0 +0000\ncommitter t <t@t> 0 +0000\n\nx\n"),
        ).unwrap();
        let git = harness.git(&[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--literally",
            "bad-commit",
        ]);
        assert!(git.status.success(), "{git:?}");
        fs::write(&bad_ref, git.stdout).unwrap();
        compare_stdio(&harness, &[(&args, Some(Fallback))]);
    }
}

#[test]
fn object_format_uses_common_packed_checks_but_not_tracking_config() {
    let args = ["for-each-ref", "--format", OBJECTS];
    let clean = Harness::new(Fixture::PackedRefs);
    git_ok(&clean, &["config", "remote.origin.gh-resolved", "base"]);
    git_ok(
        &clean,
        &[
            "config",
            "remote.origin.push",
            "refs/heads/*:refs/heads/main",
        ],
    );
    compare_stdio(&clean, &[(&args, Some(Native))]);

    let broken = Harness::new(Fixture::PackedRefsCrlf);
    compare_stdio(&broken, &[(&args, Some(Fallback))]);
}

#[path = "ref_casing.rs"]
mod ref_casing;

#[path = "ref_names.rs"]
mod ref_names;

#[path = "ref_upstream.rs"]
mod ref_upstream;

#[test]
fn generated_tracking_dags_match_git_or_fall_back() {
    use std::io::Write as _;

    let harness = Harness::new(Fixture::AheadBehind);
    for (key, value) in [
        ("branch.main.remote", "."),
        ("branch.main.merge", "refs/heads/base"),
    ] {
        git_ok(&harness, &["config", key, value]);
    }
    for seed in 1..=6_u32 {
        let mut rng = seed;
        let mut next = |bound| {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (rng >> 8) % bound
        };
        let mut import = harness
            .command("git")
            .args(["fast-import", "--quiet"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = import.stdin.take().unwrap();
        for id in 1..=64 {
            // The last graph hides a newer shared ancestor beyond Git's
            // date cutoff. The set difference is 1/1, but Git can say 2/1.
            let date = match (seed, id) {
                (6, 1) => 500,
                (6, 63) => 800,
                (6, 64) => 700,
                (6, _) => id + 10,
                (1..=2, _) => id / 3 + 1,
                _ => 1 + next(64),
            };
            writeln!(
                input,
                "commit refs/heads/gen/{seed}/{id}\nmark :{id}\ncommitter t <t@t> {date} +0000\ndata 0"
            )
            .unwrap();
            if seed == 6 && id > 1 {
                writeln!(input, "from :{}", (id - 1).min(62)).unwrap();
                if id == 63 {
                    writeln!(input, "merge :1").unwrap();
                }
            } else if id > 2 && next(5) != 0 {
                let parent = 1 + next(id - 1);
                writeln!(input, "from :{parent}").unwrap();
                let merge = 1 + next(id - 1);
                if merge != parent && next(2) == 0 {
                    writeln!(input, "merge :{merge}").unwrap();
                }
            }
            writeln!(input).unwrap();
        }
        drop(input);
        assert!(import.wait().unwrap().success());

        for graph in ["false", "true"] {
            git_ok(&harness, &["config", "core.commitGraph", graph]);
            if graph == "true" {
                git_ok(&harness, &["commit-graph", "write", "--reachable"]);
            }
            for (ours, theirs) in [(64, 63), (63, 64), (60, 44), (63, 1), (2, 2)] {
                harness
                    .case
                    .replace(format!("{seed} {graph} {ours} {theirs}"));
                for (name, id) in [("main", ours), ("base", theirs)] {
                    git_ok(
                        &harness,
                        &[
                            "update-ref",
                            &format!("refs/heads/{name}"),
                            &format!("refs/heads/gen/{seed}/{id}"),
                        ],
                    );
                }
                git_ok(&harness, &["read-tree", "--reset", "-u", "HEAD"]);
                let expected = if seed == 6 && ours >= 63 && theirs >= 63 {
                    Some(Fallback)
                } else {
                    (seed <= 2 || ours == theirs).then_some(Native)
                };
                compare_stdio(
                    &harness,
                    &[
                        (&["status", "--porcelain=v2", "-b"], expected),
                        (
                            &["for-each-ref", "--format", TRACK, "refs/heads/main"],
                            expected,
                        ),
                    ],
                );
            }
        }
    }
}
