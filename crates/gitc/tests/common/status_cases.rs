//! Cases for the `status` and `diff` tables: a fixture, something done to
//! it, where the call runs, the form and what the daemon does with it.

use std::fs;

use super::common::{Expect, Harness};
use testkit::Fixture;

/// The forms callers send most. They tell conditions apart: with and
/// without `-z`, untracked directories folded and not.
pub(crate) const V2_BRANCH: &[&str] = &["status", "--porcelain=v2", "-b"];
pub(crate) const DESKTOP: &[&str] = &[
    "--no-optional-locks",
    "status",
    "--untracked-files=all",
    "--branch",
    "--porcelain=2",
    "-z",
];
pub(crate) const QUIET: &[&str] = &["--no-optional-locks", "status", "--porcelain=v2", "-b"];
pub(crate) const V1: &[&str] = &["status", "-z", "-uall"];
pub(crate) const DIFF: &[&str] = &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"];

pub(crate) struct Case {
    pub(crate) name: &'static str,
    pub(crate) fixture: Fixture,
    /// Run in the repository before anything else.
    pub(crate) setup: fn(&Harness),
    /// Where the calls run, relative to the repository.
    pub(crate) cwd: &'static str,
    pub(crate) args: &'static [&'static str],
    /// Variables on top of the fixture's, for git and for the daemon.
    pub(crate) env: &'static [(&'static str, &'static str)],
    pub(crate) expect: Expect,
}

pub(crate) const fn case(name: &'static str, setup: fn(&Harness), expect: Expect) -> Case {
    Case {
        name,
        fixture: Fixture::Clean,
        setup,
        cwd: "",
        args: V2_BRANCH,
        env: &[],
        expect,
    }
}

pub(crate) fn git(harness: &Harness, args: &[&str]) {
    let done = harness.repo.git(args).unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

pub(crate) fn config(harness: &Harness, key: &str, value: &str) {
    git(harness, &["config", key, value]);
}

pub(crate) fn write(harness: &Harness, path: &str, content: &str) {
    let path = harness.repo.path().join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

/// A commit on `side` that `main` does not have.
pub(crate) fn side_branch(harness: &Harness) {
    git(harness, &["checkout", "-q", "-b", "side"]);
    write(harness, "side.txt", "side\n");
    git(harness, &["add", "side.txt"]);
    git(harness, &["commit", "-q", "--no-gpg-sign", "-m", "side"]);
    git(harness, &["checkout", "-q", "main"]);
}

/// Runs the cases, with `prepare` run in every repository before its setup.
pub(crate) fn run(cases: &[Case], prepare: fn(&Harness)) {
    let extra_forms = [DESKTOP, QUIET, V1, DIFF];
    for (index, case) in cases.iter().enumerate() {
        let mut harness = Harness::new(case.fixture);
        case.name.clone_into(&mut harness.name);
        let env = case.env.iter();
        harness.env = env.map(|&(k, v)| (k.to_owned(), v.to_owned())).collect();
        prepare(&harness);
        (case.setup)(&harness);
        harness.cwd = harness.repo.path().join(case.cwd);
        harness.assert(case.args, case.expect);
        // Spread the extra output comparisons over the table. The primary
        // form above still checks the route for this particular case.
        let args = extra_forms[index % extra_forms.len()];
        if args != case.args {
            let git = harness.git(args);
            testkit::assert_git_eq(&harness.name, args, &git, &harness.gitc(args));
        }
    }
}
