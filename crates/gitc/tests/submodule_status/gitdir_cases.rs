use std::fs;
use std::path::Path;

use super::{Fallback, Fixture, Harness, Native, SUB_STATUS, assert_stdio};

#[test]
fn submodule_status_requires_work_tree_even_without_gitlinks() {
    for fixture in [Fixture::Clean, Fixture::Unborn, Fixture::SubmoduleClean] {
        let mut harness = Harness::new(fixture);
        harness.assert(SUB_STATUS, Native);
        harness.cwd = harness.repo.path().join(".git");
        let git = harness.git(SUB_STATUS);
        assert_eq!(git.status.code(), Some(1), "{fixture:?}: {git:?}");
        assert!(git.stdout.is_empty() && !git.stderr.is_empty());
        harness.assert_route(SUB_STATUS, Fallback, Some(git));
    }
}

#[derive(Clone, Copy, Debug)]
enum Damage {
    Content(&'static str, &'static str),
    Missing(&'static str),
    #[cfg(unix)]
    HeadSymlink,
}

impl Damage {
    fn apply(self, gitdir: &Path) {
        match self {
            Self::Content(name, bytes) => fs::write(gitdir.join(name), bytes).unwrap(),
            Self::Missing(name) => fs::rename(gitdir.join(name), gitdir.join("removed")).unwrap(),
            #[cfg(unix)]
            Self::HeadSymlink => {
                fs::rename(gitdir.join("HEAD"), gitdir.join("head-copy")).unwrap();
                std::os::unix::fs::symlink("head-copy", gitdir.join("HEAD")).unwrap();
            }
        }
    }
}

#[test]
fn gitdir_signature_by_layout() {
    const MUTATIONS: &[Damage] = &[
        Damage::Content("HEAD", "ref: heads/main\n"),
        Damage::Content("HEAD", "ref: \n"),
        Damage::Content("HEAD", "ref: refs/../heads/main\n"),
        Damage::Content("HEAD", "0123456789abcdef\n"),
        Damage::Content("HEAD", "ref: refs/heads/main\0\n"),
        Damage::Missing("HEAD"),
        Damage::Missing("objects"),
        Damage::Missing("refs"),
        Damage::Content("commondir", "missing\n"),
        Damage::Content("commondir", ".  \n"),
        Damage::Content("commondir", "\n"),
        #[cfg(unix)]
        Damage::HeadSymlink,
    ];
    for embedded in [false, true] {
        for damage in std::iter::once(None).chain(MUTATIONS.iter().copied().map(Some)) {
            let mut harness = Harness::new(Fixture::SubmoduleClean);
            harness.name = format!("embedded={embedded}, {damage:?}");
            let checkout = harness.repo.path().join("module");
            let mut gitdir = harness.repo.path().join(".git/modules/module");
            if embedded {
                let dot_git = checkout.join(".git");
                fs::remove_file(&dot_git).unwrap();
                fs::rename(gitdir, &dot_git).unwrap();
                gitdir = dot_git;
                let config = gitdir.join("config");
                let output = harness.git(&[
                    "config",
                    "--file",
                    config.to_str().unwrap(),
                    "--unset",
                    "core.worktree",
                ]);
                assert!(output.status.success(), "{output:?}");
            }
            let expect = if let Some(damage) = damage {
                damage.apply(&gitdir);
                Fallback
            } else {
                Native
            };
            assert_stdio(&harness, SUB_STATUS, expect);
            harness.cwd = checkout;
            assert_stdio(&harness, &["rev-parse", "HEAD"], expect);
        }
    }
}

#[test]
fn gitfile_spelling_by_path() {
    for (prefix, suffix, expect) in [
        ("gitdir: ", "\r\n", Native),
        ("gitdir: ", "  \n", Fallback),
        ("gitdir:", "\n", Fallback),
        ("gitdir:  ", "\n", Fallback),
        ("Gitdir: ", "\n", Fallback),
        ("gitdir: ", "\0\n", Fallback),
    ] {
        let mut harness = Harness::new(Fixture::SubmoduleClean);
        harness.name = format!("{prefix:?}, {suffix:?}");
        let checkout = harness.repo.path().join("module");
        fs::write(
            checkout.join(".git"),
            format!("{prefix}../.git/modules/module{suffix}"),
        )
        .unwrap();
        assert_stdio(&harness, SUB_STATUS, expect);
        harness.cwd = checkout;
        assert_stdio(&harness, &["rev-parse", "HEAD"], expect);
    }
}
