//! Work tree states against git, generated.
//!
//! Every case is a fresh repository put through a seeded sequence of the
//! things that happen to a work tree (`steps::STEPS`): edits within the
//! second of the commit, deletions, mode and type changes, untracked files
//! and directories, ignore rules, attributes, staging, commits, upstreams,
//! settings. Then every status form and the diff form are sent to
//! `gitd --stdio`. A fallback
//! is always right; an in-process answer must be git's stdout to the
//! byte, with nothing on stderr and exit code 0. Either way the daemon
//! must not have run the filter a step may have configured. A case that
//! differs is reported with its seed and steps.

#![expect(
    clippy::as_conversions,
    reason = "Worker counts and fixture indices fit in usize and u64"
)]
#![expect(
    clippy::disallowed_methods,
    reason = "Compare gitd with git and build Unix fixtures with mkfifo"
)]
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

#[path = "status_states/corpus.rs"]
mod corpus;
#[path = "status_states/git_steps.rs"]
mod git_steps;
#[path = "status_states/lab.rs"]
mod lab;
#[path = "status_states/rule_steps.rs"]
mod rule_steps;
#[path = "status_states/steps.rs"]
mod steps;
#[path = "status_states/submodule_init.rs"]
mod submodule_init;

use std::time::Instant;

use lab::Lab;
use steps::{Rng, STEPS, Step};

/// The forms, those that leave the index alone first: a plain `status` or
/// a `diff` lets git write the index it refreshed, which the later ones
/// would see.
const FORMS: &[&[&str]] = &[
    &["--no-optional-locks", "status", "--porcelain=v2", "-b"],
    &[
        "--no-optional-locks",
        "status",
        "--untracked-files=all",
        "--branch",
        "--porcelain=2",
        "-z",
    ],
    &["--no-optional-locks", "status", "--porcelain=v2", "-uno"],
    &["status", "--porcelain=v2", "-b"],
    &["status", "--porcelain=v2", "-z", "-unormal"],
    &["status", "-z", "-uall"],
    &["status", "-z"],
    &[
        "status",
        "--porcelain=v1",
        "-z",
        "-uall",
        "--ignore-submodules=dirty",
    ],
    &[
        "status",
        "--porcelain=v2",
        "-z",
        "-uall",
        "--ignore-submodules=none",
    ],
    &["status", "--porcelain", "--ignore-submodules=none"],
    DIFF,
];
const DIFF: &[&str] = &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"];

/// How many cases a run generates; `STATUS_CASES` asks for more.
fn cases() -> u64 {
    let asked = std::env::var("STATUS_CASES").ok();
    asked.and_then(|count| count.parse().ok()).unwrap_or(240)
}

/// Runs the forms in the repository's current state. Returns how many were
/// answered in-process and what differed from git.
fn compare(lab: &mut Lab, what: &str) -> (usize, Vec<String>) {
    let (mut native, mut wrong) = (0, Vec::new());
    for argv in FORMS {
        lab.filter_ran();
        let answer = lab.ask(argv);
        // The daemon starts no program, whether it answers or not.
        if lab.filter_ran() {
            wrong.push(format!(
                "{what}\n  git {}: the daemon ran a filter",
                argv.join(" ")
            ));
        }
        let Some(stdout) = answer else {
            continue;
        };
        native += 1;
        let git = lab.git_asked(argv);
        testkit::record_comparison("stdio", what, argv);
        if git.status.code() != Some(0) || !git.stderr.is_empty() || git.stdout != stdout {
            wrong.push(format!(
                "{what}\n  git {}: code {:?}\n  git:    {:?}\n  daemon: {:?}\n  stderr: {:?}",
                argv.join(" "),
                git.status.code(),
                String::from_utf8_lossy(&git.stdout),
                String::from_utf8_lossy(&stdout),
                String::from_utf8_lossy(&git.stderr),
            ));
        }
    }
    (native, wrong)
}

