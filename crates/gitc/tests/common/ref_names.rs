use super::{Fallback, Fixture, Harness, Native, compare_stdio, git_ok};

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
    for detached in [false, true] {
        if detached {
            git_ok(&harness, &["checkout", "--detach", "-q"]);
        }
        for strict in ["true", "false"] {
            git_ok(&harness, &["config", "core.warnAmbiguousRefs", strict]);
            let mut formats = Vec::new();
            for a in pieces {
                for b in pieces {
                    formats.push(format!("--format={a}{b}%00{a}"));
                }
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
            compare_stdio(&harness, &cases);
        }
    }
    harness.assert(&["for-each-ref", "--format=%(HEAD)%00%(absent)"], Fallback);
    git_ok(
        &harness,
        &["symbolic-ref", "refs/heads/dangling", "refs/heads/gone"],
    );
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
