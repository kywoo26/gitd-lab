//! The calls the daemon answers in-process, against the real git.
//!
//! For every fixture and every argument line: `gitc`'s output is git's, and
//! the daemon's own answer is either the native one with git's exact bytes
//! or a fallback, as the table expects. To cover a case, add a line.

#![expect(clippy::unwrap_used, reason = "failed checks should panic in tests")]

#[path = "common/bounded_walk.rs"]
mod bounded_walk;
#[path = "common/commit_graph.rs"]
mod commit_graph;
mod common;
#[path = "common/explain.rs"]
mod explain;
#[path = "common/for_each_ref.rs"]
mod for_each_ref;
#[path = "common/log_replace.rs"]
mod log_replace;
#[path = "common/ref_collisions.rs"]
mod ref_collisions;
#[path = "common/revision_walk.rs"]
mod revision_walk;
mod submodule_status;

use std::io::{BufReader, Write as _};
use std::process::{Output, Stdio};

use common::{Expect, Harness, gitd};
use gitd_proto::client::{self, Outcome};
use gitd_proto::frame::Route;
use gitd_proto::request::Request;
use testkit::{Fixture, assert_git_eq};

use Expect::{Fallback, Native};

/// Argument lines, and whether they are `rev-parse HEAD`, a `log` form, or
/// not a form at all.
#[derive(Clone, Copy)]
enum Kind {
    RevParse,
    Log,
    Other,
}

const ARGS: &[(Kind, &[&str])] = &[
    (Kind::RevParse, &["rev-parse", "HEAD"]),
    (Kind::Log, &["log", "-n", "3", "--format=%H"]),
    (Kind::Log, &["log", "-n", "100", "--format=%H"]),
    (Kind::Log, &["log", "-n", "0", "--format=%H"]),
    (Kind::Log, &["log", "-n1", "--format=%H"]),
    (Kind::Log, &["log", "-2", "--format=%H"]),
    (Kind::Log, &["log", "--max-count=2", "--format=%H"]),
    (Kind::Log, &["log", "--max-count", "2", "--format=%H"]),
    (Kind::Log, &["log", "--format=%H", "-n", "4"]),
    (Kind::Log, &["log", "-n", "5", "--format=tformat:%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=tformat:%H"]),
    (Kind::Log, &["log", "-n", "5", "--format=format:%H"]),
    (Kind::Log, &["log", "-n", "5", "--pretty=format:%H"]),
    // Not forms. git also accepts these; the daemon hands them back.
    (Kind::Other, &["rev-parse", "--verify", "HEAD"]),
    (Kind::Other, &["log", "-n", "3", "--format=%h"]),
    (Kind::Other, &["log", "-n", "-1", "--format=%H"]),
    (Kind::Other, &["log", "-n", " 1", "--format=%H"]),
];

/// Every fixture, and what the daemon does with `rev-parse HEAD` and with
/// the `log` forms there.
const FIXTURES: &[(Fixture, Expect, Expect)] = &[
    (Fixture::Clean, Native, Native),
    (Fixture::Modified, Native, Native),
    (Fixture::Staged, Native, Native),
    (Fixture::Untracked, Native, Native),
    (Fixture::Deleted, Native, Native),
    (Fixture::Renamed, Native, Native),
    (Fixture::DetachedHead, Native, Native),
    (Fixture::AheadBehind, Native, Native),
    (Fixture::MergeConflict, Native, Native),
    (Fixture::SpecialPaths, Native, Native),
    (Fixture::SubmoduleClean, Native, Native),
    (Fixture::SubmoduleModified, Native, Native),
    (Fixture::SparseIndex, Native, Native),
    (Fixture::Merges, Native, Native),
    (Fixture::PackedRefs, Native, Native),
    (Fixture::PackedRefsCrlf, Fallback, Fallback),
    (Fixture::LinkedWorktree, Native, Native),
    (Fixture::Mailmap, Native, Native),
    (Fixture::Decorated, Native, Native),
    (Fixture::Latin1Message, Native, Native),
    (Fixture::EmptyMessage, Native, Native),
    // HEAD has no commit: git fails with a message.
    (Fixture::Unborn, Fallback, Fallback),
    // gix cannot read reftable.
    (Fixture::Reftable, Fallback, Fallback),
    // git warns on stderr that HEAD is ambiguous.
    (Fixture::AmbiguousHead, Fallback, Fallback),
    // HEAD is HEAD, but log sees a different history.
    (Fixture::Shallow, Native, Fallback),
    (Fixture::Replaced, Native, Fallback),
];

