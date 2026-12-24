//! Every example form against repositories whose objects git does not read as
//! they were written, or complains of. A new form or state joins every other.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::{fs, str};

use gitd_proto::form::{self, Form};
use testkit::Fixture;

use super::common::{Expect, Harness};
use super::git;

mod commit_spelling;
mod joined_states;
mod ref_named_replace;

/// What a state leaves to git. Each kind includes the ones before it.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Left {
    Nothing,
    /// The forms that go on only without anything in `refs/replace`.
    Walks,
    /// The others a shallow file concerns.
    History,
    /// And the others that read HEAD's commit.
    Head,
    /// And the comparison of files that changed in the work tree.
    Files,
    /// And those that read no object.
    All,
}
use Left::{All, Files, Head, History, Nothing, Walks};

/// Those that follow parents or compare with a base.
fn walks(form: &Form) -> bool {
    use Form::{DiffNames, Log, MergeBase, RevList};
    matches!(form, Log(_) | MergeBase(_) | RevList(_) | DiffNames(_))
}

fn route(form: &Form, left: Left) -> Expect {
    let since = match form {
        Form::RevParseRev(_)
        | Form::RevParse(_)
        | Form::SymbolicRef
        | Form::ConfigGet(_)
        | Form::LsFilesStage(_)
        | Form::LsFilesOthers(_)
        | Form::SubmoduleStatus => All,
        Form::DiffNameStatus => Files,
        Form::CatFile(_) | Form::LsTree(_) => Head,
        Form::Status(status) if !status.branch => Head,
        Form::Status(_) | Form::Show(_) | Form::ForEachRef(_) => History,
        Form::Log(_) | Form::MergeBase(_) | Form::RevList(_) | Form::DiffNames(_) => Walks,
    };
    if left >= since {
        Expect::Fallback
    } else {
        Expect::Native
    }
}

/// The same for a state of the submodule `module`, seen from above it.
fn route_above(form: &Form, left: Left) -> Expect {
    match form {
        Form::Status(_) | Form::SubmoduleStatus | Form::DiffNameStatus if left >= Head => {
            Expect::Fallback
        }
        _ => Expect::Native,
    }
}

/// The repository a state is put in.
struct Lab {
    h: Harness,
    /// Its work tree, below the caller's.
    at: &'static str,
    dir: PathBuf,
}

impl Lab {
    /// Git for Windows sets `core.autocrlf` for the whole system. With it git
    /// compares a file as new as the index through its blob, so whether a call
    /// reads objects would depend on the clock.
    fn new(h: Harness, at: &'static str, dir: &str) -> Self {
        git(&h, &["config", "core.autocrlf", "false"]);
        let dir = h.cwd.join(dir);
        Self { h, at, dir }
    }

    /// A linked worktree, with its own directory.
    fn linked() -> Self {
        let h = Harness::new(Fixture::LinkedWorktree);
        let lab = Self::new(h, ".", "../repo/.git/worktrees/linked");
        // Checked out before the setting, perhaps with CRLF.
        fs::remove_file(lab.h.cwd.join("tracked.txt")).unwrap();
        lab.git(&["checkout", "--", "tracked.txt"]);
        lab
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.h, &[&["-C", self.at], args].concat())
    }

    fn id(&self, name: &str) -> String {
        self.git(&["rev-parse", name])
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn object(&self, kind: &str, text: &str) -> String {
        let raw = self.write("raw", text);
        let args = ["hash-object", "-t", kind, "-w", "--literally"];
        self.git(&[&args[..], &[raw.to_str().unwrap()]].concat())
    }

    /// HEAD at a commit of its tree with these `parent` lines.
    fn commit(&self, parents: &str) {
        let (tree, who) = (self.id("HEAD^{tree}"), "A <a@example.com> 1700000000 +0000");
        self.raw_commit(&format!(
            "tree {tree}\n{parents}author {who}\ncommitter {who}\n\nodd\n"
        ));
    }

    fn raw_commit(&self, raw: &str) {
        let branch = self.git(&["symbolic-ref", "HEAD"]);
        self.write(&branch, &(self.object("commit", raw) + "\n"));
    }

    /// Asks every example form, of which `left` are git's.
    fn assert(&self, left: impl Fn(&Form) -> bool) {
        for (form, argv) in form::examples() {
            let git = left(&form);
            let expected = if git {
                Expect::Fallback
            } else {
                Expect::Native
            };
            self.h.assert(argv, expected);
        }
    }

    /// Another object for git to read in place of `name`, as the ref with
    /// its id in the directory `refs`.
    fn replace(&self, name: &str, refs: &str) -> PathBuf {
        let new = match name {
            "HEAD" => self.git(&["commit-tree", EMPTY_TREE, "-m", "other"]),
            "HEAD^{tree}" => EMPTY_TREE.to_owned(),
            _ => self.object("blob", OTHER),
        };
        self.write(&format!("{refs}/{}", self.id(name)), &(new + "\n"))
    }

    #[cfg(unix)]
    fn replace_by_link(&self, name: &str) {
        let target = self.replace(name, "elsewhere");
        let refs = self.dir.join("refs/replace");
        fs::create_dir(&refs).unwrap();
        std::os::unix::fs::symlink(&target, refs.join(target.file_name().unwrap())).unwrap();
    }
}

