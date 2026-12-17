//! Compare combinations of commits and argument fragments through gitc and gitd.

#![expect(clippy::string_slice, reason = "Fixture object IDs are ASCII hex")]
#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
use std::fs;

use testkit::Fixture;

use super::common::{Expect, Expect::Fallback, Expect::Native, Harness};

const ANCESTOR: [&str; 2] = ["merge-base", "--is-ancestor"];

fn setup(harness: &Harness, args: &[&str]) -> String {
    let result = harness.git(args);
    assert!(result.status.success(), "{args:?}: {result:?}");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn loose_object(harness: &Harness, rev: &str) -> std::path::PathBuf {
    let id = setup(harness, &["rev-parse", rev]);
    harness
        .cwd
        .join(".git/objects")
        .join(&id[..2])
        .join(&id[2..])
}

fn pair(harness: &Harness, left: &str, right: &str, expect: Expect) {
    let range = format!("{left}..{right}");
    harness.assert(&[ANCESTOR[0], ANCESTOR[1], left, right], expect);
    harness.assert(&["rev-list", "--count", &range], expect);
    harness.assert(&["rev-list", &range, "--count"], expect);
}

#[test]
fn supported_history_is_native_in_both_directions() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    pair(&harness, "base", "HEAD", Native);
    pair(&harness, "HEAD", "base", Native);
}

fn generated(harness: &Harness, names: &[&str]) {
    let mut seed = 0x5837_b93c_u32;
    let mut pick = |len| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % len
    };
    let prefixes = ["--no-pager", "--no-optional-locks"];
    let extras = ["--reverse", "--parents", "--left-right"];
    for _ in 0..64 {
        let mut args: Vec<_> = (0..pick(7)).map(|_| prefixes[pick(2)]).collect();
        let [left, right] = [names[pick(names.len())], names[pick(names.len())]];
        let range = format!("{left}..{right}");
        let list = pick(2) == 0;
        let (command, flag, mut operands) = if list {
            ("rev-list", "--count", vec![range.as_str()])
        } else {
            (ANCESTOR[0], ANCESTOR[1], vec![left, right])
        };
        for _ in 0..=pick(4) {
            operands.insert(pick(operands.len() + 1), flag);
        }
        args.push(command);
        args.extend(operands);
        let expect = if pick(3) == 0 {
            args.push(if list { extras[pick(3)] } else { right });
            Fallback
        } else {
            Native
        };
        harness.assert(&args, expect);
    }
}

#[test]
fn both_directions_across_branches_merges_and_shallow_boundaries() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["update-ref", "refs/heads/topic", "HEAD^^^"]);
    setup(
        &harness,
        &["update-ref", "refs/remotes/origin/topic", "HEAD^^^2"],
    );
    let root = setup(&harness, &["rev-parse", "HEAD~5"]);
    let names = ["HEAD", "main", "topic", "origin/topic", root.as_str()];
    generated(&harness, &names);
    for graph in [false, true] {
        harness.case.replace(format!("graph {graph}"));
        if graph {
            setup(&harness, &["commit-graph", "write", "--reachable"]);
        }
        for left in names {
            for right in names {
                pair(&harness, left, right, Native);
            }
        }
    }

    let boundary = setup(&harness, &["rev-parse", "HEAD^^^"]);
    fs::write(harness.cwd.join(".git/shallow"), format!("{boundary}\n")).unwrap();
    harness.case.replace(format!("shallow {boundary}"));
    pair(&harness, "HEAD", "topic", Fallback);
    pair(&harness, "topic", "HEAD", Fallback);
    pair(&harness, "HEAD", "HEAD", Fallback);
}

