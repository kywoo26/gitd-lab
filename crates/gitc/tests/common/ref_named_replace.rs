//! Only refs below `refs/replace` replace an object, not one of that very
//! name. Git and gix differ over which of those is a ref.

use gitd_proto::form::Form;
use testkit::Fixture;

use super::{Expect, Harness, Lab};

const LATEST: &[&str] = &["log", "-1", "--format=%D"];

#[test]
fn a_loose_ref_leaves_what_an_empty_directory_does_not() {
    let lab = Lab::new(Harness::new(Fixture::AheadBehind), ".", ".git");
    lab.git(&["update-ref", "refs/replace", "HEAD"]);
    lab.assert(super::walks);
}

/// gix finds it, but does not decorate with it.
#[test]
fn a_packed_ref_leaves_logs_to_git() {
    let lab = Lab::new(Harness::new(Fixture::AheadBehind), ".", ".git");
    lab.git(&["update-ref", "refs/replace", "HEAD"]);
    lab.git(&["pack-refs", "--all", "--prune"]);
    assert!(!lab.dir.join("refs/replace").exists());
    lab.assert(|form| matches!(form, Form::Log(_)));
    lab.h.assert(LATEST, Expect::Fallback);
}

/// git looks for it in the common directory only.
#[test]
fn a_ref_of_a_linked_worktree_alone_leaves_logs_and_refs_to_git() {
    let lab = Lab::linked();
    lab.write("refs/replace", &(lab.id("HEAD") + "\n"));
    lab.assert(|form| matches!(form, Form::Log(_) | Form::ForEachRef(_)));
    lab.h.assert(LATEST, Expect::Fallback);
}

/// One to a file, and two git reads as a symbolic ref: to nothing, and to a
/// directory that holds something or not.
#[cfg(unix)]
#[test]
fn a_symlink_leaves_the_same_and_refs_to_git() {
    for (target, below) in [
        ("heads/main", None),
        ("refs/heads/main", None),
        ("refs/heads/main", Some("refs/refs/heads/main")),
        ("refs/heads/main", Some("refs/refs/heads/main/sub")),
    ] {
        let mut h = Harness::new(Fixture::AheadBehind);
        h.name = format!("{target} {below:?}");
        let lab = Lab::new(h, ".", ".git");
        if let Some(below) = below {
            std::fs::create_dir_all(lab.dir.join(below)).unwrap();
        }
        std::os::unix::fs::symlink(target, lab.dir.join("refs/replace")).unwrap();
        assert_eq!(lab.id("refs/replace"), lab.id("HEAD"));
        lab.assert(|form| super::walks(form) || matches!(form, Form::ForEachRef(_)));
    }
}
