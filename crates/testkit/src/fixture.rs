use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use tempfile::TempDir;

use crate::Git;

mod snapshot;

/// Small repository states exercised by the status parity tests.
#[derive(Clone, Copy, Debug)]
pub enum Fixture {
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
    /// Merges, with commit dates out of order and some equal.
    Merges,
    /// `refs/tags/HEAD` exists, so git warns that `HEAD` is ambiguous.
    AmbiguousHead,
    /// The tip is listed in `.git/shallow`.
    Shallow,
    /// `git replace --graft` cuts the tip off from its parent.
    Replaced,
    /// Every ref lives in `packed-refs` only.
    PackedRefs,
    /// The packed records and header end with CRLF.
    PackedRefsCrlf,
    /// `path()` is a linked worktree on a branch of its own.
    LinkedWorktree,
    /// Commits by four authors, each mapped by one form of `.mailmap` line.
    Mailmap,
    /// Branches, a light, an annotated and a nested tag, a remote branch
    /// with `origin/HEAD`, and `refs/stash`, on and below HEAD.
    Decorated,
    /// The tip's message is ISO-8859-1, as its `encoding` header says.
    Latin1Message,
    /// The tip has an empty message.
    EmptyMessage,
}

impl Fixture {
    pub fn skip_reason(self) -> Option<&'static str> {
        // Windows working trees cannot contain the literal double quote.
        match self {
            Self::SpecialPaths if cfg!(windows) => Some("Windows forbids double quotes in paths"),
            Self::Reftable if reftable_unsupported() => Some("Git does not support reftable"),
            _ => None,
        }
    }
}

fn scratch() -> io::Result<PathBuf> {
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .ok_or_else(|| io::Error::other("cannot locate workspace root"))?
        .join(".scratch");
    fs::create_dir_all(&scratch)?;
    Ok(scratch)
}

fn reftable_unsupported() -> bool {
    static UNSUPPORTED: OnceLock<bool> = OnceLock::new();
    *UNSUPPORTED.get_or_init(|| {
        let probe = || -> io::Result<bool> {
            let dir = tempfile::tempdir_in(scratch()?)?;
            let git = Git::new(&dir.path().join("gitconfig"))?;
            let output = git.run(
                dir.path(),
                &[
                    "init",
                    "-q",
                    "--bare",
                    "--template=",
                    "--ref-format=reftable",
                    "probe.git",
                ],
            )?;
            Ok(output.status.code() == Some(128)
                && output
                    .stderr
                    .starts_with(b"fatal: unknown ref storage format 'reftable'"))
        };
        // Other failures must surface when setting up the real fixture.
        probe().unwrap_or(false)
    })
}

/// Owns the temporary worktree, its Git config, and any sibling repositories.
pub struct Repo {
    git: Git,
    path: PathBuf,
    temp: TempDir,
}

