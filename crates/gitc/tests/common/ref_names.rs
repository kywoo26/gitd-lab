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
            git_ok(&harness, &["config", "core.warnAmbiguousRefs", strict]);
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

#[test]
fn branch_conditional_config_controls_both_short_atoms() {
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
    git_ok(
        &harness,
        &[
            "config",
            "--file",
            ".git/strict.cfg",
            "core.warnAmbiguousRefs",
            "true",
        ],
    );

    for condition in ["main", "alias"] {
        let key = format!("includeIf.onbranch:{condition}.path");
        git_ok(&harness, &["config", &key, "strict.cfg"]);
        for (target, route) in [("refs/heads/main", Native), ("refs/heads/alias", Fallback)] {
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
        git_ok(&harness, &["config", "--unset", &key]);
    }
}
