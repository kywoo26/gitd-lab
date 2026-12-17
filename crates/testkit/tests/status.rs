use std::io::{self, Write as _};

use testkit::{Fixture, Repo, assert_git_eq};

#[test]
fn status_matches_git() -> io::Result<()> {
    use Fixture::*;

    let args = ["status", "--porcelain=v2", "-b"];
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
        let expected = repo.git(&args)?;
        assert!(expected.status.success(), "{name}: {:?}", expected.stderr);
        // In a consumer crate, this call is replaced with the command under test.
        let actual = repo.git(&args)?;
        assert_git_eq("git", &name, &args, &expected, &actual);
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
    assert_git_eq("git", "Clean", &args, &expected, &actual);
}
