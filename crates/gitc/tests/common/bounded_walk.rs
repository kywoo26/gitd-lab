//! Histories longer than what a range and `--is-ancestor` read of them.

use std::fs;
use std::path::Path;

use sha1::{Digest as _, Sha1};
use testkit::Fixture;

use super::common::{Expect, Expect::Fallback, Expect::Native, Harness};

fn git(h: &Harness, args: &[&str]) -> String {
    let out = h.git(args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn pair(h: &Harness, left: &str, right: &str, expect: Expect) {
    let range = format!("{left}..{right}");
    h.assert(&["merge-base", "--is-ancestor", left, right], expect);
    h.assert(&["rev-list", "--count", &range], expect);
    h.assert(&["rev-list", "--parents", &range, "--"], expect);
    let log = ["log", "--reverse", "--format=%H%x00%P", &range, "--"];
    h.assert(&log, expect);
}

/// `len` commits, `step` seconds apart, each on the one before.
fn line(len: u32, step: u32) -> Vec<(u32, Vec<usize>)> {
    let line = (0..len).zip(0..);
    line.map(|(i, parent)| (step * i, vec![parent])).collect()
}

#[test]
fn what_git_does_not_read_does_not_matter() {
    let h = Harness::new(Fixture::Clean);
    let revs = ["HEAD", "HEAD^{tree}", "HEAD:tracked.txt"];
    let [head, tree, blob] = revs.map(|rev| git(&h, &["rev-parse", rev]));
    let missing = "1".repeat(40);
    for (name, parent, date) in [
        ("newer than the next", &head, "1800000000"),
        ("a tree for a parent", &tree, "1600000000"),
        ("a blob for a parent", &blob, "1600000000"),
        ("no such parent", &missing, "1600000000"),
        ("no date", &head, "never"),
    ] {
        h.case.replace(name.into());
        let who = format!("A <a@example.com> {date} +0000");
        let raw = format!("tree {tree}\nparent {parent}\nauthor {who}\ncommitter {who}\n\nodd\n");
        fs::write(h.cwd.join("raw"), raw).unwrap();
        let write = ["hash-object", "-t", "commit", "-w", "--literally", "raw"];
        let ids = h.repo.import(&git(&h, &write), &line(40, 60)).unwrap();
        pair(&h, &ids[30], &ids[40], Native);
        pair(&h, &ids[40], &ids[30], Native);
        pair(&h, &ids[1], &ids[4], Fallback);
    }
}

#[test]
fn shapes_with_and_without_a_commit_graph() {
    let h = Harness::new(Fixture::Clean);
    let import = |commits: &[_]| {
        h.repo
            .import(&git(&h, &["rev-parse", "HEAD"]), commits)
            .unwrap()
    };
    // Two branches from 30 that merge each other twice.
    let mut crossed = line(30, 60);
    for (i, parents) in (0..).zip([
        &[30][..],
        &[30],
        &[31, 32],
        &[32, 31],
        &[33, 34],
        &[34, 33],
        &[35],
        &[36],
    ]) {
        crossed.push((1800 + i / 2, parents.to_vec()));
    }
    let crossed = import(&crossed);
    let same_date = import(&line(60, 0));
    // 2 on the root 1, and beside it 30 more commits, all of one date. For
    // `32..2` git has to come down these 30 to see that 1 is excluded.
    let mut beside = line(32, 0);
    beside[0].1.clear();
    beside[2].1 = vec![1];
    let beside = import(&beside);
    let mut unrelated = line(30, 60);
    unrelated[0].1.clear();
    let unrelated = import(&unrelated);
    // A root newer than what follows. For `30..1` git stops before it comes
    // down to the root, and counts it, although 30 reaches it.
    let mut late = line(30, 60);
    late[0] = (9000, Vec::new());
    let late = import(&late);
    let root = format!("{}..{}", late[30], late[1]);
    assert_eq!(git(&h, &["rev-list", "--count", &root]), "1");
    for graph in ["none", "part", "full"] {
        h.case.replace(format!("commit-graph: {graph}"));
        if graph != "none" {
            for (ids, part) in [
                (&crossed, 31),
                (&same_date, 55),
                (&unrelated, 10),
                (&late, 20),
            ] {
                let tip = &ids[if graph == "part" { part } else { ids.len() - 1 }];
                git(&h, &["update-ref", "refs/heads/import", tip]);
                git(&h, &["commit-graph", "write", "--reachable", "--append"]);
            }
        }
        for (ids, left, right) in [
            (&crossed, 37, 38),
            (&crossed, 31, 36),
            (&crossed, 36, 32),
            (&crossed, 20, 38),
            (&same_date, 50, 60),
            (&same_date, 60, 50),
            (&beside, 32, 2),
            (&beside, 2, 32),
            (&late, 25, 30),
        ] {
            pair(&h, &ids[left], &ids[right], Native);
        }
        pair(&h, &unrelated[20], &crossed[38], Native);
        pair(&h, &crossed[38], &unrelated[30], Native);
        pair(&h, &late[1], &late[5], Fallback);
        h.assert(&["rev-list", "--count", &root], Native);
    }
}

/// Takes the generation numbers out of the newest layer of a commit-graph,
/// which is how git wrote all of them before it had such numbers.
fn drop_generations(dir: &Path) {
    let chain = dir.join("commit-graph-chain");
    let names = fs::read_to_string(&chain).unwrap();
    let name = names.lines().last().unwrap();
    let mut graph = fs::read(dir.join(format!("graph-{name}.graph"))).unwrap();
    let chunks = graph[8..].as_chunks::<12>().0;
    let data = chunks.iter().position(|chunk| chunk.starts_with(b"CDAT"));
    let [start, end] = [0, 1].map(|next| {
        let offset = chunks[data.unwrap() + next][4..].try_into().unwrap();
        usize::try_from(u64::from_be_bytes(offset)).unwrap()
    });
    for commit in graph[start..end].as_chunks_mut::<36>().0 {
        commit[28..31].fill(0);
        commit[31] &= 3;
    }
    let trailer = graph.len() - 20;
    let sum = Sha1::digest(&graph[..trailer]);
    graph[trailer..].copy_from_slice(&sum);
    let new = String::from_iter(sum.iter().map(|byte| format!("{byte:02x}")));
    fs::write(dir.join(format!("graph-{new}.graph")), graph).unwrap();
    // Git leaves the file read-only.
    fs::rename(&chain, dir.join(name)).unwrap();
    fs::write(&chain, names.replace(name, &new)).unwrap();
}

/// Git looks at the newest layer to choose its walk, and takes a commit
/// without a number for one outside of the graph.
#[test]
fn layers_with_and_without_generation_numbers() {
    for (lower, upper, near, deep) in [
        (true, true, Native, Native),
        (false, true, Native, Fallback),
        (true, false, Fallback, Fallback),
        (false, false, Native, Native),
    ] {
        let h = Harness::new(Fixture::Clean);
        let dir = h.cwd.join(".git/objects/info/commit-graphs");
        let [ordered, late] = [0, 9000].map(|root| {
            let mut commits = line(30, 60);
            commits[0] = (root, Vec::new());
            h.repo.import("", &commits).unwrap()
        });
        for (top, numbered) in [(28, lower), (30, upper)] {
            git(&h, &["update-ref", "refs/heads/ordered", &ordered[top]]);
            git(&h, &["update-ref", "refs/heads/import", &late[top]]);
            let write = ["commit-graph", "write", "--reachable", "--split=no-merge"];
            let version = ["-c", "commitGraph.generationVersion=1"];
            git(&h, &[&version[..], &write].concat());
            if !numbered {
                drop_generations(&dir);
            }
        }
        git(&h, &["commit-graph", "verify"]);
        for (name, ids, down) in [("ordered", &ordered, near), ("late", &late, deep)] {
            h.case.replace(format!("{name}, {lower} below {upper}"));
            for (left, right, expect) in [
                (28, 30, near),
                (4, 30, near),
                (29, 30, near),
                (30, 28, down),
                (30, 30, Native),
            ] {
                let call = ["merge-base", "--is-ancestor", &ids[left], &ids[right]];
                h.assert(&call, expect);
                // From below a number git goes no further than the tip's.
                let wrong = !lower && upper && left < 29;
                let answer = i32::from(wrong || left > right);
                assert_eq!(h.git(&call).status.code(), Some(answer), "{call:?}");
            }
            let range = format!("{}..{}", ids[28], ids[30]);
            h.assert(&["rev-list", "--count", &range], Native);
        }
    }
}
