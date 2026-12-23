//! Only refs below `refs/replace` replace an object, not one of that very
//! name. Git and gix differ over which of those is a ref, so what lists refs
//! or looks them up by name leaves it to git, and the rest stays native.

use gitd_proto::form::{self, Form};
use testkit::Fixture;

use super::{Expect, Harness, Lab};

const LATEST: &[&str] = &["log", "-1", "--format=%D"];

/// `refs` and `names` are the routes of `for-each-ref`, and of what looks two
/// revisions up by name.
fn check(lab: &Lab, refs: Expect, names: Expect) {
    for (form, argv) in form::examples() {
        let expected = match form {
            Form::Log(_) => Expect::Fallback,
            Form::ForEachRef(_) => refs,
            Form::RevList(_) | Form::MergeBase(_) => names,
            _ => Expect::Native,
        };
        lab.h.assert(argv, expected);
    }
    lab.h.assert(LATEST, Expect::Fallback);
}

#[test]
fn a_loose_ref_leaves_logs_and_names_to_git() {
    let lab = Lab::new(Harness::new(Fixture::AheadBehind), ".", ".git");
    lab.git(&["update-ref", "refs/replace", "HEAD"]);
    check(&lab, Expect::Native, Expect::Fallback);
}

#[test]
fn a_packed_ref_leaves_logs_to_git() {
    let lab = Lab::new(Harness::new(Fixture::AheadBehind), ".", ".git");
    lab.git(&["update-ref", "refs/replace", "HEAD"]);
    lab.git(&["pack-refs", "--all", "--prune"]);
    assert!(!lab.dir.join("refs/replace").exists());
    check(&lab, Expect::Native, Expect::Native);
}

/// One git reads through the file, and one it reads as a symbolic ref though
/// no such file exists.
#[cfg(unix)]
#[test]
fn a_symlink_leaves_logs_and_refs_to_git() {
    for target in ["heads/main", "refs/heads/main"] {
        let mut h = Harness::new(Fixture::AheadBehind);
        h.name = target.to_owned();
        let lab = Lab::new(h, ".", ".git");
        std::os::unix::fs::symlink(target, lab.dir.join("refs/replace")).unwrap();
        assert_eq!(lab.id("refs/replace"), lab.id("HEAD"));
        check(&lab, Expect::Fallback, Expect::Fallback);
        // git warns that this name is ambiguous.
        lab.git(&["branch", "replace"]);
        let above = ["merge-base", "--is-ancestor", "replace", "HEAD"];
        lab.h.assert(&above, Expect::Fallback);
        let count = ["rev-list", "--count", "replace..HEAD"];
        lab.h.assert(&count, Expect::Fallback);
    }
}

/// git looks for it in the common directory only.
#[test]
fn a_ref_of_a_linked_worktree_alone_leaves_logs_and_refs_to_git() {
    let lab = Lab::linked();
    lab.write("refs/replace", &(lab.id("HEAD") + "\n"));
    check(&lab, Expect::Fallback, Expect::Native);
}

/// gix does not read the file this condition includes (#252), so the setting
/// in it does not refuse the call.
#[test]
fn a_conditional_setting_of_a_linked_worktree_leaves_logs_to_git() {
    let lab = Lab::linked();
    let dir = lab.git(&["rev-parse", "--absolute-git-dir"]);
    lab.git(&["config", &format!("includeIf.gitdir:{dir}.path"), "extra"]);
    let settings = "[gitoxide \"objects\"]\nreplaceRefBase = refs/other/\n\
        [log]\nexcludeDecoration = refs/heads/main\n";
    lab.write("../../extra", settings);
    let read = lab.git(&["config", "--get", "gitoxide.objects.replaceRefBase"]);
    assert_eq!(read, "refs/other/");
    lab.git(&["update-ref", "refs/replace", "HEAD"]);
    lab.h.assert(LATEST, Expect::Fallback);
}
