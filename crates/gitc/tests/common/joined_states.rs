//! Repositories without a replaced object, but with something that leaves
//! these calls to git, joined by a ref or a setting that git and gix read
//! differently (#251, #252, #253). An answer could not show the latter.

use std::fs;

use testkit::Fixture;

use super::{Expect, Harness, Lab};

const LATEST: &[&str] = &["log", "-1", "--format=%D"];
const UPPER: &str = "upper-case parent";

type State = (&'static str, fn(&Lab));

const STATES: &[State] = &[
    ("ref named as the replace directory", |lab| {
        lab.git(&["update-ref", "refs/replace", "HEAD"]);
    }),
    ("directory in the replace directory", |lab| {
        fs::create_dir_all(lab.dir.join("refs/replace/more")).unwrap();
    }),
    ("lock left in the replace directory", |lab| {
        lab.write(&format!("refs/replace/{}.lock", lab.id("HEAD")), "");
    }),
    ("directory with a name git skips", |lab| {
        let own = lab.git(&["rev-parse", "--absolute-git-dir"]);
        fs::create_dir_all(format!("{own}/refs/replace/dir.lock")).unwrap();
    }),
    (UPPER, |lab| {
        lab.commit(&format!("parent {}\n", lab.id("HEAD").to_uppercase()));
    }),
];

/// gix does not read a file included for the directory of a linked worktree.
#[test]
fn a_setting_gix_misses_changes_no_answer() {
    for &(state, set) in STATES {
        let mut h = Harness::new(Fixture::LinkedWorktree);
        h.name = state.to_owned();
        let lab = Lab::new(h, ".", "../repo/.git");
        let own = lab.git(&["rev-parse", "--absolute-git-dir"]);
        lab.git(&["config", &format!("includeIf.gitdir:{own}.path"), "extra"]);
        let settings = "[diff]\norderFile = order.txt\n[core]\nquotePath = false\n\
            [log]\nexcludeDecoration = refs/heads/main\n";
        lab.write("extra", settings);
        assert_eq!(lab.git(&["config", "diff.orderFile"]), "order.txt");
        lab.git(&["update-ref", "refs/heads/main", "HEAD"]);
        lab.git(&["branch", "-q", "--set-upstream-to=main"]);
        for (name, text) in [("order.txt", "b\na\n"), ("a", ""), ("b", ""), ("한글", "")] {
            fs::write(lab.h.cwd.join(name), text).unwrap();
        }
        lab.git(&["add", "a", "b", "한글"]);
        set(&lab);
        let base = ["diff", "--cached", "--name-only", "HEAD", "--"];
        lab.h.assert(&base, Expect::Fallback);
        lab.h.assert(LATEST, Expect::Fallback);
        if state == UPPER {
            let ahead = ["status", "--porcelain=v2", "-b"];
            lab.h.assert(&ahead, Expect::Fallback);
        }
    }
}

/// gix passes over the branch `alias`, and does not see that the tag `x` is
/// one: it leads to a directory, and git reads it as a symbolic ref.
#[cfg(unix)]
#[test]
fn a_ref_that_is_a_symlink_changes_no_answer() {
    use std::os::unix::fs::symlink;

    let link: State = ("replace directory as such a symlink", |lab| {
        fs::create_dir_all(lab.dir.join("refs/refs/heads/main/sub")).unwrap();
        symlink("refs/heads/main", lab.dir.join("refs/replace")).unwrap();
    });
    for &(state, set) in STATES.iter().chain([&link]) {
        let mut h = Harness::new(Fixture::AheadBehind);
        h.name = state.to_owned();
        let lab = Lab::new(h, ".", ".git");
        symlink("main", lab.dir.join("refs/heads/alias")).unwrap();
        fs::create_dir_all(lab.dir.join("refs/tags/refs/heads/main")).unwrap();
        symlink("refs/heads/main", lab.dir.join("refs/tags/x")).unwrap();
        for branch in ["refs/heads/x", "refs/heads/replace"] {
            lab.git(&["update-ref", branch, "HEAD~1"]);
        }
        set(&lab);
        lab.h.assert(LATEST, Expect::Fallback);
        for name in ["x", "replace"] {
            let range = format!("{name}..main");
            for argv in [
                &["rev-list", "--count", &range][..],
                &["merge-base", "--is-ancestor", "main", name],
                &["log", "--format=%H", &range, "--"],
            ] {
                lab.h.assert(argv, Expect::Fallback);
            }
        }
    }
}

/// git names the module after the branch `alias`, which gix passes over.
#[cfg(unix)]
#[test]
fn a_symlink_in_a_submodule_changes_no_name() {
    let h = Harness::new(Fixture::SubmoduleClean);
    let lab = Lab::new(h, "module", ".git/modules/module");
    drop(fs::remove_dir_all(lab.dir.join("info")));
    lab.write("info", "");
    std::os::unix::fs::symlink("main", lab.dir.join("refs/heads/alias")).unwrap();
    lab.h.assert(&["submodule", "status"], Expect::Fallback);
}