/// One generated case: up to seven steps, compared after the last and, to
/// catch a state on the way, after the first half.
fn case(lab: &mut Lab, seed: u64) -> (usize, usize, Vec<String>) {
    let mut rng = Rng::new(seed);
    lab.fresh();
    if seed.is_multiple_of(4) {
        lab.wrap_in_superproject();
    }
    let count = rng.below(8);
    let mut done: Vec<String> = Vec::new();
    let (mut asked, mut native, mut wrong) = (0, 0, Vec::new());
    for index in 0..count {
        let step = &STEPS[rng.below(STEPS.len())];
        done.push(format!("{}#{}", step.name, (step.run)(lab, &mut rng)));
        if index + 1 == count / 2 || index + 1 == count {
            let (answered, differed) = compare(lab, &format!("seed {seed}: {}", done.join(", ")));
            asked += FORMS.len();
            native += answered;
            wrong.extend(differed);
        }
    }
    if count == 0 {
        let (answered, differed) = compare(lab, &format!("seed {seed}: untouched"));
        asked += FORMS.len();
        native += answered;
        wrong.extend(differed);
    }
    (asked, native, wrong)
}

/// The mark is how a run of the daemon's is told from none: git, which
/// does run the filter, must leave it.
#[test]
fn a_filter_leaves_its_mark_when_git_runs_it() {
    let mut lab = Lab::new();
    lab.fresh();
    assert!(!lab.filter_ran());
    lab.ok(&["config", "filter.run.clean", &lab.filter()]);
    lab.write(".gitattributes", b"* filter=run\n");
    lab.write("a.txt", b"ALPHA\n");
    for argv in FORMS {
        assert_eq!(lab.ask(argv), None, "{argv:?}");
        assert!(!lab.filter_ran(), "the daemon ran the filter for {argv:?}");
        let git = lab.git_asked(argv);
        assert_eq!(git.status.code(), Some(0), "{git:?}");
        assert!(lab.filter_ran(), "git ran no filter for {argv:?}");
    }
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the counts and the time are the test's report"
)]
fn generated_states_match_git_or_fall_back() {
    let start = Instant::now();
    let workers = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8) as u64;
    let results: Vec<(usize, usize, Vec<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                scope.spawn(move || {
                    let mut lab = Lab::new();
                    let mut total = (0, 0, Vec::new());
                    for seed in (worker..cases()).step_by(workers as usize) {
                        let (asked, native, wrong) = case(&mut lab, seed);
                        total.0 += asked;
                        total.1 += native;
                        total.2.extend(wrong);
                    }
                    total
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    let asked: usize = results.iter().map(|r| r.0).sum();
    let native: usize = results.iter().map(|r| r.1).sum();
    let wrong: Vec<&String> = results.iter().flat_map(|r| &r.2).collect();
    eprintln!(
        "{} cases, {asked} requests, {native} answered in-process and run by git, {:.1?}",
        cases(),
        start.elapsed()
    );
    assert!(
        wrong.is_empty(),
        "{} differ from git:\n{}",
        wrong.len(),
        wrong
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Too many fallbacks would mean the generator no longer reaches the
    // states the daemon is for.
    assert!(native * 3 > asked, "{native} of {asked} in-process");
}

/// Common states, which must be answered in-process by every form: a
/// fallback here would make the daemon useless where it matters.
#[test]
fn common_states_are_answered_in_process() {
    let by_name = |name: &str| STEPS.iter().find(|step| step.name == name).unwrap();
    let states: &[(&str, &[&str])] = &[
        ("clean", &[]),
        ("modified", &["append", "append", "same size"]),
        ("deleted", &["delete"]),
        ("untracked", &["untracked", "untracked", "untracked"]),
        ("ignored", &["ignore", "untracked", "untracked"]),
        ("staged", &["append", "untracked", "add all"]),
        ("staged and modified", &["append", "add all", "append"]),
        ("staged deletion", &["rm"]),
        ("ahead", &["upstream", "append", "add all", "commit"]),
        ("behind", &["upstream", "upstream moves"]),
        (
            "ahead and behind",
            &["upstream", "append", "add all", "commit", "upstream moves"],
        ),
        ("mixed", &["append", "untracked", "delete", "chmod", "eol"]),
        ("settled", &["settle", "append", "untracked"]),
    ];
    let mut lab = Lab::new();
    for (name, steps) in states {
        for seed in 0..4 {
            let mut rng = Rng::new(seed);
            lab.fresh();
            let done: Vec<String> = steps
                .iter()
                .map(|step| format!("{step}#{}", (by_name(step).run)(&mut lab, &mut rng)))
                .collect();
            let what = format!("{name}, seed {seed}: {}", done.join(", "));
            let (native, wrong) = compare(&mut lab, &what);
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
            assert_eq!(native, FORMS.len(), "{what}: not answered in-process");
        }
    }
    // Every step is known by name above, and every name is a step.
    let _: Vec<&Step> = states
        .iter()
        .flat_map(|(_, steps)| steps.iter().map(|step| by_name(step)))
        .collect();
}

/// An unchanged file whose time is not the index's: a git that may write
/// the index refreshes it, so the call is git's. A caller that keeps git
/// from writing gets the answer in-process, compared by content. `git
/// diff` writes the index whatever it is told about locks.
#[test]
fn stale_stat_data_is_left_to_a_git_that_refreshes() {
    let mut lab = Lab::new();
    lab.fresh();
    let file = std::fs::File::options().write(true).open(lab.path("a.txt"));
    let before = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    file.unwrap().set_modified(before).unwrap();
    let quiet = ["--no-optional-locks", "status", "--porcelain=v2", "-b"];
    let plain = &quiet[1..];
    for _ in 0..2 {
        testkit::record_comparison("stdio", "stale", &quiet);
        assert_eq!(lab.ask(&quiet), Some(lab.git(&quiet).stdout));
        assert_eq!(lab.ask(plain), None);
        assert_eq!(lab.ask(&["status", "-z", "-uall"]), None);
        assert_eq!(lab.ask(DIFF), None);
        assert_eq!(lab.ask(&[&["--no-optional-locks"], DIFF].concat()), None);
    }
    // git refreshes the index, and the next call is the daemon's.
    let refreshed = lab.git(plain).stdout;
    testkit::record_comparison("stdio", "refreshed", plain);
    assert_eq!(lab.ask(plain), Some(refreshed));
    testkit::record_comparison("stdio", "refreshed", DIFF);
    assert_eq!(lab.ask(DIFF), Some(lab.git(DIFF).stdout));
}

/// Git for Windows stores the target length for real links and the file
/// length for plain checkouts of a symlink entry.
#[cfg(windows)]
#[test]
fn settled_windows_links_are_answered_in_process() {
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime};

    let mut lab = Lab::new();
    for symlinks in ["false", "true"] {
        lab.fresh();
        lab.ok(&["config", "core.symlinks", symlinks]);
        let link = lab.path("link");
        if symlinks == "true" {
            match std::os::windows::fs::symlink_file("dir/sub/d.txt", &link) {
                Err(error) if error.raw_os_error() == Some(1314) => return,
                result => result.unwrap(),
            }
            lab.ok(&["add", "link"]);
        } else {
            lab.write("link", b"dir/sub/d.txt");
            let blob = lab.git(&["hash-object", "-w", "link"]);
            assert!(blob.status.success());
            let oid = std::str::from_utf8(&blob.stdout).unwrap().trim();
            lab.ok(&[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("120000,{oid},link"),
            ]);
        }
        lab.commit("link");
        lab.ok(&["update-index", "--refresh", "--force-write-index"]);

        let index = File::options()
            .write(true)
            .open(lab.path(".git/index"))
            .unwrap();
        let modified = link.symlink_metadata().unwrap().modified().unwrap();
        index
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        for cache in ["true", "false"] {
            lab.ok(&["config", "core.fscache", cache]);
            let (native, wrong) = compare(&mut lab, &format!("{symlinks}, fscache={cache}"));
            assert!(wrong.is_empty(), "{}", wrong.join("\n"));
            assert_eq!(native, FORMS.len());
        }
        File::options()
            .write(true)
            .open(lab.path(".git/index"))
            .unwrap()
            .set_modified(modified)
            .unwrap();
        let expected = lab.git_asked(&["--no-optional-locks", "status", "--porcelain=v2"]);
        testkit::record_comparison(
            "stdio",
            symlinks,
            &["--no-optional-locks", "status", "--porcelain=v2"],
        );
        assert!(expected.status.success() && expected.stderr.is_empty());
        assert_eq!(
            lab.ask(&["--no-optional-locks", "status", "--porcelain=v2"]),
            Some(expected.stdout)
        );
        // The stat alone cannot establish that a same-length target still matches.
        if symlinks == "false" {
            fs::write(&link, b"dir/sub/e.txt").unwrap();
            File::options()
                .write(true)
                .open(&link)
                .unwrap()
                .set_modified(modified)
                .unwrap();
            assert!(lab.ask(DIFF).is_none(), "changed racy target");
        }

        fs::remove_file(link).unwrap();
        assert!(lab.ask(DIFF).is_none(), "missing link");
    }
}
