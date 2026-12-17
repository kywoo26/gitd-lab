use std::{fs, io};

use testkit::{Fixture, Repo};

#[test]
fn docs_only_commit_checks_staged_content_and_config() -> io::Result<()> {
    let repo = Repo::new(Fixture::Clean)?;
    let config = repo.path().join(".typos.toml");
    let doc = repo.path().join("new file.md");
    // 시험에서만 before를 after로 고치라고 한다.
    fs::write(&config, "[default.extend-words]\nbefore = 'after'\n")?;
    assert!(repo.git(&["add", ".typos.toml"])?.status.success());
    assert!(repo.git(&["commit", "-m", "config"])?.status.success());
    fs::write(&config, "")?;

    let mut hook = repo.command(env!("CARGO_BIN_EXE_xtask"));
    hook.env_remove("CARGO_MANIFEST_DIR").arg("pre-commit");
    for (staged, unstaged, literal, pass) in [
        ("before", "after", "0", false),
        ("before", "after", "1", false),
        ("after", "before", "0", true),
    ] {
        fs::write(&doc, staged)?;
        assert!(repo.git(&["add", "new file.md"])?.status.success());
        fs::write(&doc, unstaged)?;
        let out = hook.env("GIT_LITERAL_PATHSPECS", literal).output()?;
        assert_eq!(out.status.success(), pass, "{out:?}");
        let output = String::from_utf8_lossy(&out.stdout);
        if pass {
            assert!(
                output.contains("ok typos") && output.contains("skipped Rust checks"),
                "{out:?}"
            );
        } else {
            assert!(
                output.contains("new file.md")
                    && output.contains("before")
                    && output.contains("after"),
                "{out:?}"
            );
        }
        assert_eq!(
            repo.git(&["show", ":new file.md"])?.stdout,
            staged.as_bytes()
        );
        assert_eq!(fs::read_to_string(&doc)?, unstaged);
    }
    Ok(())
}