#[test]
fn forms_match_git_in_every_fixture() {
    for &(fixture, rev_parse, log) in FIXTURES {
        if let Some(reason) = fixture.skip_reason() {
            let mut stderr = std::io::stderr().lock();
            writeln!(stderr, "skipping {fixture:?}: {reason}").unwrap();
            continue;
        }
        let harness = Harness::new(fixture);
        for &(kind, args) in ARGS {
            let expect = match kind {
                Kind::RevParse => rev_parse,
                Kind::Log => log,
                Kind::Other => Fallback,
            };
            harness.assert(args, expect);
        }
    }
}

#[test]
fn mailmap_is_startup_configuration_in_git_2_44() {
    let harness = Harness::new(Fixture::Clean);
    let config = harness.repo.path().join(".git/config");
    let base = std::fs::read_to_string(&config).unwrap();
    for line in ["file", "blob", "file = ~gitd-unknown-user/x"] {
        harness.case.replace(line.into());
        std::fs::write(&config, format!("{base}\n[mailmap]\n\t{line}\n")).unwrap();
        for (form, args) in gitd_proto::form::examples() {
            // `git config --get` reads no `mailmap.*` (no `git_default_config`).
            let expected = if matches!(form, gitd_proto::form::Form::ConfigGet(_)) {
                Native
            } else {
                Fallback
            };
            harness.assert(args, expected);
        }
    }
}

/// `log` with templates, VS Code's first, at the counts it uses.
const TEMPLATE_ARGS: &[&[&str]] = &[
    &[
        "-c",
        "i18n.logOutputEncoding=UTF-8",
        "log",
        "-n",
        "20",
        "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
        "-z",
    ],
    &[
        "-c",
        "i18n.logOutputEncoding=UTF-8",
        "log",
        "-n",
        "200",
        "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
        "-z",
    ],
    &["log", "-n", "5", "--format=%aN <%aE>%n%D"],
    &["log", "-n", "5", "--format=format:%P %at %ct%n%B"],
];

/// The template forms wherever `log` is answered, except where git
/// re-encodes a message.
#[test]
fn log_templates_match_git_in_every_fixture() {
    for &(fixture, _, log) in FIXTURES {
        if fixture.skip_reason().is_some() {
            continue;
        }
        let harness = Harness::new(fixture);
        let expect = match fixture {
            Fixture::Latin1Message => Fallback,
            _ => log,
        };
        for args in TEMPLATE_ARGS {
            harness.assert(args, expect);
        }
    }
}

/// `config --get`: a value, an empty value, none (exit code 1), and keys
/// git rejects.
const CONFIG_ARGS: &[(Expect, &[&str])] = &[
    (Native, &["config", "--get", "core.bare"]),
    (Native, &["config", "--get", "Core.Bare"]),
    (Native, &["config", "--get", "commit.template"]),
    (Native, &["config", "--get", "user.name"]),
    (Native, &["config", "--get", "remote.origin.url"]),
    (Native, &["config", "--get", "submodule.module.url"]),
    (Native, &["config", "--get", "extensions.refStorage"]),
    (Fallback, &["config", "--get", "core"]),
    (Fallback, &["config", "--get", "core.1bare"]),
    (Fallback, &["config", "--get-all", "core.bare"]),
    (Fallback, &["config", "--get", "core.bare", "true"]),
    (Fallback, &["config", "--type=bool", "--get", "core.bare"]),
];

/// The configuration is read wherever the repository is one gix reads,
/// with or without a commit.
#[test]
fn config_get_matches_git_in_every_fixture() {
    for &(fixture, ..) in FIXTURES {
        if fixture.skip_reason().is_some() {
            continue;
        }
        let harness = Harness::new(fixture);
        for &(expect, args) in CONFIG_ARGS {
            let readable = !matches!(fixture, Fixture::Reftable | Fixture::PackedRefsCrlf);
            harness.assert(args, if readable { expect } else { Fallback });
        }
    }
}

/// The daemon reads the repository afresh for every request.
#[test]
fn a_commit_by_git_shows_at_once() {
    let harness = Harness::new(Fixture::Clean);
    let forms: [&[&str]; 2] = [&["rev-parse", "HEAD"], &["log", "-n", "5", "--format=%H"]];
    let before = harness.repo.git(forms[0]).unwrap();
    for round in 0..2 {
        harness.case.replace(round.to_string());
        let commit = ["commit", "--allow-empty", "--no-gpg-sign", "-qm", "next"];
        assert!(harness.repo.git(&commit).unwrap().status.success());
        for args in forms {
            harness.assert(args, Native);
        }
    }
    let after = harness.repo.git(forms[0]).unwrap();
    assert_ne!(before.stdout, after.stdout);
}

