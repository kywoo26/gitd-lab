use super::*;

/// Use a real content change of the same length and a distinct mtime so
/// both git and the daemon have to read the file and its attributes.
fn compare_content(h: &Harness) {
    let path = h.repo.path().join("module/tracked.txt");
    // Keep the checkout's line endings, including CRLF with autocrlf.
    let mut content = fs::read(&path).unwrap();
    content[0] = b'M';
    fs::write(&path, content).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(old)
        .unwrap();
}

pub(super) const REFUSALS: &[Case] = &[
    #[cfg(windows)]
    Case {
        args: QUIET,
        ..dirty(
            "racy plain-file link with a filter",
            |h| {
                racy_link(h);
                in_module_dir(h, "info/attributes", "link filter=probe\n");
                git_in(h, "module", &["config", "filter.probe.clean", "cat"]);
            },
            Fallback,
        )
    },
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
    dirty(
        "configured clean filter inside",
        |h| {
            git_in(
                h,
                "module",
                &["config", "filter.probe.clean", "echo ran > filter-ran; cat"],
            );
            write(h, "module/.gitattributes", "tracked.txt filter=probe\r\n");
            compare_content(h);
        },
        Fallback,
    ),
    dirty(
        "attribute pattern mistaken for a byte order mark inside",
        |h| {
            write(h, "module/.gitattributes", "+/v8tracked.txt text\r\n");
            compare_content(h);
        },
        Fallback,
    ),
    #[cfg(unix)]
    dirty(
        "negated tab-only ignore pattern inside",
        |h| {
            write(h, "module/.gitignore", "*\n!\t\n");
            write(h, "module/\t", "x");
        },
        Fallback,
    ),
    Case {
        args: DIFF,
        ..dirty(
            "descending attribute range inside",
            |h| {
                git_in(h, "module", &["config", "core.ignoreCase", "true"]);
                write(h, "module/.gitattributes", "[z-a]* text eol=crlf\n");
                compare_content(h);
            },
            Fallback,
        )
    },
    Case {
        args: DIFF,
        ..dirty(
            "uncommon standard exclude inside, even without untracked files",
            |h| in_module_dir(h, "info/exclude", "\t\r\n"),
            Fallback,
        )
    },
    Case {
        args: DIFF,
        ..dirty(
            "oversized standard exclude inside, even without untracked files",
            |h| {
                in_module_dir(h, "info/exclude", "#");
                fs::File::options()
                    .write(true)
                    .open(h.repo.path().join(".git/modules/module/info/exclude"))
                    .unwrap()
                    .set_len(100 * 1024 * 1024 + 1)
                    .unwrap();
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
    Case {
        args: QUIET,
        ..dirty(
            "racy plain-file link with ident in attr.tree",
            |h| {
                write(h, "module/.gitattributes", "link ident\n");
                git_in(h, "module", &["add", ".gitattributes"]);
                let tree = h.git(&["-C", "module", "write-tree"]);
                assert!(tree.status.success());
                git_in(h, "module", &["rm", "-f", ".gitattributes"]);
                racy_link(h);
                let tree = std::str::from_utf8(&tree.stdout).unwrap().trim();
                git_in(h, "module", &["config", "attr.tree", tree]);
            },
            Fallback,
        )
    },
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
