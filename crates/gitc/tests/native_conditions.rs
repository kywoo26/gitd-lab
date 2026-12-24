//! Conditions of configuration, environment and directory under which the
//! daemon must answer as git does or hand the call back. Each case is a
//! fresh repository with a daemon started in the case's environment. To
//! cover a condition, add a line.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

mod common;
#[path = "common/include_conditions.rs"]
mod include_conditions;

use std::fs;

use common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

struct Case {
    name: &'static str,
    fixture: Fixture,
    /// Variables on top of the fixture's environment.
    env: &'static [(&'static str, &'static str)],
    /// Run in the repository before anything else.
    setup: fn(&Harness),
    /// Where the calls run, relative to the repository.
    cwd: &'static str,
    rev_parse: Expect,
    log: Expect,
}

const fn case(name: &'static str, setup: fn(&Harness), expect: Expect) -> Case {
    Case {
        name,
        fixture: Fixture::Clean,
        env: &[],
        setup,
        cwd: "",
        rev_parse: expect,
        log: expect,
    }
}

fn git(harness: &Harness, args: &[&str]) {
    let done = harness.repo.git(args).unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
}

fn config(harness: &Harness, pairs: &[(&str, &str)]) {
    for (key, value) in pairs {
        git(harness, &["config", key, value]);
    }
}

fn nothing(_: &Harness) {}