impl Repo {
    pub fn new(fixture: Fixture) -> io::Result<Self> {
        if let Some(reason) = fixture.skip_reason() {
            return Err(io::Error::new(io::ErrorKind::Unsupported, reason));
        }
        let temp = tempfile::tempdir_in(scratch()?)?;
        let path = temp.path().join("repo");
        fs::create_dir(&path)?;
        let git = Git::new(&temp.path().join("gitconfig"))?;
        let mut repo = Self { git, path, temp };
        repo.setup(fixture)
            .map_err(|error| io::Error::new(error.kind(), format!("{fixture:?}: {error}")))?;
        if matches!(fixture, Fixture::LinkedWorktree) {
            repo.path = repo.temp.path().join("linked");
        }
        Ok(repo)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs Git in this fixture with the same environment used during setup.
    pub fn git(&self, args: &[&str]) -> io::Result<Output> {
        self.git.run(self.path(), args)
    }

    /// A command for `program` in this fixture with the environment `git`
    /// uses. For running a stand-in for Git.
    pub fn command(&self, program: impl AsRef<OsStr>) -> Command {
        self.git.command(program, self.path())
    }

    fn initial(&self, fixture: Fixture) -> io::Result<()> {
        let ref_format = if matches!(fixture, Fixture::Reftable) {
            "--ref-format=reftable"
        } else {
            "--ref-format=files"
        };
        self.ok(&[
            "init",
            "--template=",
            "--initial-branch=main",
            "--object-format=sha1",
            ref_format,
        ])?;
        if matches!(fixture, Fixture::Unborn) {
            return Ok(());
        }

        fs::write(self.path.join("tracked.txt"), "original\n")?;
        if matches!(fixture, Fixture::SparseIndex) {
            for dir in ["in", "out"] {
                fs::create_dir(self.path.join(dir))?;
                fs::write(self.path.join(dir).join("file"), "content\n")?;
            }
        }
        self.ok(&["add", "--all"])?;
        self.commit("initial")
    }

    fn setup(&self, fixture: Fixture) -> io::Result<()> {
        match fixture {
            Fixture::Unborn | Fixture::SparseIndex | Fixture::Reftable => self.initial(fixture)?,
            Fixture::SubmoduleClean | Fixture::SubmoduleModified => self.seed(true)?,
            _ => self.seed(false)?,
        }
        match fixture {
            Fixture::Clean | Fixture::SubmoduleClean | Fixture::Unborn | Fixture::Reftable => {
                Ok(())
            }
            Fixture::Merges => self.merges(),
            Fixture::AmbiguousHead => self.ok(&["update-ref", "refs/tags/HEAD", "HEAD"]),
            Fixture::Shallow => {
                self.commit("second")?;
                let head = self.output(&["rev-parse", "HEAD"])?;
                fs::write(self.path.join(".git/shallow"), head + "\n")
            }
            Fixture::Replaced => {
                self.commit("second")?;
                self.ok(&["replace", "--graft", "HEAD"])
            }
            Fixture::PackedRefs | Fixture::PackedRefsCrlf => {
                self.packed_refs(matches!(fixture, Fixture::PackedRefsCrlf))
            }
            Fixture::LinkedWorktree => {
                self.ok(&["worktree", "add", "-q", "-b", "linked", "../linked"])?;
                let linked = self.temp.path().join("linked");
                let args = ["commit", "--allow-empty", "--no-gpg-sign", "-m", "linked"];
                require_success(&args, &self.git.run(&linked, &args)?)
            }
            Fixture::Mailmap => self.mailmap(),
            Fixture::Decorated => self.decorated(),
            Fixture::Latin1Message => {
                let message = self.temp.path().join("message");
                fs::write(&message, b"caf\xe9\n\nna\xefve\n")?;
                let message = message.to_string_lossy().into_owned();
                self.ok(&[
                    "-c",
                    "i18n.commitEncoding=ISO-8859-1",
                    "commit",
                    "--allow-empty",
                    "--no-gpg-sign",
                    "-F",
                    &message,
                ])
            }
            Fixture::EmptyMessage => self.ok(&[
                "commit",
                "--allow-empty",
                "--allow-empty-message",
                "--no-gpg-sign",
                "-m",
                "",
            ]),
            Fixture::Modified => fs::write(self.path.join("tracked.txt"), "modified\n"),
            Fixture::Staged => {
                fs::write(self.path.join("tracked.txt"), "staged\n")?;
                self.ok(&["add", "tracked.txt"])
            }
            Fixture::Untracked => fs::write(self.path.join("untracked.txt"), "untracked\n"),
            Fixture::Deleted => fs::remove_file(self.path.join("tracked.txt")),
            Fixture::Renamed => self.ok(&["mv", "tracked.txt", "renamed.txt"]),
            Fixture::DetachedHead => self.ok(&["checkout", "--detach", "HEAD"]),
            Fixture::AheadBehind => self.ahead_behind(),
            Fixture::MergeConflict => self.merge_conflict(),
            Fixture::SpecialPaths => {
                for name in ["with space", "with\"quote", "한글"] {
                    fs::write(self.path.join(name), "special path\n")?;
                }
                Ok(())
            }
            Fixture::SubmoduleModified => {
                fs::write(self.path.join("module/tracked.txt"), "module modified\n")
            }
            Fixture::SparseIndex => {
                self.ok(&["sparse-checkout", "set", "--cone", "--sparse-index", "in"])
            }
        }
    }

    fn packed_refs(&self, crlf: bool) -> io::Result<()> {
        self.ok(&["tag", "-a", "-m", "tag", "v1"])?;
        self.commit("second")?;
        self.ok(&["pack-refs", "--all"])?;
        if crlf {
            let packed = self.path.join(".git/packed-refs");
            let contents = fs::read_to_string(&packed)?;
            fs::write(packed, contents.replace('\n', "\r\n"))?;
        }
        Ok(())
    }

    fn ahead_behind(&self) -> io::Result<()> {
        self.ok(&[
            "init",
            "--bare",
            "--template=",
            "--object-format=sha1",
            "../upstream.git",
        ])?;
        self.ok(&["remote", "add", "origin", "../upstream.git"])?;
        self.commit("upstream change")?;
        self.ok(&["push", "-u", "origin", "main"])?;
        self.ok(&["reset", "--hard", "HEAD^"])?;
        self.commit("local change")
    }

    fn merge_conflict(&self) -> io::Result<()> {
        self.ok(&["checkout", "-b", "side"])?;
        fs::write(self.path.join("tracked.txt"), "side\n")?;
        self.ok(&["add", "tracked.txt"])?;
        self.commit("side change")?;
        self.ok(&["checkout", "main"])?;
        fs::write(self.path.join("tracked.txt"), "main\n")?;
        self.ok(&["add", "tracked.txt"])?;
        self.commit("main change")?;
        let args = ["merge", "--no-edit", "side"];
        let output = self.git(&args)?;
        if output.status.code() == Some(1) && self.path.join(".git/MERGE_HEAD").is_file() {
            Ok(())
        } else {
            Err(command_error(&args, &output))
        }
    }

    fn submodule(&self) -> io::Result<()> {
        let source = self.temp.path().join("module-source");
        fs::create_dir(&source)?;
        let init = [
            "init",
            "--template=",
            "--initial-branch=main",
            "--object-format=sha1",
        ];
        require_success(&init, &self.git.run(&source, &init)?)?;
        fs::write(source.join("tracked.txt"), "module original\n")?;
        for args in [
            &["add", "tracked.txt"][..],
            &[
                "-c",
                "maintenance.auto=false",
                "commit",
                "--no-gpg-sign",
                "-m",
                "module initial",
            ],
        ] {
            require_success(args, &self.git.run(&source, args)?)?;
        }
        self.ok(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "../module-source",
            "module",
        ])?;
        self.commit("add submodule")
    }

