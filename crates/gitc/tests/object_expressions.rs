//! Cross object selectors, path kinds and command modes against Git.
#![expect(clippy::unwrap_used, reason = "fixture setup must succeed")]

mod common;

use Expect::{Fallback, Native};
use common::{Expect, Harness};
use testkit::Fixture;

fn git(h: &Harness, args: &[&str]) -> String {
    let out = h.git(args);
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn generated_object_expressions_match_git() {
    let h = Harness::new(Fixture::Clean);
    let dir = h.cwd.join("nested");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("binary"), [0xff, 0, 13, 10]).unwrap();
    git(&h, &["add", "nested/binary"]);
    git(&h, &["commit", "-qm", "binary"]);
    let head = git(&h, &["rev-parse", "HEAD"]);
    let blob = git(&h, &["rev-parse", "HEAD:nested/binary"]);
    let tree = git(&h, &["rev-parse", "HEAD^{tree}"]);
    for (rev, commit) in [
        ("HEAD", true),
        (head.as_str(), true),
        (blob.as_str(), false),
        (tree.as_str(), false),
        ("HEAD~0", false),
        ("does-not-exist", false),
    ] {
        for (path, exists, display) in [
            ("nested/binary", true, true),
            ("nested", true, false),
            ("nested/absent", false, false),
            ("./nested/binary", false, false),
        ] {
            let expr = format!("{rev}:{path}");
            for (args, direct) in [
                (vec!["cat-file", "-e", &expr], exists),
                (vec!["show", &expr], display),
            ] {
                h.assert(&args, if commit && direct { Native } else { Fallback });
            }
        }
        for suffix in ["^{commit}", "^{tree}", "^{}"] {
            h.assert(
                &["cat-file", "-e", &format!("{rev}{suffix}")],
                if commit && suffix == "^{commit}" {
                    Native
                } else {
                    Fallback
                },
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_path_arguments_reach_git_intact() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let h = Harness::new(Fixture::Clean);
    let path = OsStr::from_bytes(b"bad-\xff");
    std::fs::write(h.cwd.join(path), [0, 0xff]).unwrap();
    git(&h, &["add", "-A"]);
    git(&h, &["commit", "-qm", "path"]);
    for args in [&["cat-file", "-e"][..], &["show"]] {
        let run = |program| {
            h.command(program)
                .args(args)
                .arg(OsStr::from_bytes(b"HEAD:bad-\xff"))
                .output()
                .unwrap()
        };
        let expected = run("git");
        assert!(expected.status.success());
        testkit::assert_git_eq(
            "non-UTF-8 path",
            args,
            &expected,
            &run(env!("CARGO_BIN_EXE_gitc")),
        );
    }
}