const CASES: &[Case] = &[
    // Settings people have. Nothing here may cost the in-process answer.
    case(
        "common configuration",
        |h| {
            config(
                h,
                &[
                    ("core.autocrlf", "true"),
                    ("core.fscache", "true"),
                    ("core.longpaths", "true"),
                    ("core.editor", "code --wait"),
                    ("core.abbrev", "12"),
                    ("user.name", "Someone"),
                    ("user.email", "someone@example.invalid"),
                    ("pull.rebase", "true"),
                    ("init.defaultBranch", "main"),
                    ("credential.helper", "store"),
                    ("remote.origin.url", "https://example.invalid/x.git"),
                    ("branch.main.remote", "origin"),
                    ("alias.co", "checkout"),
                    ("color.ui", "auto"),
                    ("color.diff.meta", "yellow bold"),
                    ("diff.algorithm", "histogram"),
                    ("log.date", "iso"),
                    ("push.default", "simple"),
                    ("filter.lfs.clean", "git-lfs clean -- %f"),
                    ("filter.lfs.required", "true"),
                ],
            );
        },
        Native,
    ),
    // Values git rejects: it dies with 128.
    case(
        "core.abbrev",
        |h| config(h, &[("core.abbrev", "bogus")]),
        Fallback,
    ),
    Case {
        rev_parse: Native,
        ..case(
            "log.diffMerges",
            |h| config(h, &[("log.diffMerges", "bogus")]),
            Fallback,
        )
    },
    case(
        "core.warnAmbiguousRefs",
        |h| config(h, &[("core.warnAmbiguousRefs", "bogus")]),
        Fallback,
    ),
    case(
        "core.commitGraph",
        |h| config(h, &[("core.commitGraph", "bogus")]),
        Fallback,
    ),
    case(
        "extensions.worktreeConfig",
        |h| config(h, &[("extensions.worktreeConfig", "bogus")]),
        Fallback,
    ),
    Case {
        rev_parse: Native,
        ..case(
            "log.mailmap",
            |h| config(h, &[("log.mailmap", "bogus")]),
            Fallback,
        )
    },
    Case {
        rev_parse: Native,
        ..case(
            "log.showRoot",
            |h| config(h, &[("log.showRoot", "bogus")]),
            Fallback,
        )
    },
    Case {
        rev_parse: Native,
        ..case(
            "diff.algorithm",
            |h| config(h, &[("diff.algorithm", "bogus")]),
            Fallback,
        )
    },
    case(
        "color.ui",
        |h| config(h, &[("color.ui", "bogus")]),
        Fallback,
    ),
    // A key we do not know in a section git reads here.
    case(
        "unknown core key",
        |h| config(h, &[("core.somethingNew", "1")]),
        Fallback,
    ),
    // A rejected value in an included file, and one that a later file
    // overrides: git parses both.
    case(
        "included file",
        |h| {
            let bad = h.repo.path().join(".git/bad.cfg");
            fs::write(bad, "[core]\n\tabbrev = bogus\n").unwrap();
            config(h, &[("include.path", "bad.cfg")]);
        },
        Fallback,
    ),
    case(
        "overridden value",
        |h| {
            git(h, &["config", "--global", "core.abbrev", "bogus"]);
            config(h, &[("core.abbrev", "12")]);
        },
        Fallback,
    ),
    // git includes from `[Include]`; gix only from `[include]`.
    case(
        "include section in another case",
        |h| {
            let bad = h.repo.path().join(".git/bad.cfg");
            fs::write(bad, "[core]\n\tabbrev = bogus\n").unwrap();
            let config = h.repo.path().join(".git/config");
            let mut text = fs::read_to_string(&config).unwrap();
            text.push_str("[Include]\n\tpath = bad.cfg\n");
            fs::write(config, text).unwrap();
        },
        Fallback,
    ),
    // git warns that it cannot read a directory; gix passes over it.
    case(
        "global configuration is a directory",
        |h| {
            let global = h.repo.path().parent().unwrap().join("gitconfig");
            fs::remove_file(&global).unwrap();
            fs::create_dir(global).unwrap();
        },
        Fallback,
    ),
    // git reports a missing alternate on stderr.
    case(
        "missing alternate",
        |h| {
            fs::write(
                h.repo.path().join(".git/objects/info/alternates"),
                "missing\n",
            )
            .unwrap();
        },
        Fallback,
    ),
    // Configuration found from a relative path is the caller's directory's
    // to git and the daemon's to gix.
    Case {
        env: &[("GIT_CONFIG_GLOBAL", "relative.cfg")],
        ..case(
            "relative GIT_CONFIG_GLOBAL",
            |h| {
                fs::write(
                    h.repo.path().join("relative.cfg"),
                    "[core]\n\tabbrev = bogus\n",
                )
                .unwrap();
            },
            Fallback,
        )
    },
    Case {
        env: &[("HOME", "relative-home")],
        ..case("relative HOME", nothing, Fallback)
    },
    Case {
        env: &[("XDG_CONFIG_HOME", "relative-xdg")],
        ..case("relative XDG_CONFIG_HOME", nothing, Fallback)
    },
    Case {
        env: &[("GIT_CONFIG_NOSYSTEM", "bogus")],
        ..case("GIT_CONFIG_NOSYSTEM git rejects", nothing, Fallback)
    },
    Case {
        env: &[("GIT_CONFIG_NOSYSTEM", "1")],
        ..case("GIT_CONFIG_NOSYSTEM", nothing, Native)
    },
    // git stops at a `.git` it cannot use; gix would go on to the parent.
    Case {
        cwd: "child",
        ..case(
            "invalid gitfile",
            |h| {
                fs::create_dir(h.repo.path().join("child")).unwrap();
                fs::write(h.repo.path().join("child/.git"), "invalid\n").unwrap();
            },
            Fallback,
        )
    },
    Case {
        cwd: "child",
        ..case(
            "gitfile to nowhere",
            |h| {
                fs::create_dir(h.repo.path().join("child")).unwrap();
                fs::write(h.repo.path().join("child/.git"), "gitdir: missing\n").unwrap();
            },
            Fallback,
        )
    },
    Case {
        cwd: "dir/sub",
        ..case(
            "subdirectory",
            |h| fs::create_dir_all(h.repo.path().join("dir/sub")).unwrap(),
            Native,
        )
    },
    case(
        "gitfile with trailing spaces",
        |h| {
            let root = h.repo.path();
            fs::rename(root.join(".git"), root.join("real.git")).unwrap();
            fs::write(root.join(".git"), "gitdir: real.git  \n").unwrap();
        },
        Fallback,
    ),
    case(
        "HEAD outside refs/",
        |h| fs::write(h.repo.path().join(".git/HEAD"), "ref: heads/main\n").unwrap(),
        Fallback,
    ),
    case(
        "irrelevant submodule configuration and numeric index threads",
        |h| {
            config(
                h,
                &[
                    ("submodule.module.futureKey", "example"),
                    ("submodule.module.active", "not-a-bool"),
                    ("index.threads", "4"),
                ],
            );
        },
        Native,
    ),
    // A valid gitfile, and a submodule's `core.worktree`.
    Case {
        fixture: Fixture::SubmoduleClean,
        cwd: "module",
        ..case("inside a submodule", nothing, Native)
    },
];

#[test]
fn conditions_match_git() {
    for case in CASES {
        let mut harness = Harness::new(case.fixture);
        let env = case
            .env
            .iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()));
        harness.env = env.collect();
        harness.name = case.name.to_owned();
        (case.setup)(&harness);
        harness.cwd = harness.repo.path().join(case.cwd);
        harness.assert(&["rev-parse", "HEAD"], case.rev_parse);
        harness.assert(&["log", "-n", "3", "--format=%H"], case.log);
    }
}