#[test]
fn unsupported_and_ambiguous_fragments_are_left_to_git() {
    let harness = Harness::new(Fixture::Merges);
    let full = setup(&harness, &["rev-parse", "HEAD"]);
    setup(&harness, &["tag", "-a", "-m", "tag", "annotated", "HEAD"]);
    for unsupported in [
        "",
        "missing",
        "HEAD~1",
        "HEAD^{commit}",
        &full[..12],
        "annotated",
    ] {
        pair(&harness, "HEAD", unsupported, Fallback);
        pair(&harness, unsupported, "HEAD", Fallback);
    }
    for extra in ["--parents", "--reverse", "--left-right", "--max-count=1"] {
        harness.assert(&["rev-list", "--count", extra, "HEAD..HEAD"], Fallback);
    }
    for args in [
        &["rev-list", "--count", "HEAD...HEAD"][..],
        &["rev-list", "--count", "HEAD..HEAD", "--", "tracked.txt"],
        &["merge-base", "--is-ancestor", "--all", "HEAD", "HEAD"],
        &["merge-base", "--is-ancestor", "HEAD", "HEAD", "HEAD"],
    ] {
        harness.assert(args, Fallback);
    }
    setup(&harness, &["update-ref", "refs/tags/main", "HEAD"]);
    pair(&harness, "main", "HEAD", Fallback);
    pair(&harness, "HEAD", "main", Fallback);
    fs::write(harness.cwd.join("HEAD..HEAD"), "").unwrap();
    harness.assert(&["rev-list", "--count", "HEAD..HEAD"], Fallback);
}

#[test]
fn replaced_or_missing_parents_fall_back() {
    pair(&Harness::new(Fixture::Replaced), "main", "HEAD", Fallback);
    let harness = Harness::new(Fixture::Merges);
    let parent = setup(&harness, &["rev-parse", "HEAD^"]);
    fs::remove_file(
        harness
            .cwd
            .join(".git/objects")
            .join(&parent[..2])
            .join(&parent[2..]),
    )
    .unwrap();
    pair(&harness, "HEAD", "HEAD", Fallback);
}

#[test]
fn clock_skew_in_excluded_history_forces_fallback() {
    let harness = Harness::new(Fixture::Clean);
    let mut parent = setup(&harness, &["rev-parse", "HEAD"]);
    for offset in 0..8 {
        let commit = harness
            .command("git")
            .env(
                "GIT_COMMITTER_DATE",
                format!("{} +0000", 946_684_700 + offset),
            )
            .args(["commit-tree", "HEAD^{tree}", "-p", &parent, "-m", "skew"])
            .output()
            .unwrap();
        assert!(commit.status.success(), "{commit:?}");
        parent = String::from_utf8(commit.stdout).unwrap().trim().into();
    }
    setup(&harness, &["update-ref", "refs/heads/skew", &parent]);
    harness.assert(&["rev-list", "--count", "skew..HEAD"], Fallback);
    harness.assert(&["rev-list", "--parents", "skew..HEAD"], Fallback);
    harness.assert(
        &["log", "HEAD..skew", "--reverse", "--format=%P", "--"],
        Fallback,
    );
}

#[test]
fn review_worktree_ref_shadows_a_branch() {
    let harness = Harness::new(Fixture::Merges);
    let name = "main-worktree/HEAD";
    setup(&harness, &["branch", name, "HEAD^"]);
    setup(&harness, &["branch", "base", "HEAD^"]);
    for warn in ["true", "false"] {
        harness.case.replace(warn.into());
        setup(&harness, &["config", "core.warnAmbiguousRefs", warn]);
        pair(&harness, name, "HEAD", Fallback);
        pair(&harness, name, "base", Fallback);
    }
}

#[test]
fn review_malformed_replace_ref_keeps_git_warning() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let refs = harness.cwd.join(".git/refs/replace");
    fs::create_dir(&refs).unwrap();
    let id = setup(&harness, &["rev-parse", "base"]);
    fs::write(refs.join("a..b"), format!("{id}\n")).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
}

#[cfg(unix)]
#[test]
fn review_symlink_replace_ref_changes_history() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let refs = harness.cwd.join(".git/refs/replace");
    fs::create_dir(&refs).unwrap();
    let id = setup(&harness, &["rev-parse", "HEAD"]);
    std::os::unix::fs::symlink("../heads/base", refs.join(id)).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
}