const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const OTHER: &str = "other content\n";

type State = (&'static str, Left, fn(&Lab));

const HEALTHY: &[State] = &[
    ("clean", Nothing, |_| {}),
    ("commit graph", Nothing, |lab| {
        lab.git(&["commit-graph", "write", "--reachable"]);
    }),
    ("empty replace directory", Nothing, |lab| {
        fs::create_dir(lab.dir.join("refs/replace")).unwrap();
    }),
    ("directory in the replace directory", Walks, |lab| {
        fs::create_dir_all(lab.dir.join("refs/replace/more")).unwrap();
    }),
    ("lock left in the replace directory", Walks, |lab| {
        let left = lab.replace("HEAD", "refs/replace");
        fs::rename(&left, left.with_extension("lock")).unwrap();
        lab.write("refs/replace/.hidden", "x");
    }),
    ("shallow", History, |lab| {
        lab.write("shallow", &(lab.id("HEAD") + "\n"));
    }),
];

const REPLACED: &[State] = &[
    ("blob", Files, |lab| {
        lab.replace("HEAD:tracked.txt", "refs/replace");
        // git reads the same for the index, and drops the file from a diff.
        fs::write(lab.h.cwd.join(lab.at).join("tracked.txt"), OTHER).unwrap();
    }),
    ("tree, packed", Head, |lab| {
        let loose = lab.replace("HEAD^{tree}", "refs/replace");
        lab.git(&["pack-refs", "--all", "--prune"]);
        assert!(!loose.exists());
    }),
    ("commit, one directory down", Head, |lab| {
        lab.replace("HEAD", "refs/replace/more");
    }),
    ("name that is no id", Head, |lab| {
        lab.write("refs/replace/not-an-id", &(lab.id("HEAD") + "\n"));
    }),
    ("directory named as a lock", Head, |lab| {
        fs::create_dir_all(lab.dir.join("refs/replace/dir.lock")).unwrap();
    }),
    ("hidden directory, one down", Head, |lab| {
        fs::create_dir_all(lab.dir.join("refs/replace/more/.left")).unwrap();
    }),
    ("broken value", Head, |lab| {
        fs::write(lab.replace("HEAD", "refs/replace"), "garbage\n").unwrap();
    }),
    ("grafts", Head, |lab| {
        lab.write("info/grafts", &(lab.id("HEAD") + "\n"));
    }),
];

/// Settings git passes over and gix follows, where that tells them apart.
const GIX_SETTINGS: &[State] = &[
    ("replaceRefBase", All, |lab| {
        lab.replace("HEAD", "refs/other");
        lab.git(&["config", "gitoxide.objects.replaceRefBase", "refs/other/"]);
    }),
    ("indexFile", All, |lab| {
        let index = lab.dir.join("other-index");
        fs::copy(lab.dir.join("index"), &index).unwrap();
        lab.git(&["rm", "-q", "--cached", "tracked.txt"]);
        let index = index.to_str().unwrap();
        lab.git(&["config", "gitoxide.core.indexFile", index]);
    }),
    ("refsNamespace", All, |lab| {
        let other = lab.git(&["commit-tree", EMPTY_TREE, "-m", "other"]);
        lab.git(&["update-ref", "refs/namespaces/x/refs/heads/main", &other]);
        lab.git(&["config", "gitoxide.core.refsNamespace", "x"]);
    }),
    ("parsePrecious", All, |lab| {
        let work = lab.h.cwd.join(lab.at);
        fs::write(work.join(".gitignore"), "$x\n").unwrap();
        fs::write(work.join("x"), "").unwrap();
        lab.git(&["config", "gitoxide.parsePrecious", "true"]);
    }),
];

#[cfg(unix)]
const LINKED: &[State] = &[
    ("symlink for a blob", Head, |lab| {
        lab.replace_by_link("HEAD:tracked.txt");
    }),
    ("symlink for a tree", Head, |lab| {
        lab.replace_by_link("HEAD^{tree}");
    }),
    ("symlink for a commit", Head, |lab| {
        lab.replace_by_link("HEAD");
    }),
    // Windows reports what is below a file as missing.
    ("file in place of info", Head, |lab| {
        drop(fs::remove_dir_all(lab.dir.join("info")));
        lab.write("info", "");
    }),
    ("symlink to a file in place of info", Head, |lab| {
        drop(fs::remove_dir_all(lab.dir.join("info")));
        lab.write("elsewhere", "");
        std::os::unix::fs::symlink("elsewhere", lab.dir.join("info")).unwrap();
    }),
    (
        "symlink below a file in place of the replace directory",
        Head,
        |lab| {
            std::os::unix::fs::symlink("../config/child", lab.dir.join("refs/replace")).unwrap();
        },
    ),
    ("symlinked directory", Head, |lab| {
        lab.replace("HEAD", "elsewhere");
        std::os::unix::fs::symlink("../elsewhere", lab.dir.join("refs/replace")).unwrap();
    }),
];

const HEADERS: &[State] = &[
    ("own tree as a parent", Head, |lab| {
        lab.commit(&format!("parent {}\n", lab.id("HEAD^{tree}")));
    }),
    ("short parent", Head, |lab| lab.commit("parent 1234\n")),
    ("no parents", Nothing, |lab| lab.commit("")),
];

/// Both in the caller's repository and in a submodule of it. Names every
/// call that went wrong.
fn check(states: &[State]) {
    let mut wrong = Vec::new();
    for &(name, left, set) in states {
        for (fixture, at, dir) in [
            (Fixture::AheadBehind, ".", ".git"),
            (Fixture::SubmoduleClean, "module", ".git/modules/module"),
        ] {
            let mut h = Harness::new(fixture);
            h.name = format!("{name} in {at}");
            let lab = Lab::new(h, at, dir);
            set(&lab);
            for (form, argv) in form::examples() {
                let expected = if at == "." { route } else { route_above }(&form, left);
                let assert = AssertUnwindSafe(|| lab.h.assert(argv, expected));
                if catch_unwind(assert).is_err() {
                    wrong.push(format!("{}: {argv:?}", lab.h.name));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn healthy_and_shallow_repositories_stay_native() {
    check(HEALTHY);
}

#[test]
fn replace_refs_and_grafts_are_left_to_git() {
    check(REPLACED);
}

#[test]
fn settings_only_gix_follows_are_left_to_git() {
    check(GIX_SETTINGS);
}

#[cfg(unix)]
#[test]
fn symlinked_replace_refs_are_left_to_git() {
    check(LINKED);
}

#[test]
fn commit_headers_git_refuses_are_left_to_git() {
    check(HEADERS);
}

/// git reads the common directory only, while gix also replaces objects by
/// what the worktree's own directory holds.
#[test]
fn replace_refs_of_a_linked_worktree_alone_are_left_to_git() {
    let lab = Lab::linked();
    lab.replace("HEAD", "refs/replace");
    lab.assert(|form| route(form, Head) == Expect::Fallback);
}

/// Windows reports what is below a file as missing.
#[cfg(unix)]
#[test]
fn a_file_in_place_of_the_refs_of_a_linked_worktree_is_left_to_git() {
    let lab = Lab::linked();
    drop(fs::remove_dir_all(lab.dir.join("refs")));
    lab.write("refs", "");
    let argv = &["cat-file", "-s", "HEAD:tracked.txt"];
    lab.h.assert(argv, Expect::Fallback);
}

/// With the commit of another branch for a tree and no author, at HEAD or
/// above it. git finds refs beside it and still gives the module no name.
#[test]
fn a_submodule_at_a_malformed_commit_is_left_to_git() {
    for parent in [false, true] {
        let mut h = Harness::new(Fixture::SubmoduleClean);
        h.name = format!("malformed parent {parent}");
        let lab = Lab::new(h, "module", ".git/modules/module");
        lab.git(&["branch", "other"]);
        let bad = lab.object("commit", &format!("tree {}\n\nodd\n", lab.id("HEAD")));
        if parent {
            lab.commit(&format!("parent {bad}\n"));
            // Without a ref to HEAD, git walks up to find one.
            lab.git(&["checkout", "-q", "--detach"]);
            lab.git(&["update-ref", "-d", "refs/heads/main"]);
        } else {
            lab.write("refs/heads/main", &(bad + "\n"));
        }
        lab.h.assert(&["submodule", "status"], Expect::Fallback);
    }
}
