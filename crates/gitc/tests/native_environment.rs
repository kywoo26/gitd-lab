//! The daemon sees the original caller environment and ignores only the
//! SSH and credential-prompt knobs for a supported local read.

mod common;

use common::{Expect, Harness};
use gitd_proto::form;
use testkit::{Fixture, assert_git_eq};

const HEAD: &[&str] = &["rev-parse", "HEAD"];
const CONNECTION: &[(&str, &str)] = &[
    ("GIT_ASKPASS", "missing-askpass"),
    ("GIT_TERMINAL_PROMPT", "invalid-boolean"),
    ("GIT_SSH", "missing-ssh"),
    ("GIT_SSH_COMMAND", "missing-ssh -o BatchMode=yes"),
    ("GIT_SSH_VARIANT", "invalid-variant"),
];

#[test]
fn transport_environment_can_differ_for_every_local_form() {
    // Exclude index refresh from the fixture and identify the request and
    // daemon environments independently: neither, caller, daemon, or both.
    for daemon_has_vars in [false, true] {
        let mut h = Harness::new(Fixture::Clean);
        h.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        let mut examples: Vec<&[&str]> =
            form::examples().into_iter().map(|(_, args)| args).collect();
        examples.extend([
            &["config", "--get", "core.askPass"][..],
            &["config", "--get", "core.sshCommand"],
        ]);
        let oracle: Vec<_> = examples.iter().map(|args| h.git(args)).collect();
        if daemon_has_vars {
            h.env.extend(
                CONNECTION
                    .iter()
                    .map(|&(name, value)| (name.into(), value.into())),
            );
        }
        drop(h.connect());
        for caller_has_vars in [false, true] {
            h.env.truncate(1);
            if caller_has_vars {
                h.env.extend(CONNECTION.iter().map(|&(name, value)| {
                    (
                        name.into(),
                        if daemon_has_vars {
                            String::new()
                        } else {
                            value.into()
                        },
                    )
                }));
            }
            h.name = format!("daemon vars {daemon_has_vars}, caller vars {caller_has_vars}");
            for (args, expected) in examples.iter().zip(&oracle) {
                let git = h.git(args);
                assert_git_eq(
                    ("git", daemon_has_vars, caller_has_vars),
                    "connection environment vs unset",
                    args,
                    expected,
                    &git,
                );
                h.assert_route(args, Expect::Native, Some(git));
            }
        }
    }
}

#[test]
fn observable_or_unknown_environment_and_unsupported_argv_fall_back() {
    let mut h = Harness::new(Fixture::Clean);
    h.env.push(("TZ".into(), "UTC".into()));
    drop(h.connect());
    let trace = h.repo.path().join(".git/trace");
    let cases: &[(&str, &str, &[&str])] = &[
        ("GIT_TRACE", trace.to_str().unwrap(), HEAD),
        ("GIT_TRACE2_EVENT", trace.to_str().unwrap(), HEAD),
        (
            "GIT_CONFIG_COUNT",
            "bogus",
            &["config", "--get", "core.bare"],
        ),
        ("GIT_OPTIONAL_LOCKS", "bogus", &["status", "--porcelain=v2"]),
        ("GIT_DIR", "missing-dir", HEAD),
        ("GIT_SSH_UNKNOWN", "", HEAD),
        ("TZ", "UTC0", HEAD),
        (
            "GIT_SSH",
            "missing-ssh",
            &["rev-parse", "--verify", "missing"],
        ),
    ];
    for &(name, value, args) in cases {
        h.env = vec![
            ("TZ".into(), "UTC".into()),
            ("GIT_ASKPASS".into(), "missing-askpass".into()),
        ];
        h.env.push((name.into(), value.into()));
        h.assert(args, Expect::Fallback);
        if name.starts_with("GIT_TRACE") {
            assert!(std::fs::metadata(&trace).unwrap().len() > 0, "{name}");
            std::fs::remove_file(&trace).unwrap();
        }
    }
}

#[test]
fn a_promisor_remote_keeps_object_reads_with_git() {
    for (name, value) in [("promisor", "true"), ("partialCloneFilter", "blob:none")] {
        let mut h = Harness::new(Fixture::Clean);
        drop(h.connect());
        h.env.push(("GIT_SSH_COMMAND".into(), "missing-ssh".into()));
        let key = format!("remote.origin.{name}");
        h.name.clone_from(&key);
        let output = h.git(&["config", &key, value]);
        assert!(output.status.success(), "{output:?}");
        h.assert(&["cat-file", "-s", "HEAD:tracked.txt"], Expect::Fallback);
        h.assert(&["config", "--get", &key], Expect::Native);
    }
}

#[test]
fn mixed_subsection_syntax_falls_back_before_using_the_repository() {
    let mut h = Harness::new(Fixture::Clean);
    drop(h.connect());
    h.env
        .push(("GIT_SSH_COMMAND".into(), "caller-marker".into()));
    let path = h.repo.path();
    let config = path.join(".git/config");
    let base = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        format!("{base}\n[remote.origin \"sub\"]\n\tpromisor = true\n"),
    )
    .unwrap();
    let get = &["config", "--get", "remote.origin.sub.promisor"];
    let git = h.git(get);
    assert_eq!(git.stdout, b"true\n");
    h.assert_route(get, Expect::Fallback, Some(git));
    h.assert(&["cat-file", "-s", "HEAD:tracked.txt"], Expect::Fallback);
    h.assert(&["rev-parse", "--show-toplevel", "HEAD"], Expect::Fallback);
    h.assert(
        &["for-each-ref", "--format=%(refname:short)"],
        Expect::Fallback,
    );

    std::fs::write(
        &config,
        format!("{base}\n[diff.custom \"sub\"]\n\ttextconv = sh .git/convert\n"),
    )
    .unwrap();
    std::fs::write(path.join(".gitattributes"), "tracked.txt diff=custom.sub\n").unwrap();
    std::fs::write(
        path.join(".git/convert"),
        "printf '%s\\n' \"$GIT_SSH_COMMAND\"\n",
    )
    .unwrap();
    let show = &["show", "--textconv", "HEAD:tracked.txt"];
    let git = h.git(show);
    assert!(git.stdout.starts_with(b"caller-marker"), "{git:?}");
    h.assert_route(show, Expect::Fallback, Some(git));
}