#[test]
fn review_commit_bytes_under_the_wrong_oid_are_left_to_git() {
    let harness = Harness::new(Fixture::Merges);
    setup(&harness, &["branch", "base", "HEAD^"]);
    let tip = loose_object(&harness, "HEAD");
    fs::remove_file(&tip).unwrap();
    fs::copy(loose_object(&harness, "base"), tip).unwrap();
    pair(&harness, "base", "HEAD", Fallback);
    pair(&harness, "HEAD", "base", Fallback);
}

#[test]
fn review_loose_commit_must_end_at_the_end_of_its_zlib_stream() {
    let harness = Harness::new(Fixture::Clean);
    setup(&harness, &["branch", "base", "HEAD"]);
    for message in ["middle", "tip"] {
        setup(&harness, &["commit", "--allow-empty", "-m", message]);
    }
    for rev in ["HEAD", "HEAD^"] {
        let path = loose_object(&harness, rev);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let with_garbage = [original.as_slice(), b"extra"].concat();
        for contents in [with_garbage.as_slice(), &original[..original.len() - 3]] {
            harness.case.replace(format!("{rev} {}", contents.len()));
            fs::write(&path, contents).unwrap();
            pair(&harness, "base", "HEAD", Fallback);
        }
        fs::write(path, original).unwrap();
    }
    harness.case.replace("restored".into());
    pair(&harness, "base", "HEAD", Native);
}

#[test]
fn generated_ordered_ranges_match_git() {
    let harness = Harness::new(Fixture::Clean);
    let mut seed = 0x125_b93c_u32;
    let mut pick = |len| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % len
    };
    let mut ids = vec![setup(&harness, &["rev-parse", "HEAD"])];
    let mut names = vec!["HEAD".to_owned()];
    for i in 1..=20 {
        let first = pick(ids.len());
        let second = pick(ids.len());
        let mut command = harness.command("git");
        command
            .env(
                "GIT_COMMITTER_DATE",
                format!("{} +0000", 1_700_000_000 + i / 4),
            )
            .args(["commit-tree", "HEAD^{tree}", "-p", &ids[first]]);
        if first != second {
            command.args(["-p", &ids[second]]);
        }
        let message = format!("generated commit {i}");
        let commit = command.args(["-m", &message]).output().unwrap();
        assert!(commit.status.success(), "{commit:?}");
        ids.push(String::from_utf8(commit.stdout).unwrap().trim().into());
        names.push(format!("node-{i}"));
        setup(&harness, &["branch", &names[i], &ids[i]]);
    }

    for packed in [false, true] {
        harness.case.replace(format!("packed {packed}"));
        if packed {
            setup(&harness, &["repack", "-ad"]);
            setup(&harness, &["commit-graph", "write", "--reachable"]);
        }
        for _ in 0..32 {
            let left = pick(names.len());
            let right = pick(names.len());
            for [a, b] in [[left, right], [right, left]] {
                let range = format!("{}..{}", names[a], ids[b]);
                let mut parents = vec!["rev-list", "--parents", &range];
                if pick(2) == 0 {
                    parents.swap(1, 2);
                    parents.push("--");
                }
                harness.assert(&parents, Native);

                let format = [
                    "--format=%H%x00%s",
                    "--pretty=format:%P%n%H",
                    "--format=tformat:%at:%ct%x00%B%D",
                ][pick(3)];
                let mut log = vec!["log", format];
                if pick(2) == 0 {
                    log.push("--reverse");
                }
                if pick(2) == 0 {
                    log.push("-z");
                }
                let counts = ["-0", "-n1", "--max-count=3"];
                if pick(2) == 0 {
                    log.insert(1 + pick(log.len()), counts[pick(counts.len())]);
                }
                log.insert(1 + pick(log.len()), &range);
                log.push("--");
                harness.assert(&log, Native);
                log.insert(
                    1,
                    ["--ancestry-path", "--topo-order", "--first-parent"][pick(3)],
                );
                harness.assert(&log, Fallback);
            }
        }
    }
}