    /// History made with `commit-tree`, so that each commit has its own
    /// date. As `git log` walks it from main: 6 merges 4 and 5, which share
    /// a date; 3 is older than its parent (clock skew); 7 merges two parents
    /// of the same date.
    fn merges(&self) -> io::Result<()> {
        let one = self.output(&["rev-parse", "HEAD"])?;
        let commit = |parents: &[&str], date: u32| -> io::Result<String> {
            let mut args = vec!["commit-tree", "HEAD^{tree}", "-m", "merge test"];
            for parent in parents {
                args.extend(["-p", parent]);
            }
            let date = format!("{} +0000", 946_684_800 + date);
            let mut command = self.command("git");
            let output = command
                .env("GIT_COMMITTER_DATE", date)
                .args(&args)
                .output()?;
            require_success(&args, &output)?;
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        let two = commit(&[&one], 40)?;
        let three = commit(&[&one], 10)?;
        let four = commit(&[&two], 50)?;
        let five = commit(&[&three], 50)?;
        let six = commit(&[&four, &five], 100)?;
        let seven = commit(&[&six, &five], 100)?;
        let eight = commit(&[&seven, &three], 200)?;
        self.ok(&["update-ref", "refs/heads/main", &eight])
    }

    /// One commit by each of four authors, and a `.mailmap` with a line of
    /// each form for them, keys spelled in other cases.
    fn mailmap(&self) -> io::Result<()> {
        let authors = [
            ("Commit Name", "commit@a"),
            ("Other", "commit@b"),
            ("Third", "Third@C"),
            ("fourth", "fourth@d"),
            ("Unmapped", "unmapped@e"),
        ];
        for (name, email) in authors {
            let args = ["commit", "--allow-empty", "--no-gpg-sign", "-m", name];
            let output = self
                .command("git")
                .env("GIT_AUTHOR_NAME", name)
                .env("GIT_AUTHOR_EMAIL", email)
                .args(args)
                .output()?;
            require_success(&args, &output)?;
        }
        fs::write(
            self.path.join(".mailmap"),
            "# One line of each form.\n\
             Proper A <COMMIT@A>\n\
             <proper@b> <commit@b>\n\
             Proper C <proper@c> <third@c>\n\
             Proper D <proper@d> Fourth <fourth@d>\n",
        )
    }

    /// Refs of every kind the default decoration shows, and some it does
    /// not, on HEAD and on its parent.
    fn decorated(&self) -> io::Result<()> {
        self.commit("second")?;
        self.ok(&["branch", "feature", "HEAD^"])?;
        self.ok(&["tag", "light"])?;
        self.ok(&["tag", "-a", "-m", "annotated", "annotated", "HEAD^"])?;
        self.ok(&[
            "-c",
            "advice.nestedTag=false",
            "tag",
            "-a",
            "-m",
            "n",
            "nested",
            "annotated",
        ])?;
        self.ok(&["update-ref", "refs/remotes/origin/main", "HEAD"])?;
        self.ok(&[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ])?;
        self.ok(&["update-ref", "refs/stash", "HEAD^"])?;
        self.ok(&["update-ref", "refs/notes/commits", "HEAD"])
    }

    /// git's stdout without the trailing newline.
    fn output(&self, args: &[&str]) -> io::Result<String> {
        let output = self.git(args)?;
        require_success(args, &output)?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned())
    }

    fn commit(&self, message: &str) -> io::Result<()> {
        // Detached maintenance can create and remove objects/maintenance.lock
        // while the initial repository is being copied. Keep this command-local.
        self.ok(&[
            "-c",
            "maintenance.auto=false",
            "commit",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            message,
        ])
    }

    fn ok(&self, args: &[&str]) -> io::Result<()> {
        require_success(args, &self.git(args)?)
    }
}

fn require_success(args: &[&str], output: &Output) -> io::Result<()> {
    if output.status.success() {
        Ok(())
    } else {
        Err(command_error(args, output))
    }
}

fn command_error(args: &[&str], output: &Output) -> io::Error {
    io::Error::other(format!(
        "git {args:?} returned {}\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}
