//! Commits with chosen dates and parents, many at a time.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::iter;
use std::process::Stdio;

use crate::Repo;

impl Repo {
    /// Adds a commit for each date and list of parents, and points the branch
    /// `import` at the last. A parent is an earlier commit, counted from 1, or
    /// `below` for 0. Returns the IDs under these numbers.
    pub fn import(&self, below: &str, commits: &[(u32, Vec<usize>)]) -> io::Result<Vec<String>> {
        let mut stream = String::new();
        for (mark, (date, parents)) in (1..).zip(commits) {
            let head = format!("reset refs/heads/import\ncommit refs/heads/import\nmark :{mark}");
            let date = 1_700_000_000 + date;
            let message = format!("{mark:9}");
            let _ = writeln!(
                stream,
                "{head}\ncommitter A <a@x> {date} +0000\ndata 9\n{message}"
            );
            for (parent, word) in parents
                .iter()
                .zip(iter::once("from").chain(iter::repeat("merge")))
            {
                let _ = match parent {
                    0 => writeln!(stream, "{word} {below}"),
                    _ => writeln!(stream, "{word} :{parent}"),
                };
            }
        }
        let marks = self.path().with_file_name("marks");
        let mut import = self.command("git");
        import.args(["fast-import", "--quiet", "--force"]);
        import.arg(format!("--export-marks={}", marks.display()));
        let mut import = import.stdin(Stdio::piped()).spawn()?;
        if let Some(mut stdin) = import.stdin.take() {
            stdin.write_all(stream.as_bytes())?;
        }
        if !import.wait()?.success() {
            return Err(io::Error::other("git fast-import failed"));
        }
        let mut ids = vec![below.to_owned(); commits.len() + 1];
        for line in std::fs::read_to_string(marks)?.lines() {
            let mark = line.strip_prefix(':').and_then(|line| line.split_once(' '));
            if let Some((mark, id)) = mark
                && let Some(slot) = mark.parse().ok().and_then(|i: usize| ids.get_mut(i))
            {
                id.clone_into(slot);
            }
        }
        Ok(ids)
    }
}
