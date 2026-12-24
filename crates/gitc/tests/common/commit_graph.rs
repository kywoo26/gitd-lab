//! Diagnostics emitted while Git opens commit-graphs, compared through the
//! ordinary client and the daemon. The object records are outside this gate.

use std::fs;

use testkit::Fixture;

use super::common::{Expect, Harness};

fn git(harness: &Harness, args: &[&str]) {
    let output = harness.git(args);
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

fn check(harness: &Harness, expected: Expect) {
    for (form, argv) in gitd_proto::form::examples() {
        let route = match form {
            // `^{tree}` parses the commit.
            gitd_proto::form::Form::CatFile(gitd_proto::form::CatFile::Tree(_))
            | gitd_proto::form::Form::Log(_)
            | gitd_proto::form::Form::MergeBase(_)
            | gitd_proto::form::Form::RevList(_)
            | gitd_proto::form::Form::ForEachRef(_)
            | gitd_proto::form::Form::Status(_)
            | gitd_proto::form::Form::Show(_)
            | gitd_proto::form::Form::DiffNames(_)
            | gitd_proto::form::Form::LsTree(_) => expected,
            // `cat-file -s` and `ls-files` read one object by name and the
            // index, and do not open it.
            gitd_proto::form::Form::RevParseRev(_)
            | gitd_proto::form::Form::RevParse(_)
            | gitd_proto::form::Form::SymbolicRef
            | gitd_proto::form::Form::ConfigGet(_)
            | gitd_proto::form::Form::CatFile(_)
            | gitd_proto::form::Form::LsFilesStage(_)
            | gitd_proto::form::Form::LsFilesOthers(_)
            | gitd_proto::form::Form::DiffNameStatus => Expect::Native,
            gitd_proto::form::Form::SubmoduleStatus => continue,
        };
        harness.assert(argv, route);
    }
}

fn info(harness: &Harness) -> std::path::PathBuf {
    harness.repo.path().join(".git/objects/info")
}

#[test]
fn malformed_commit_graph_files_leave_diagnostics_to_git() {
    let mut harness = Harness::new(Fixture::AheadBehind);
    git(
        &harness,
        &["commit-graph", "write", "--reachable", "--changed-paths"],
    );
    check(&harness, Expect::Native);

    let graph = info(&harness).join("commit-graph");
    let original = fs::read(&graph).unwrap();
    // Move the read-only file written by Git before creating the variants.
    fs::rename(&graph, info(&harness).join("saved-graph")).unwrap();
    let patched = |offset, bad: &[u8]| {
        let mut bytes = original.clone();
        bytes[offset..offset + bad.len()].copy_from_slice(bad);
        bytes
    };
    let toc = &original[8..8 + usize::from(original[6]) * 12];
    let entry = |chunk: &[u8; 4]| {
        let (position, record) = toc
            .as_chunks::<12>()
            .0
            .iter()
            .enumerate()
            .find(|(_, record)| &record[..4] == chunk)
            .unwrap();
        (
            8 + position * 12,
            u64::from_be_bytes(record[4..].try_into().unwrap()),
        )
    };
    let (_, fanout) = entry(b"OIDF");
    let fanout = usize::try_from(fanout).unwrap();
    let (bloom_entry, bloom_data) = entry(b"BDAT");
    for (name, bytes) in [
        ("empty", Vec::new()),
        ("tiny", original[..4].to_vec()),
        ("signature", patched(0, b"XXXX")),
        ("version", patched(4, &[2])),
        ("hash version", patched(5, &[2])),
        ("too many chunks", patched(6, &[u8::MAX])),
        ("too few chunks", patched(6, &[1])),
        ("missing required chunk", patched(8, b"NONE")),
        ("early end of chunk table", patched(8, &[0; 4])),
        (
            "short Bloom index",
            patched(bloom_entry + 4, &(bloom_data - 4).to_be_bytes()),
        ),
        ("bad fanout", patched(fanout, &u32::MAX.to_be_bytes())),
        ("truncated", original[..original.len() / 2].to_vec()),
    ] {
        harness.name = format!("commit-graph {name}");
        fs::write(&graph, bytes).unwrap();
        check(&harness, Expect::Fallback);
    }
    harness.name = "a directory at the commit-graph path".into();
    fs::remove_file(&graph).unwrap();
    fs::create_dir(&graph).unwrap();
    check(&harness, Expect::Fallback);
    fs::remove_dir(&graph).unwrap();
    fs::write(&graph, b"corrupt").unwrap();
    harness.name = "disabled corrupt graph".into();
    git(&harness, &["config", "core.commitGraph", "false"]);
    check(&harness, Expect::Native);

    harness.name = "bad checksum".into();
    // Git does not verify the standalone graph checksum when it loads it.
    git(&harness, &["config", "core.commitGraph", "true"]);
    fs::write(
        &graph,
        patched(original.len() - 1, &[original[original.len() - 1] ^ 1]),
    )
    .unwrap();
    check(&harness, Expect::Native);
}

#[test]
fn split_commit_graphs_validate_the_chain_before_parsing_commits() {
    let mut harness = Harness::new(Fixture::AheadBehind);
    let write = ["commit-graph", "write", "--split=no-merge", "--reachable"];
    git(&harness, &write);
    git(
        &harness,
        &["commit", "-qm", "second layer", "--allow-empty"],
    );
    git(&harness, &write);
    check(&harness, Expect::Native);

    let layers = info(&harness).join("commit-graphs");
    let chain = layers.join("commit-graph-chain");
    let original = fs::read_to_string(&chain).unwrap();
    let ids: Vec<_> = original.lines().collect();
    assert_eq!(ids.len(), 2);
    let base = layers.join(format!("graph-{}.graph", ids[0]));
    let saved = info(&harness).join("saved-layer");
    fs::rename(&base, &saved).unwrap();
    harness.name = "missing commit-graph layer".into();
    check(&harness, Expect::Fallback);
    fs::rename(saved, base).unwrap();

    fs::rename(&chain, info(&harness).join("saved-chain")).unwrap();
    for (name, malformed) in [
        ("short chain", "12\n".to_owned()),
        ("bad chain hash", format!("not-a-hash\n{}\n", ids[1])),
    ] {
        harness.name = name.to_owned();
        fs::write(&chain, malformed).unwrap();
        check(&harness, Expect::Fallback);
    }
    fs::write(&chain, "").unwrap();
    harness.name = "empty chain".into();
    check(&harness, Expect::Native);
}