#[test]
fn worktree_setup_matches_git() {
    let mut harness = Harness::new(Fixture::Clean);
    let root = harness.repo.path().to_path_buf();
    let file = root.join(".git/config");
    let original = fs::read_to_string(&file).unwrap();
    fs::create_dir(root.join("present")).unwrap();
    let absolute = root.to_str().unwrap().replace('\\', "/");
    for (name, path, expected) in [
        ("relative", "..", Native),
        ("absolute", &absolute, Native),
        ("existing intermediate directory", "../present/..", Native),
        ("missing after gitdir", "missing/../..", Fallback),
        ("missing below worktree", "../missing/..", Fallback),
        (
            "file as intermediate directory",
            "../tracked.txt/..",
            Fallback,
        ),
        (
            "missing absolute component",
            &format!("{absolute}/missing/.."),
            Fallback,
        ),
        #[cfg(unix)]
        ("symlink before ..", "../link/../..", Fallback),
        #[cfg(unix)]
        ("no traversal permission", "../blocked/..", Fallback),
    ] {
        harness.name = name.to_owned();
        #[cfg(unix)]
        if name == "symlink before .." {
            let target = root.join("present/deep/deeper");
            fs::create_dir_all(&target).unwrap();
            std::os::unix::fs::symlink(target, root.join("link")).unwrap();
        }
        #[cfg(unix)]
        if name == "no traversal permission" {
            use std::os::unix::fs::PermissionsExt as _;
            let blocked = root.join("blocked");
            fs::create_dir(&blocked).unwrap();
            fs::set_permissions(&blocked, fs::Permissions::from_mode(0o600)).unwrap();
            if blocked.join("..").is_dir() {
                continue; // A privileged user can traverse the directory.
            }
        }
        fs::write(
            &file,
            format!("{original}\n[core]\n\tworktree = \"{path}\"\n"),
        )
        .unwrap();
        check_worktree_commands(&harness, expected);
    }

    fs::write(&file, &original).unwrap();
    // Outside the work tree: inside it, `status` is git's.
    fs::rename(root.join(".git"), root.join("../real.git")).unwrap();
    for (pointer, expected) in [
        ("present/../../real.git", Native),
        ("missing/../../real.git", Fallback),
        ("tracked.txt/../../real.git", Fallback),
    ] {
        harness.name = format!("gitdir: {pointer}");
        fs::write(root.join(".git"), format!("gitdir: {pointer}\n")).unwrap();
        check_worktree_commands(&harness, expected);
    }

    let mut linked = Harness::new(Fixture::LinkedWorktree);
    linked.name = "linked worktree".into();
    check_worktree_commands(&linked, Native);
    linked
        .env
        .push(("GIT_WORK_TREE".into(), "missing/..".into()));
    linked.name = "GIT_WORK_TREE override".into();
    check_worktree_commands(&linked, Fallback);
}

fn check_worktree_commands(harness: &Harness, expected: Expect) {
    for args in [
        &["rev-parse", "HEAD"][..],
        &["config", "--get", "core.bare"],
        &["status", "--porcelain=v2", "-b"],
    ] {
        harness.assert(args, expected);
    }
}

#[test]
fn worktree_config_extension_is_read_from_the_repository_format() {
    for (fixture, linked) in [(Fixture::Clean, false), (Fixture::LinkedWorktree, true)] {
        let mut h = Harness::new(fixture);
        let root = h.repo.path();
        let common = if linked {
            root.parent().unwrap().join("repo/.git")
        } else {
            root.join(".git")
        };
        let git_dir = if linked {
            common.join("worktrees/linked")
        } else {
            common.clone()
        };
        let config = common.join("config");
        let original = fs::read_to_string(&config).unwrap();
        let bad_worktree = "[core]\n\tworktree = ../missing/..\n";
        let disable = "[extensions]\n\tworktreeConfig = false\n";
        fs::write(common.join("disable.cfg"), disable).unwrap();
        for (name, included, per_worktree) in [
            ("config.worktree", "", disable),
            ("an included file", "[include]\n\tpath = disable.cfg\n", ""),
        ] {
            let local_worktree = if linked { bad_worktree } else { "" };
            let per_worktree_path = if linked { "" } else { bad_worktree };
            fs::write(
                &config,
                format!(
                    "{original}\n[core]\n\trepositoryFormatVersion = 1\n\
                     [extensions]\n\tworktreeConfig = true\n{local_worktree}{included}"
                ),
            )
            .unwrap();
            fs::write(
                git_dir.join("config.worktree"),
                format!("{per_worktree}{per_worktree_path}"),
            )
            .unwrap();
            h.name = format!("{fixture:?}, worktreeConfig overridden in {name}");
            check_worktree_commands(&h, Fallback);
        }
        if !linked {
            h.name = "core.bare in config.worktree".into();
            fs::write(git_dir.join("config.worktree"), "[core]\n\tbare = true\n").unwrap();
            check_worktree_commands(&h, Fallback);
        }
    }
}
