//! Histories longer than what a range and `--is-ancestor` read of them.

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
        std::fs::write(h.cwd.join("raw"), raw).unwrap();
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