/// The helper answers in-process through the same function as the socket.
#[test]
fn the_stdio_helper_answers_in_process() {
    let harness = Harness::new(Fixture::Merges);
    assert_stdio(&harness, &["log", "-n", "10", "--format=%H"], Native);
}

fn assert_stdio(harness: &Harness, args: &[&str], expect: Expect) {
    assert_stdio_request(harness, &harness.request(args), args, expect);
}

/// The helper is sent `request` as it is; git runs with `args`.
fn assert_stdio_request(harness: &Harness, request: &Request, args: &[&str], expect: Expect) {
    let mut helper = harness.command(gitd());
    helper
        .arg("--stdio")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut helper = helper.spawn().unwrap();
    let mut stdin = helper.stdin.take().unwrap();
    let mut from_helper = BufReader::new(helper.stdout.take().unwrap());
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let outcome = client::exchange(
        &mut stdin,
        &mut from_helper,
        request,
        &mut stdout,
        &mut stderr,
    );
    drop(stdin);
    assert!(helper.wait().unwrap().success());
    let git = harness.git(args);
    if expect == Fallback {
        assert_eq!(
            outcome.unwrap(),
            Outcome::Fallback,
            "{}: {git:?}",
            harness.name
        );
        assert!(stdout.is_empty() && stderr.is_empty());
        return;
    }
    let (code, route) = (git.status.code().unwrap(), Route::Native);
    assert_eq!(
        outcome.unwrap(),
        Outcome::Exit { code, route },
        "{}: {git:?}",
        harness.name
    );
    let native = Output {
        status: git.status,
        stdout,
        stderr,
    };
    let target = ("stdio", harness.context());
    assert_git_eq(target, &harness.name, args, &git, &native);
}

/// `gitd repeat` answers in-process without a transport and prints what
/// git prints.
#[test]
fn repeat_runs_the_same_answer_in_process() {
    let harness = Harness::new(Fixture::Merges);
    let args = ["log", "-n", "3", "--format=%H"];
    let mut repeat = harness.command(gitd());
    let repeated = repeat.arg("repeat").arg("5").args(args).output().unwrap();
    let git = harness.repo.git(&args).unwrap();
    assert!(repeated.status.success(), "{repeated:?}");
    testkit::record_comparison("repeat", &harness.name, &args);
    assert_eq!(repeated.stdout, git.stdout);
    let timing = String::from_utf8(repeated.stderr).unwrap();
    assert!(
        timing.starts_with("{\"calls\":5,\"native\":5,\"elapsed_ns\":"),
        "{timing}"
    );

    // A call that is not answered in-process is reported as a failure.
    let mut repeat = harness.command(gitd());
    let repeated = repeat.args(["repeat", "2", "status"]).output().unwrap();
    assert!(!repeated.status.success());
    assert_eq!(repeated.stdout, b"");
}

/// Every form reaches its answer through both tables: `gitd_proto::form`,
/// which the client and the daemon parse with, and the daemon's `native`.
#[test]
fn every_form_is_answered_in_process() {
    let harness = Harness::new(Fixture::Merges);
    for (form, args) in gitd_proto::form::examples() {
        assert!(
            gitd_proto::policy::is_native(&args.iter().map(|&a| a.to_owned()).collect::<Vec<_>>()),
            "{form:?}"
        );
        harness.assert(args, Native);
    }
}

/// `gitc` sends the directory the OS resolved, so `link/..` is the parent
/// of the link's target, as for git.
#[cfg(unix)]
#[test]
fn a_symbolic_link_in_the_directory_is_followed_as_git_follows_it() {
    let mut harness = Harness::new(Fixture::Clean);
    let other = Harness::new(Fixture::Merges);
    let target = other.repo.path().join("sub");
    std::fs::create_dir(&target).unwrap();
    std::os::unix::fs::symlink(&target, harness.repo.path().join("link")).unwrap();
    harness.cwd = harness.repo.path().join("link/..");
    let args = ["rev-parse", "HEAD"];
    let git = harness.git(&args);
    testkit::record_comparison("git", "symlink parent", &args);
    assert_eq!(git.stdout, other.git(&args).stdout);
    let target = ("gitc", harness.context());
    assert_git_eq(target, &harness.name, &args, &git, &harness.gitc(&args));
}
