//! The same loose entry can be a conflict for one command but not another.

use std::fs;
use std::path::PathBuf;

use super::{Expect, Fallback, Fixture, Harness, Native};

fn git(h: &Harness, args: &[&str]) -> String {
    let out = h.git(args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

const SYMBOLIC: &[&str] = &["symbolic-ref", "--quiet", "--short", "HEAD"];

fn check(h: &Harness, branch: &str, [revision, symbolic, names]: [Expect; 3]) {
    check_others(h, branch, [revision, names]);
    h.assert(SYMBOLIC, symbolic);
}

fn check_others(h: &Harness, branch: &str, [revision, names]: [Expect; 2]) {
    h.assert(&["log", "-1", "--format=%H", branch, "--"], revision);
    h.assert(
        &["rev-list", "--count", &format!("HEAD..{branch}")],
        revision,
    );
    h.assert(
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        names,
    );
}

#[test]
fn root_entries_and_remote_head() {
    for fixture in [Fixture::Clean, Fixture::LinkedWorktree] {
        let h = Harness::new(fixture);
        let branch = git(&h, &["symbolic-ref", "--short", "HEAD"]);
        let id = git(&h, &["rev-parse", "HEAD"]);
        let common = git(
            &h,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        let current = git(&h, &["rev-parse", "--absolute-git-dir"]);
        for root in std::iter::once(&common).chain((current != common).then_some(&current)) {
            // Git looks for names that are not all capitals in the common
            // directory only.
            let read = if *root == common { Fallback } else { Native };
            let oid_path = PathBuf::from(root).join(&id);
            let check_id = |route| {
                h.assert(&["log", "-1", "--format=%H", &id, "--"], route);
                h.assert(&["cat-file", "-e", &format!("{id}^{{commit}}")], route);
                h.assert(&["rev-list", "--count", &format!("HEAD..{id}")], route);
            };
            h.case.replace(format!("directory {oid_path:?}"));
            fs::create_dir(&oid_path).unwrap();
            check_id(Native);
            fs::remove_dir(&oid_path).unwrap();
            h.case.replace(format!("file {oid_path:?}"));
            fs::write(&oid_path, format!("{id}\n")).unwrap();
            check_id(read);
            fs::remove_file(&oid_path).unwrap();

            let path = PathBuf::from(root).join(&branch);
            h.case.replace(format!("directory {path:?}"));
            fs::create_dir(&path).unwrap();
            check(&h, &branch, [Native; 3]);
            fs::remove_dir(&path).unwrap();
            h.case.replace(format!("file {path:?}"));
            fs::write(&path, format!("{id}\n")).unwrap();
            check(&h, &branch, [read, read, Fallback]);
            fs::remove_file(&path).unwrap();
            #[cfg(unix)]
            {
                h.case.replace(format!("dangling symlink {path:?}"));
                std::os::unix::fs::symlink("missing", &path).unwrap();
                check(&h, &branch, [read, read, Fallback]);
                fs::remove_file(&path).unwrap();
            }
        }
        h.case.replace("unambiguous".into());
        check(&h, &branch, [Native; 3]);
        let remote = format!("refs/remotes/{branch}/HEAD");
        git(&h, &["update-ref", &remote, "HEAD"]);
        for packed in [false, true] {
            if packed {
                git(&h, &["pack-refs", "--all"]);
            }
            h.case.replace(format!("remote HEAD packed={packed}"));
            check(&h, &branch, [Fallback, Fallback, Native]);
        }
    }
}

#[test]
fn entries_under_refs() {
    let h = Harness::new(Fixture::Clean);
    let tag = h.cwd.join(".git/refs/tags/main");
    h.case.replace("directory".into());
    fs::create_dir(&tag).unwrap();
    check(&h, "main", [Native; 3]);
    fs::remove_dir(&tag).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        h.case.replace("dangling symlink".into());
        symlink("refs/heads/none", &tag).unwrap();
        check_others(&h, "main", [Fallback; 2]);
        // Git prints what is left in the buffer of the name, into which it
        // has read the link (`sb_refname`), so there is nothing to compare.
        let answer = h.exchange(h.connect(), &h.request(SYMBOLIC));
        assert!(answer.stdout.is_empty(), "{:?}", h.context());
        fs::remove_file(&tag).unwrap();
        h.case.replace("branch is a symlink".into());
        symlink("main", h.cwd.join(".git/refs/heads/alias")).unwrap();
        h.assert(&["log", "-1", "--format=%H", "alias", "--"], Native);
        h.assert(&["rev-list", "--count", "HEAD..alias"], Native);
    }
}

#[test]
fn intermediate_file_or_directory_and_private_ref() {
    for fixture in [Fixture::Clean, Fixture::LinkedWorktree] {
        let h = Harness::new(fixture);
        let name = "worktree/topic";
        git(&h, &["branch", "-m", name]);
        if matches!(fixture, Fixture::LinkedWorktree) {
            // Git looks up the unprefixed worktree/topic in the common dir.
            let common = PathBuf::from(git(
                &h,
                &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            ));
            let parent = common.join("worktree");
            h.case.replace("common intermediate file".into());
            fs::write(&parent, "file").unwrap();
            check(&h, name, [Native; 3]);
            fs::remove_file(&parent).unwrap();
            h.case.replace("common intermediate directory".into());
            fs::create_dir(&parent).unwrap();
            check(&h, name, [Native; 3]);
            h.case.replace("invalid common root ref".into());
            fs::write(common.join(name), "invalid\n").unwrap();
            check(&h, name, [Fallback; 3]);
            fs::remove_file(common.join(name)).unwrap();
            fs::remove_dir(&parent).unwrap();
        }
        let parent = PathBuf::from(git(&h, &["rev-parse", "--absolute-git-dir"])).join("worktree");
        h.case.replace("intermediate file".into());
        fs::write(&parent, "file").unwrap();
        check(&h, name, [Native; 3]);
        fs::remove_file(&parent).unwrap();
        h.case.replace("intermediate directory".into());
        fs::create_dir(&parent).unwrap();
        check(&h, name, [Native; 3]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let original = parent.metadata().unwrap().permissions();
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o600)).unwrap();
            // Privileged users can still traverse this directory.
            let error = parent.join("topic").symlink_metadata().unwrap_err();
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                h.case.replace("no traversal permission".into());
                let read = if matches!(fixture, Fixture::Clean) {
                    Fallback
                } else {
                    Native
                };
                check(&h, name, [read, read, Fallback]);
            } else {
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
            }
            fs::set_permissions(&parent, original).unwrap();
        }
        h.case.replace("private ref".into());
        git(&h, &["update-ref", "refs/worktree/topic", "HEAD"]);
        check(&h, name, [Fallback, Fallback, Native]);
    }
}
