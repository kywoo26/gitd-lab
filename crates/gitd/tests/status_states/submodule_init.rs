//! Initialization done by Git before it can skip a worktree or an untracked walk.
use std::fs;

use super::DIFF;
use super::lab::Lab;

const FORMS: &[&[&str]] = &[
    &["status", "--porcelain=v2", "-b"],
    &[
        "--no-optional-locks",
        "status",
        "--untracked-files=all",
        "--branch",
        "--porcelain=2",
        "-z",
    ],
    &["status", "--porcelain=v2", "-uno"],
    &["status", "-z", "-uall"],
    DIFF,
];

fn checkout() -> Lab {
    let mut lab = Lab::new();
    lab.fresh();
    let source = lab.repo.to_str().unwrap();
    lab.ok(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        source,
        "module",
    ]);
    lab.commit("module");
    lab
}

#[test]
fn ignore_spelling_in_an_uninitialized_gitlink() {
    for nested in [false, true] {
        let mut lab = checkout();
        let (cwd, name, config) = if nested {
            let source = lab.repo.to_str().unwrap();
            lab.ok(&[
                "-C",
                "module",
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                source,
                "inner",
            ]);
            lab.ok(&[
                "-C",
                "module",
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                "inner",
            ]);
            lab.ok(&["add", "module"]);
            lab.commit("nested");
            ("module", "inner", ".git/modules/module/config")
        } else {
            (".", "module", ".git/config")
        };
        lab.ok(&["-C", cwd, "submodule", "deinit", "-q", "-f", name]);
        for path in [lab.path(config), lab.path(cwd).join(".gitmodules")] {
            let original = fs::read_to_string(&path).unwrap();
            for value in [
                "none",
                "untracked",
                "dirty",
                "all",
                "NONE",
                "Untracked",
                "DIRTY",
                "ALL",
                "bogus",
                "",
                "<implicit>",
            ] {
                let assignment = if value == "<implicit>" {
                    String::new()
                } else {
                    format!(" = {value}")
                };
                fs::write(
                    &path,
                    format!("{original}\n[submodule \"{name}\"]\n ignore{assignment}\n"),
                )
                .unwrap();
                for args in FORMS {
                    let git = lab.git_asked(args);
                    let actual = lab.ask(args);
                    let valid = ["none", "untracked", "dirty", "all"].contains(&value);
                    if valid {
                        assert!(git.status.success() && git.stderr.is_empty());
                        testkit::record_comparison(
                            "stdio",
                            (nested, path.strip_prefix(&lab.repo).unwrap(), value),
                            args,
                        );
                        assert_eq!(actual, Some(git.stdout), "{path:?} {value:?} {args:?}");
                    } else {
                        assert_eq!(actual, None, "{path:?} {value:?} {args:?}");
                    }
                }
            }
            fs::write(path, original).unwrap();
        }
    }
}

#[test]
fn child_status_initializes_standard_excludes_even_with_uno() {
    for source in ["info", "core", "user"] {
        let mut lab = checkout();
        let path = match source {
            "info" => lab.path(".git/modules/module/info/exclude"),
            "user" => lab.outside().join("home/.config/git/ignore"),
            _ => {
                let path = lab.outside().join("excludes");
                lab.ok(&[
                    "-C",
                    "module",
                    "config",
                    "core.excludesFile",
                    path.to_str().unwrap(),
                ]);
                path
            }
        };
        if path.is_file() {
            fs::remove_file(&path).unwrap();
        }
        fs::create_dir_all(path).unwrap();
        // With default config, diff's child is already a status -uno.
        assert_eq!(lab.ask(DIFF), None);
        lab.ok(&["-C", "module", "config", "status.showUntrackedFiles", "no"]);
        for args in FORMS {
            assert_eq!(lab.ask(args), None, "{source}, {args:?}");
        }
    }
}

#[test]
fn child_status_never_executes_configured_programs() {
    for fsmonitor in [false, true] {
        let mut lab = checkout();
        if fsmonitor {
            // Only Git's shell opens the executable for writing. A child forked
            // by another test can inherit even a CLOEXEC fd until exec, causing
            // ETXTBSY when Git tries to run the monitor.
            let script = b"#!/bin/sh\necho ran > ran\n";
            fs::write(lab.path(".git/monitor.in"), script).unwrap();
            lab.ok(&[
                "-c",
                "alias.make-monitor=!cat .git/monitor.in >module/monitor",
                "make-monitor",
            ]);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(
                    lab.path("module/monitor"),
                    fs::Permissions::from_mode(0o755),
                )
                .unwrap();
            }
            lab.ok(&["-C", "module", "config", "core.fsmonitor", "./monitor"]);
        } else {
            lab.write("module/.gitattributes", b"a.txt filter=test\n");
            lab.ok(&[
                "-C",
                "module",
                "config",
                "filter.test.clean",
                "echo ran > ran; cat",
            ]);
            lab.write("module/a.txt", b"ALPHA\n");
        }
        for args in FORMS {
            assert_eq!(lab.ask(args), None);
            assert!(
                !lab.path("module/ran").exists(),
                "{args:?}, fsmonitor={fsmonitor}"
            );
        }
        // Exercise the program with Git to verify the marker can detect it.
        lab.git_asked(&["status", "--porcelain=v2"]);
        assert!(lab.path("module/ran").exists(), "fsmonitor={fsmonitor}");
    }
}

#[cfg(windows)]
#[test]
fn child_status_checks_windows_link_stat() {
    let mut lab = checkout();
    lab.ok(&["-C", "module", "config", "core.symlinks", "false"]);
    lab.write("module/link", b"a.txt");
    let blob = lab.git(&["-C", "module", "hash-object", "-w", "link"]);
    assert!(blob.status.success());
    let oid = std::str::from_utf8(&blob.stdout).unwrap().trim();
    lab.ok(&[
        "-C",
        "module",
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("120000,{oid},link"),
    ]);
    lab.ok(&[
        "-C",
        "module",
        "update-index",
        "--refresh",
        "--force-write-index",
    ]);
    let index = fs::File::options()
        .write(true)
        .open(lab.path(".git/modules/module/index"))
        .unwrap();
    index
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(index);
    let args = ["status", "--porcelain=v2", "-uno"];
    let expected = lab.git(&args);
    assert!(expected.status.success() && expected.stderr.is_empty());
    testkit::record_comparison("stdio", "link", &args);
    assert_eq!(lab.ask(&args), Some(expected.stdout));
    fs::remove_file(lab.path("module/link")).unwrap();
    assert_eq!(lab.ask(&args), None, "missing link inside submodule");
}
