//! Cross object selectors, path kinds and command modes against Git.
#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
#![expect(clippy::unwrap_used, reason = "fixture setup must succeed")]

mod common;
#[path = "common/object_states.rs"]
mod object_states;
#[path = "common/path_forms.rs"]
mod path_forms;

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
            ("./nested/binary", false, true),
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
            let leads = match suffix {
                "^{commit}" => commit,
                "^{tree}" => commit || rev == tree,
                _ => false,
            };
            let args = ["cat-file", "-e", &format!("{rev}{suffix}")];
            h.assert(&args, if leads { Native } else { Fallback });
        }
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_path_arguments_reach_git_intact() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};
    let h = Harness::new(Fixture::Clean);
    let path = OsStr::from_bytes(b"bad-\xff");
    std::fs::write(h.cwd.join(path), [0, 0xff]).unwrap();
    git(&h, &["add", "-A"]);
    git(&h, &["commit", "-qm", "path"]);
    let expr = OsStr::from_bytes(b"HEAD:bad-\xff");
    for args in [&["cat-file", "-e"][..], &["show"]] {
        let run = |program: &Path| h.command(program).args(args).arg(expr).output().unwrap();
        let expected = run(Path::new("git"));
        assert!(expected.status.success());
        testkit::assert_git_eq(
            ("gitc", expr),
            "non-UTF-8 path",
            args,
            &expected,
            &run(h.client),
        );
    }
}

#[test]
fn seeded_object_fragments_match_git() {
    let h = Harness::new(Fixture::Clean);
    let mut seed = 0x116c_afed_u32;
    let mut pick = |count: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed % count
    };
    let mut paths = Vec::new();
    for _ in 0..64 {
        let mut names = Vec::new();
        for _ in 0..pick(6) {
            names.push(["a", "b", "c"][pick(3) as usize]);
        }
        names.push("file.dat");
        let path = names.join("/");
        let file = h.cwd.join(&path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, path.as_bytes()).unwrap();
        paths.push(path);
    }
    git(&h, &["add", "-A"]);
    git(&h, &["commit", "-qm", "generated paths"]);
    let head = git(&h, &["rev-parse", "HEAD"]);
    for path in paths {
        let mut args = Vec::new();
        for _ in 0..pick(5) {
            args.push(["--no-pager", "--no-optional-locks"][pick(2) as usize]);
        }
        let rev = if pick(2) == 0 { "HEAD" } else { &head };
        let mode = pick(5);
        let missing = mode != 4 && pick(4) == 0;
        let expr = match mode {
            4 => format!("{rev}^{{commit}}"),
            _ if missing => format!("{rev}:{path}.missing"),
            _ => format!("{rev}:{path}"),
        };
        args.extend_from_slice(match mode {
            0 => &["cat-file", "-s"][..],
            1 => &["show", "--textconv"],
            2 => &["show"],
            _ => &["cat-file", "-e"],
        });
        args.push(&expr);
        h.assert(&args, if missing { Fallback } else { Native });
    }
}

#[test]
fn show_leaves_shallow_and_graft_resolution_to_git() {
    // A fallback after any data frame is rejected by the client exchange.
    let shallow = Harness::new(Fixture::Shallow);
    shallow.assert(&["show", "HEAD:tracked.txt"], Fallback);

    for (file, valid, code, diagnostic) in [
        ("shallow", false, 128, "fatal: bad shallow line: bad"),
        ("info/grafts", true, 0, "info/grafts is deprecated"),
        ("info/grafts", false, 0, "error: bad graft data: bad"),
    ] {
        let h = Harness::new(Fixture::Clean);
        let contents = if valid {
            git(&h, &["rev-parse", "HEAD"])
        } else {
            "bad".to_owned()
        };
        let path = h.cwd.join(".git").join(file);
        h.case.replace(format!("{file} {valid}"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents + "\n").unwrap();
        for args in [
            &["show", "HEAD:tracked.txt"][..],
            &["show", "--textconv", "HEAD:tracked.txt"],
        ] {
            let oracle = h.git(args);
            assert_eq!(oracle.status.code(), Some(code), "{file}: {oracle:?}");
            assert!(
                String::from_utf8_lossy(&oracle.stderr).contains(diagnostic),
                "{file}: {oracle:?}"
            );
            h.assert_route(args, Fallback, Some(oracle));
        }
    }
}
