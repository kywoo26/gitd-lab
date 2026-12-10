//! A place for repositories with a `gitd --stdio` beside them that shares
//! their environment.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};

use gitd_proto::env::{self, Env};
use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;

/// Tracked files of a fresh repository and their content.
pub(crate) const TRACKED: &[(&str, &[u8])] = &[
    ("a.txt", b"alpha\n"),
    ("b.txt", b"bravo\nbravo\n"),
    ("dir/c.txt", b"charlie\n"),
    ("dir/sub/d.txt", b"delta\n"),
    ("crlf.txt", b"one\r\ntwo\r\n"),
    ("bin.dat", b"\x00\x01\xff\r\n\x00"),
    ("run.sh", b"#!/bin/sh\n"),
    ("sp ace.txt", b"space\n"),
    ("\u{d55c}\u{ae00}.txt", b"unicode\n"),
    (".gitignore", b"*.log\n/build/\n"),
];

pub(crate) struct Lab {
    dir: tempfile::TempDir,
    /// The repository of the current case.
    pub(crate) repo: PathBuf,
    /// Where the forms are asked, relative to the repository.
    pub(crate) cwd: &'static str,
    superproject: Option<PathBuf>,
    cases: u32,
    vars: BTreeMap<OsString, OsString>,
    env: Env,
    daemon: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Lab {
    /// The environment of both git and the daemon: no `GIT_*` of the
    /// caller, a home of its own, no system configuration.
    pub(crate) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy().to_ascii_uppercase();
                !name.starts_with("GIT_") && name != "XDG_CONFIG_HOME"
            })
            .collect();
        vars.insert("HOME".into(), home.into());
        vars.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
        vars.insert("LC_ALL".into(), "C".into());
        let env = env::compared(vars.clone()).unwrap();
        let mut daemon = Command::new(env!("CARGO_BIN_EXE_gitd"))
            .arg("--stdio")
            .current_dir(dir.path())
            .env_clear()
            .envs(&vars)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = daemon.stdin.take().unwrap();
        let output = BufReader::new(daemon.stdout.take().unwrap());
        Self {
            repo: dir.path().to_owned(),
            cwd: "",
            dir,
            superproject: None,
            cases: 0,
            vars,
            env,
            daemon,
            input,
            output,
        }
    }

    /// Replaces the repository by a new one with `TRACKED` committed, and a
    /// symbolic link where the platform makes one.
    pub(crate) fn fresh(&mut self) {
        if self.cases > 0 {
            self.unlock();
            let _ = std::fs::remove_dir_all(
                self.superproject
                    .take()
                    .unwrap_or_else(|| self.repo.clone()),
            );
        }
        self.cases += 1;
        self.cwd = "";
        self.repo = self.dir.path().join(format!("repo{}", self.cases));
        std::fs::create_dir(&self.repo).unwrap();
        self.ok(&["init", "-q", "--initial-branch=main"]);
        for (path, content) in TRACKED {
            self.write(path, content);
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("a.txt", self.path("link")).unwrap();
        self.ok(&["add", "--all"]);
        self.ok(&["update-index", "--chmod=+x", "run.sh"]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let executable = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(self.path("run.sh"), executable).unwrap();
        }
        self.commit("base");
    }

    /// Keep applying generated steps inside the gitlink and query its parent.
    pub(crate) fn wrap_in_superproject(&mut self) {
        let root = self.repo.with_extension("parent");
        std::fs::create_dir(&root).unwrap();
        std::fs::rename(&self.repo, root.join("module")).unwrap();
        self.repo.clone_from(&root);
        self.ok(&["init", "-q", "--initial-branch=main"]);
        self.write(
            ".gitmodules",
            b"[submodule \"module\"]\npath = module\nurl = ./module\n",
        );
        self.ok(&["add", ".gitmodules", "module"]);
        self.commit("record gitlink");
        self.repo.push("module");
        self.superproject = Some(root);
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.repo.join(relative)
    }

    /// Writes a file, making its directories.
    pub(crate) fn write(&self, relative: &str, content: &[u8]) {
        let path = self.path(relative);
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::write(path, content);
    }

    pub(crate) fn command(&self, argv: &[&str]) -> Command {
        let mut git = Command::new("git");
        git.args(argv)
            .current_dir(&self.repo)
            .env_clear()
            .envs(&self.vars);
        git
    }

    pub(crate) fn git(&self, argv: &[&str]) -> Output {
        self.command(argv).output().unwrap()
    }

    pub(crate) fn ok(&self, argv: &[&str]) {
        let done = self.git(argv);
        assert!(done.status.success(), "git {argv:?}: {done:?}");
    }

    /// Commits what is staged; nothing staged is not an error.
    pub(crate) fn commit(&self, message: &str) {
        let identity = ["-c", "user.name=T", "-c", "user.email=t@example.invalid"];
        let commit = ["commit", "-q", "--no-gpg-sign", "-m", message];
        self.git(&[&identity[..], &commit[..]].concat());
    }

    /// The directory the forms are asked in: `cwd`, or the top if it is
    /// no longer a directory.
    fn asked_in(&self) -> PathBuf {
        if let Some(root) = &self.superproject {
            return root.clone();
        }
        let dir = self.repo.join(self.cwd);
        if dir.is_dir() { dir } else { self.repo.clone() }
    }

    /// What git prints for a form where the daemon is asked.
    pub(crate) fn git_asked(&self, argv: &[&str]) -> Output {
        let mut git = self.command(argv);
        git.current_dir(self.asked_in()).output().unwrap()
    }

    /// The daemon's stdout, or `None` for a fallback.
    pub(crate) fn ask(&mut self, argv: &[&str]) -> Option<Vec<u8>> {
        let request = Request {
            cwd: self.asked_in().to_str().unwrap().to_owned(),
            argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
            env: Some(self.env.clone()),
        };
        self.input.write_all(request.to_line().as_bytes()).unwrap();
        self.input.flush().unwrap();
        let mut stdout = Vec::new();
        loop {
            match read_frame(&mut self.output).unwrap() {
                Frame::Data(Stream::Stdout, bytes) => stdout.extend_from_slice(&bytes),
                Frame::Fallback => {
                    // A fallback comes before any byte of an answer.
                    assert!(stdout.is_empty(), "stdout before a fallback");
                    return None;
                }
                other => {
                    let native = Frame::Exit {
                        code: 0,
                        route: Route::Native,
                    };
                    assert_eq!(other, native);
                    return Some(stdout);
                }
            }
        }
    }

    /// Lets the directory a step locked be removed.
    fn unlock(&self) {
        let locked = self.path("locked");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(locked, std::fs::Permissions::from_mode(0o755));
        }
        #[cfg(not(unix))]
        drop(locked);
    }

    /// The file a filter driver of `filter` leaves when it runs.
    fn mark(&self) -> PathBuf {
        self.dir.path().join("filter-ran")
    }

    /// A clean filter that changes nothing and leaves a mark. git runs it
    /// through a shell, which takes `/` in a path on every system.
    pub(crate) fn filter(&self) -> String {
        let mark = self.mark().to_str().unwrap().replace('\\', "/");
        format!("touch '{mark}'; cat")
    }

    /// Whether a filter ran since this was last asked.
    pub(crate) fn filter_ran(&self) -> bool {
        std::fs::remove_file(self.mark()).is_ok()
    }

    /// A directory outside the repository, for files settings point to.
    pub(crate) fn outside(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        self.unlock();
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