#[test]
fn ordered_ranges_leave_unsafe_shapes_to_git() {
    let harness = Harness::new(Fixture::Merges);
    let log = |range| ["log", "--reverse", "--format=%H%x00%s", range, "--"];
    for range in ["..HEAD", "HEAD...main", "main..HEAD^", "missing..HEAD"] {
        harness.assert(&["rev-list", "--parents", range], Fallback);
        harness.assert(&log(range), Fallback);
    }
    fs::write(harness.cwd.join("main..HEAD"), "").unwrap();
    harness.assert(&["rev-list", "--parents", "main..HEAD"], Fallback);
    harness.assert(&["rev-list", "--parents", "main..HEAD", "--"], Native);
    harness.assert(&log("main..HEAD"), Native);
    let mut pathspec = log("main..HEAD").to_vec();
    pathspec.push("tracked.txt");
    harness.assert(&pathspec, Fallback);

    let boundary = setup(&harness, &["rev-parse", "HEAD^"]);
    fs::write(harness.cwd.join(".git/shallow"), format!("{boundary}\n")).unwrap();
    harness.assert(&["rev-list", "--parents", "main..HEAD", "--"], Fallback);
    harness.assert(&log("main..HEAD"), Fallback);
}

#[test]
fn ordered_ranges_fall_back_on_conflicting_commit_graph_records() {
    use sha1::{Digest as _, Sha1};

    let harness = Harness::new(Fixture::Clean);
    setup(&harness, &["branch", "base", "HEAD"]);
    for name in ["middle", "tip"] {
        setup(&harness, &["commit", "--allow-empty", "-m", name]);
    }
    setup(&harness, &["repack", "-ad"]);
    setup(&harness, &["commit-graph", "write", "--reachable"]);
    let calls: [&[&str]; 2] = [
        &["rev-list", "--parents", "base..HEAD", "--"],
        &[
            "log",
            "--reverse",
            "-n2",
            "--pretty=format:%s:%P",
            "base..HEAD",
            "--",
        ],
    ];
    for args in calls {
        harness.assert(args, Native);
    }

    let path = harness.cwd.join(".git/objects/info/commit-graph");
    let original = fs::read(&path).unwrap();
    fs::rename(&path, path.with_extension("original")).unwrap();
    let offset = |chunk: &[u8; 4]| {
        let table = &original[8..8 + 12 * usize::from(original[6])];
        let record = table
            .as_chunks::<12>()
            .0
            .iter()
            .find(|record| &record[..4] == chunk)
            .unwrap();
        usize::try_from(u64::from_be_bytes(record[4..].try_into().unwrap())).unwrap()
    };
    let middle = setup(&harness, &["rev-parse", "HEAD^"]);
    let middle: Vec<_> = middle
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|hex| u8::from_str_radix(std::str::from_utf8(hex).unwrap(), 16).unwrap())
        .collect();
    let pos = original[offset(b"OIDL")..offset(b"CDAT")]
        .as_chunks::<20>()
        .0
        .iter()
        .position(|oid| oid.as_slice() == middle)
        .unwrap();
    let entry = offset(b"CDAT") + 36 * pos;
    for (offset, bytes) in [
        (20, 0x7000_0000_u32.to_be_bytes()),
        (32, 0_u32.to_be_bytes()),
    ] {
        let mut graph = original.clone();
        harness.case.replace(offset.to_string());
        graph[entry + offset..entry + offset + 4].copy_from_slice(&bytes);
        let trailer = graph.len() - 20;
        let sum = Sha1::digest(&graph[..trailer]);
        graph[trailer..].copy_from_slice(&sum);
        fs::write(&path, graph).unwrap();
        for args in calls {
            harness.assert(args, Fallback);
        }
    }
}
