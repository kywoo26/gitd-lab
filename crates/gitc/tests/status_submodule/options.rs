//! Generated porcelain option combinations, compared through the caller and daemon.

#![expect(
    clippy::as_conversions,
    reason = "Seeded generators use low bits for fixture indices"
)]
use super::{
    Fallback, Fixture, Harness, Native, modified, new_commit, untracked,
    without_system_line_endings, write,
};

/// Vary the output layout independently of the two kinds of dirt inside
/// a checkout and the commit recorded for it. Ask before Git can refresh.
#[test]
fn porcelain_option_combinations_match_git() {
    let h = Harness::new(Fixture::SubmoduleClean);
    without_system_line_endings(&h);
    write(&h, "untracked space.txt", "new\n");
    for (name, setup) in [
        ("untracked", untracked as fn(&Harness)),
        ("modified", modified),
        ("new commit", new_commit),
    ] {
        h.case.replace(name.into());
        setup(&h);
        for format in ["--porcelain", "--porcelain=v1", "--porcelain=2"] {
            for end in [None, Some("-z")] {
                for files in ["-uno", "-uall", "--untracked-files=normal"] {
                    for ignore in ["--ignore-submodules=none", "--ignore-submodules=dirty"] {
                        let mut argv = vec!["status", ignore, files, format];
                        argv.extend(end);
                        h.assert_route(&argv, Native, None);
                    }
                }
            }
        }
    }
    h.assert_route(
        &["status", "--porcelain", "--ignore-submodules=bad"],
        Fallback,
        None,
    );
}

/// Reproducible draws independent of host word size.
fn draw(state: &mut u32, limit: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as usize % limit
}

#[test]
fn shuffled_and_repeated_options_match_git() {
    let mut h = Harness::new(Fixture::SubmoduleModified);
    without_system_line_endings(&h);
    write(&h, "new file", "new\n");
    let mut state = 118;
    for case in 0..96 {
        let formats = [
            "--porcelain",
            "--porcelain=1",
            "--porcelain=v1",
            "--porcelain=2",
            "--porcelain=v2",
        ];
        let format = formats[draw(&mut state, formats.len())];
        let mut pieces = vec![format];
        for group in [
            &["-z"][..],
            &[
                "-uall",
                "-unormal",
                "-uno",
                "--untracked-files=no",
                "--untracked-files=normal",
                "--untracked-files=all",
            ],
            &["--ignore-submodules=none", "--ignore-submodules=dirty"],
        ] {
            let choice = draw(&mut state, group.len() + 1);
            pieces.extend(group.get(choice).copied());
        }
        if format.ends_with('2') && draw(&mut state, 2) == 1 {
            pieces.push("--branch");
        }
        // Duplicates of a switch and conflicting values both belong to Git.
        let expect = match case % 3 {
            0 => Native,
            1 => {
                let repeat = pieces[draw(&mut state, pieces.len())];
                pieces.push(repeat);
                Fallback
            }
            _ => {
                pieces.push(formats[draw(&mut state, formats.len())]);
                Fallback
            }
        };
        for end in (1..pieces.len()).rev() {
            pieces.swap(end, draw(&mut state, end + 1));
        }
        let mut argv = vec!["status"];
        argv.extend(pieces);
        h.name = format!("seed 118 case {case}");
        h.assert_route(&argv, expect, None);
    }
}
