use std::process::Command;
use std::{fs, io};

use testkit::{Fixture, Repo};

const MODES: [Option<&str>; 2] = [None, Some("GIT_LITERAL_PATHSPECS")];

fn fixture() -> io::Result<Repo> {
    let repo = Repo::new(Fixture::Clean)?;
    // typos가 인덱스에서 꺼낸 .scratch/ 사본은 새 빌드 입력이 아니다.
    fs::write(repo.path().join(".gitignore"), "/.scratch/\n/target/\n")?;
    fs::write(repo.path().join(".typos.toml"), "")?;
    fs::create_dir(repo.path().join("src"))?;
    fs::write(repo.path().join("src/lib.rs"), "")?;
    assert!(repo.git(&["add", "--all"])?.status.success());
    assert!(repo.git(&["commit", "-m", "setup"])?.status.success());
    Ok(repo)
}

fn hook(repo: &Repo, name: &str, mode: Option<&str>) -> Command {
    let mut cmd = repo.command(env!("CARGO_BIN_EXE_xtask"));
    cmd.env_remove("CARGO_MANIFEST_DIR").arg(name);
    if let Some(var) = mode {
        cmd.env(var, "1");
    }
    cmd
}

#[test]
fn staged_rust_runs_lint_on_the_selected_index() -> io::Result<()> {
    let repo = fixture()?;
    fs::write(
        repo.path().join("Cargo.toml"),
        "[workspace]\n[package]\nname = 'probe'\nversion = '0.1.0'\nedition = '2024'\n",
    )?;
    let lock = repo
        .command(env!("CARGO"))
        .args(["generate-lockfile", "--offline"])
        .output()?;
    assert!(lock.status.success(), "{lock:?}");
    assert!(
        repo.git(&["add", "Cargo.toml", "Cargo.lock"])?
            .status
            .success()
    );
    assert!(repo.git(&["commit", "-m", "package"])?.status.success());

    // 기본 인덱스에는 변경이 없다. 훅은 Git이 지정한 인덱스만 봐야 한다.
    let index = repo.path().join(".git/selected");
    fs::copy(repo.path().join(".git/index"), &index)?;
    for (source, pass) in [
        (
            "#[deny(unused_variables)]\npub fn probe() {\n    let gate_probe_unused = 1;\n}\n",
            false,
        ),
        ("pub fn probe() {}\n", true),
    ] {
        fs::write(repo.path().join("src/lib.rs"), source)?;
        let add = repo
            .command("git")
            .env("GIT_INDEX_FILE", &index)
            .args(["add", "src/lib.rs"])
            .output()?;
        assert!(add.status.success(), "{add:?}");
        for mode in MODES {
            let out = hook(&repo, "pre-commit", mode)
                .env("GIT_INDEX_FILE", &index)
                .env("CARGO_TARGET_DIR", repo.path().join("target"))
                .output()?;
            assert_eq!(out.status.success(), pass, "{mode:?}: {out:?}");
            if pass {
                let output = String::from_utf8_lossy(&out.stdout);
                assert!(
                    output.contains("ok fmt-check") && output.contains("ok lint"),
                    "{out:?}"
                );
                assert!(!output.contains("ok advisories"), "{out:?}");
            } else {
                let error = String::from_utf8_lossy(&out.stderr);
                assert!(
                    error.contains("unused variable: `gate_probe_unused`")
                        && error.contains("failed lint"),
                    "{out:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn staged_paths_select_rust_and_advisory_checks() -> io::Result<()> {
    let globs = [Some("GIT_GLOB_PATHSPECS"), Some("GIT_NOGLOB_PATHSPECS")];
    let icase = [None, Some("GIT_ICASE_PATHSPECS")];
    for (path, modes, rust, advisories) in [
        ("src/Cargo.toml", MODES, true, true),
        ("src/Cargo.lock", MODES, true, true),
        ("src/notes.md", MODES, false, false),
        ("src/new.rs", globs, true, false),
        ("src/notes.RS", icase, false, false),
    ] {
        let repo = fixture()?;
        fs::write(repo.path().join(path), "")?;
        assert!(repo.git(&["add", path])?.status.success());
        // 검사 선택만 본다. 실제 공지 DB를 받지 않도록 이 저장소의 Git 별칭으로 Cargo를 대신한다.
        for tool in ["fmt", "clippy", "deny"] {
            assert!(
                repo.git(&["config", &format!("alias.{tool}"), "!true"])?
                    .status
                    .success()
            );
        }
        for mode in modes {
            let out = hook(&repo, "pre-commit", mode)
                .env("CARGO", "git")
                .output()?;
            let output = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{path} {mode:?}: {out:?}");
            assert!(output.contains("ok typos"), "{path} {mode:?}: {out:?}");
            assert_eq!(output.contains("ok lint"), rust, "{path} {mode:?}: {out:?}");
            assert_eq!(
                output.contains("ok advisories"),
                advisories,
                "{path} {mode:?}: {out:?}"
            );
            assert_eq!(
                output.contains("skipped Rust checks"),
                !rust,
                "{path} {mode:?}: {out:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn hooks_stop_for_modified_and_untracked_build_inputs() -> io::Result<()> {
    for path in ["src/lib.rs", "src/new.rs"] {
        let repo = fixture()?;
        fs::write(repo.path().join(path), "// changed\n")?;
        for name in ["pre-push", "pre-commit"] {
            // commit은 빌드 입력이 stage돼 있어야 나머지 변경을 확인한다.
            if name == "pre-commit" {
                fs::write(repo.path().join("src/staged.rs"), "")?;
                assert!(repo.git(&["add", "src/staged.rs"])?.status.success());
            }
            for mode in MODES {
                let out = hook(&repo, name, mode).env("CARGO", "git").output()?;
                let error = String::from_utf8_lossy(&out.stderr);
                assert!(!out.status.success(), "{name} {mode:?}: {out:?}");
                assert!(
                    error.contains("stopped: some changes or new files") && error.contains(path),
                    "{name} {mode:?}: {out:?}"
                );
                assert!(!error.contains("src/staged.rs"), "{name} {mode:?}: {out:?}");
            }
        }
    }
    Ok(())
}
