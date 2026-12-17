use std::fs;
use std::io::{self, Write as _};

use testkit::{Fixture, Repo, assert_git_eq};

#[test]
fn status_matches_git() -> io::Result<()> {
    use Fixture::*;

    let args = ["status", "--porcelain=v2", "-b"];
    let mut first_module = None;
    for fixture in [
        Clean,
        Modified,
        Staged,
        Untracked,
        Deleted,
        Renamed,
        DetachedHead,
        AheadBehind,
        Unborn,
        MergeConflict,
        SpecialPaths,
        SubmoduleClean,
        SubmoduleModified,
        SparseIndex,
        Reftable,
    ] {
        let name = format!("{fixture:?}");
        if let Some(reason) = fixture.skip_reason() {
            writeln!(io::stderr().lock(), "skipping {name}: {reason}")?;
            continue;
        }
        let repo = Repo::new(fixture)?;
        let repo: &Repo = match fixture {
            SubmoduleClean => first_module.insert(repo),
            SubmoduleModified => {
                let first = first_module.take().unwrap();
                let path = "module/tracked.txt";
                assert_eq!(fs::read(first.path().join(path))?, b"module original\n");
                assert_eq!(fs::read(repo.path().join(path))?, b"module modified\n");
                &repo
            }
            _ => &repo,
        };
        if matches!(fixture, SubmoduleClean | SubmoduleModified) {
            let dir = repo
                .path()
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy();
            for file in [
                ".git/config",
                ".git/modules/module/config",
                ".git/modules/module/logs/HEAD",
            ] {
                let text = fs::read_to_string(repo.path().join(file))?;
                assert!(text.contains(dir.as_ref()), "{name}: source URL in {file}");
            }
        }
        let expected = repo.git(&args)?;
        assert!(expected.status.success(), "{name}: {:?}", expected.stderr);
        // In a consumer crate, this call is replaced with the command under test.
        let actual = repo.git(&args)?;
        assert_git_eq(&name, &args, &expected, &actual);
    }
    // Check a clean copy before status can refresh its index. This includes
    // the independent worktree used as the source of the submodule clone.
    let copy = Repo::new(SubmoduleClean)?;
    for (dir, file) in [
        ("module", ".git/modules/module/index"),
        ("../module-source", "../module-source/.git/index"),
        (".", ".git/index"),
    ] {
        let index = copy.path().join(file);
        let lock = index.with_file_name("objects").join("maintenance.lock");
        assert!(!lock.try_exists()?, "copied a transient lock in {dir}");
        let before = fs::read(&index)?;
        let refresh = copy.git(&["-C", dir, "update-index", "--really-refresh"])?;
        assert!(refresh.status.success(), "{dir}: {refresh:?}");
        assert!(fs::read(&index)? == before, "stale stat data in {file}");
    }
    Ok(())
}

#[test]
#[should_panic(
    expected = "Clean git [\"status\", \"--porcelain=v2\", \"-b\"]: stdout differs at byte 3"
)]
fn mismatch_names_fixture_args_stream_and_offset() {
    let repo = Repo::new(Fixture::Clean).unwrap();
    let args = ["status", "--porcelain=v2", "-b"];
    let expected = repo.git(&args).unwrap();
    let mut actual = expected.clone();
    actual.stdout[3] ^= 1;
    assert_git_eq("Clean", &args, &expected, &actual);
}
