//! Commits git reads though it would not write them so. What follows parents
//! or reads the whole commit leaves them to git, and what only needs the tree
//! goes on.

use gitd_proto::form::{Atom, Form};
use testkit::Fixture;

use super::{Expect, Harness, Lab, walks};

const COMMIT: &[&str] = &["cat-file", "-e", "HEAD^{commit}"];

/// HEAD, ahead of its upstream, written another way. `peel` is the route of
/// what checks the commit but does not follow it.
fn check(name: &str, respell: fn(&str) -> String, peel: Expect, tree: Expect) {
    let mut h = Harness::new(Fixture::AheadBehind);
    name.clone_into(&mut h.name);
    let lab = Lab::new(h, ".", ".git");
    let raw = lab.git(&["cat-file", "commit", "HEAD"]) + "\n";
    assert_ne!(respell(&raw), raw);
    lab.raw_commit(&respell(&raw));
    lab.assert(|form| match form {
        Form::Status(status) => status.branch,
        Form::ForEachRef(refs) if refs.atoms.contains(&Atom::Track) => true,
        Form::ForEachRef(_) => peel == Expect::Fallback,
        Form::CatFile(_) | Form::Show(_) | Form::LsTree(_) => tree == Expect::Fallback,
        _ => walks(form),
    });
    lab.h.assert(COMMIT, peel);
}

/// With the ID that first follows `key` in upper case.
fn upper(raw: &str, key: &str) -> String {
    let id = raw.split(key).nth(1).unwrap().get(..40).unwrap();
    raw.replacen(id, &id.to_uppercase(), 1)
}

#[test]
fn upper_case_ids_are_left_to_git_where_they_are_followed() {
    let (parent, tree) = (
        |raw: &str| upper(raw, "parent "),
        |raw: &str| upper(raw, "tree "),
    );
    check("parent", parent, Expect::Native, Expect::Native);
    check("tree", tree, Expect::Native, Expect::Fallback);
}

#[test]
fn authors_and_dates_git_puts_up_with_are_left_to_git() {
    let author = |raw: &str| {
        let lines = raw.split_inclusive('\n');
        lines.filter(|line| !line.starts_with("author ")).collect()
    };
    check("no author", author, Expect::Fallback, Expect::Native);
    let writer = |raw: &str| raw.replacen("\nauthor ", "\nwriter ", 1);
    check(
        "another line for the author",
        writer,
        Expect::Fallback,
        Expect::Native,
    );
    let date = |raw: &str| raw.replace("> ", ">  ");
    check(
        "two spaces before a date",
        date,
        Expect::Native,
        Expect::Native,
    );
}

/// From above it, no call follows the parents.
#[test]
fn a_submodule_with_an_upper_case_parent_stays_native() {
    let h = Harness::new(Fixture::SubmoduleClean);
    let lab = Lab::new(h, "module", ".git/modules/module");
    lab.commit(&format!("parent {}\n", lab.id("HEAD").to_uppercase()));
    lab.assert(|_| false);
}
