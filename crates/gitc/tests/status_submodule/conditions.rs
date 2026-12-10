use super::*;

pub(super) const REFUSALS: &[Case] = &[
    // A setting that makes git look at submodules in another way.
    dirty(
        "ignore in .gitmodules",
        |h| {
            modified(h);
            git(
                h,
                &[
                    "config",
                    "-f",
                    ".gitmodules",
                    "submodule.module.ignore",
                    "dirty",
                ],
            );
        },
        Fallback,
    ),
    dirty(
        "ignore in the configuration",
        |h| {
            modified(h);
            config(h, "submodule.module.ignore", "all");
        },
        Fallback,
    ),
    dirty(
        "diff.ignoreSubmodules",
        |h| {
            untracked(h);
            config(h, "diff.ignoreSubmodules", "untracked");
        },
        Fallback,
    ),
    dirty(
        "summary requested",
        |h| config(h, "status.submoduleSummary", "true"),
        Fallback,
    ),
    dirty(
        "submodule index flags",
        |h| {
            git_in(
                h,
                "module",
                &["update-index", "--skip-worktree", "tracked.txt"],
            );
        },
        Fallback,
    ),
    dirty(
        "malformed submodule packed refs",
        |h| in_module_dir(h, "packed-refs", "invalid\n"),
        Fallback,
    ),
    Case {
        args: DIFF,
        ..dirty(
            "changed gitlink with an unsupported checkout",
            |h| {
                new_commit(h);
                git_in(
                    h,
                    "module",
                    &["update-index", "--skip-worktree", "tracked.txt"],
                );
            },
            Fallback,
        )
    },
    // What the status inside would say on stderr, or die of.
    #[cfg(unix)]
    dirty(
        "ignore file inside is a link",
        |h| std::os::unix::fs::symlink("missing", h.repo.path().join("module/.gitignore")).unwrap(),
        Fallback,
    ),
    dirty(
        "attribute name git rejects inside",
        |h| {
            write(h, "module/.gitattributes", "* [\n");
            modified(h);
        },
        Fallback,
    ),
    dirty(
        "commit graph git cannot load inside",
        |h| in_module_dir(h, "objects/info/commit-graph", "no commit graph\n"),
        Fallback,
    ),
];

/// Cases that turn on what the request says about locks.
pub(super) const LOCKS: &[Case] = &[
    dirty("stale stat data inside", stale, Fallback),
    Case {
        args: QUIET,
        ..dirty("stale stat data inside, locks off", stale, Native)
    },
    Case {
        args: DESKTOP,
        ..dirty("stale stat data inside, locks off, -z", stale, Native)
    },
    Case {
        args: DIFF,
        ..dirty("diff: stale stat data inside", stale, Fallback)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "0")],
        ..dirty("diff: stale stat data inside, locks off", stale, Native)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..dirty("diff: no boolean for the locks", |_| {}, Fallback)
    },
    Case {
        args: DIFF,
        env: &[("GIT_OPTIONAL_LOCKS", "junk")],
        ..dirty(
            "diff: no boolean for the locks, new commit",
            new_commit,
            Fallback,
        )
    },
];
