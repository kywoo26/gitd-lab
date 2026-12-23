//! `gitd explain`: what it says at each stage, and that it decides as the
//! daemon does. The git version is in `git_version.rs`.

use testkit::Fixture;

use super::common::Expect::{Fallback, Native};
use super::common::{Harness, gitd};

const NATIVE: &str = "{\"route\":\"native\"}\n";

/// What `explain` prints, after checking that the stdio helper takes the
/// route it names for the very same arguments.
fn explain(harness: &Harness, args: &[&str]) -> String {
    let mut request = harness.request(args);
    // Without the option `Harness::request` puts first.
    request.argv = args.iter().map(|&arg| arg.to_owned()).collect();
    let mut explained = harness.command(gitd());
    let explained = explained.arg("explain").args(&request.argv).output();
    let explained = explained.unwrap();
    assert!(explained.status.success(), "{explained:?}");
    assert_eq!(explained.stderr, b"");
    let line = String::from_utf8(explained.stdout).unwrap();
    assert_eq!(line.lines().count(), 1, "{line}");
    let said: serde_json::Value = serde_json::from_str(&line).unwrap();
    let native = said["route"] == "native";
    assert!(native || said["route"] == "fallback", "{line}");
    assert_eq!(said["stage"].is_string(), !native, "{line}");
    let expect = if native { Native } else { Fallback };
    super::assert_stdio_request(harness, &request, args, expect);
    line
}

#[test]
fn every_form_takes_the_route_of_the_helper() {
    for fixture in [Fixture::Clean, Fixture::Unborn] {
        let harness = Harness::new(fixture);
        for (form, args) in gitd_proto::form::examples() {
            let line = explain(&harness, args);
            let clean = matches!(fixture, Fixture::Clean);
            assert!(!clean || line == NATIVE, "{form:?}");
        }
    }
}

/// Calls in a clean repository and what is said of them, with `'` for `"`.
/// The user's text is `secret` wherever a reason must not repeat it.
#[rustfmt::skip]
const CALLS: &[(&[&str], &str)] = &[
    (&["-C", "secret", "log"], "'arguments','condition':'global-option'"),
    (&["blame", "secret"], "'arguments','condition':'unregistered-command'"),
    (&["log", "--grep=secret"], "'arguments','command':'log'"),
    (&["cat-file", "-s", "HEAD:secret"], "'command','command':'cat-file'"),
];

/// A file in the repository, its content, and what `rev-parse HEAD` in the
/// directory `sub` meets.
#[rustfmt::skip]
const FILES: &[(&str, &str, &str)] = &[
    (".git/config", "[secret", "'repository','condition':'not-opened'"),
    (".git/config", "[core]\nbare = true", "'repository','condition':'bare'"),
    (".git/config", "[remote \"secret\"]\npromisor", "'repository','condition':'promisor-remote'"),
    (".git/objects/info/alternates", "secret", "'repository','condition':'alternates'"),
    ("sub/.git", "secret", "'repository','condition':'discovery'"),
    (".git/HEAD", "secret", "'repository','condition':'git-dir'"),
    (".git/packed-refs", "secret", "'repository','condition':'packed-refs'"),
    (".git/config", "[core]\nabbrev = secret", "'config','names':['core.abbrev']"),
    (".git/config", "[includeIf \"secret\"]\npath = x", "'config','names':['includeif.*.path']"),
    (".git/config", "[gitoxide \"secret\"]\nindexFile = secret", "'config','names':['gitoxide.*.indexfile']"),
    (".git/config", "[Include]\npath = secret", "'config','condition':'files'"),
];

#[test]
fn each_stage_is_named_without_the_users_text() {
    let mut harness = Harness::new(Fixture::Clean);
    for (args, reason) in CALLS {
        assert_reason(&harness, args, reason);
    }
    let root = harness.repo.path().to_owned();
    harness.cwd = root.join(".git");
    let status = ["status", "--porcelain=v2"];
    assert_reason(
        &harness,
        &status,
        "'repository','condition':'inside-git-dir'",
    );
    harness.cwd = root.join("sub");
    std::fs::create_dir_all(&harness.cwd).unwrap();
    std::fs::create_dir_all(root.join(".git/objects/info")).unwrap();
    for (name, text, reason) in FILES {
        let path = root.join(name);
        let before = std::fs::read(&path).ok();
        std::fs::write(&path, text).unwrap();
        assert_reason(&harness, &["rev-parse", "HEAD"], reason);
        std::fs::remove_file(&path).unwrap();
        if let Some(bytes) = before {
            std::fs::write(&path, bytes).unwrap();
        }
    }
    // `HOME` must say where the configuration is.
    for name in ["GIT_CONFIG_COUNT", "HOME"] {
        harness.env.push((name.to_owned(), "secret".to_owned()));
    }
    let reason = "'environment','names':['GIT_CONFIG_COUNT','HOME']";
    assert_reason(&harness, &["rev-parse", "HEAD"], reason);
}

fn assert_reason(harness: &Harness, args: &[&str], reason: &str) {
    let line = format!("{{'route':'fallback','stage':{reason}}}\n").replace('\'', "\"");
    assert_eq!(explain(harness, args), line);
}
