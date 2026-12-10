//! `config --get` against git, generated: every way of writing a value in
//! a corpus, in every place git reads configuration from, asked for with
//! the key spelled several ways. For each, the request goes to
//! `gitd --stdio`. A fallback is always right; an in-process answer must be
//! git's stdout, stderr and exit code. Plain values must be answered
//! in-process wherever they are, or the form is of no use.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};

use gitd_proto::env::{self, Env};
use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;

/// What follows `key` on its line, as bytes in the file.
#[rustfmt::skip]
const VALUES: &[&[u8]] = &[
    b" = plain", b"=plain", b" = two words", b" = a  b", b" = a\tb", b" =\ttab first",
    b" = trailing   ", b" = trailing\t", b" = x ; comment", b" = x# comment", b" = ;comment",
    b" = #", b"", b" =", b" = ", b" = \"\"", b" = \"quoted\"", b" = \" padded \"",
    b" = in\"side\"out", b" = \"a;b#c\"", b" = a\\tb", b" = a\\nb", b" = a\\bb", b" = a\\\\b",
    b" = a\\\"b", b" = a\\xb", b" = a\\", b" = a\\\n  b", b" = a \\\n b", b" = \"unclosed",
    b" = cr\r", b" = in\rner", b" = ~/x", b" = %(prefix)/x", b" = a=b", b" = == ",
    b" = \xed\x95\x9c\xea\xb8\x80", b" = latin\xe9", b" = nul\0byte", b" = x\x0b",
    b" = \x0cform", b" = TRUE", b" = 010", b" garbage", b" = x\n\tother = y",
];

/// Where the value is written.
#[derive(Debug, Clone, Copy)]
enum Place {
    System,
    Xdg,
    Global,
    Local,
    Worktree,
    /// A file `.git/config` includes.
    Include,
    /// Another file next to it, for configurations that include it.
    Include2,
    /// A file the global file includes on a `gitdir:` condition.
    IncludeIf,
}

const PLACES: [Place; 7] = [
    Place::System,
    Place::Xdg,
    Place::Global,
    Place::Local,
    Place::Worktree,
    Place::Include,
    Place::IncludeIf,
];

/// Every file a place names.
const FILES: [Place; 8] = [
    Place::System,
    Place::Xdg,
    Place::Global,
    Place::Local,
    Place::Worktree,
    Place::Include,
    Place::Include2,
    Place::IncludeIf,
];

/// Section headers and the keys asked for in them.
const HEADERS: &[(&str, &str, &[&str])] = &[
    ("[sect]", "key", &["sect.key", "SECT.Key", "sect.missing"]),
    ("[Sect]", "KEY", &["sect.key"]),
    ("[sect \"Sub\"]", "key", &["sect.Sub.key", "sect.sub.key"]),
    ("[sect.Sub]", "key", &["sect.sub.key", "sect.Sub.key"]),
];

/// Configurations written whole, each value plain: the order git reads
/// files and values in. `(place, text)` pairs, then the key.
#[rustfmt::skip]
const ORDERS: &[(&[(Place, &str)], &str)] = &[
    (&[(Place::System, "[o]\n\tk = system\n"), (Place::Global, "[o]\n\tk = global\n"),
       (Place::Local, "[o]\n\tk = local\n")], "o.k"),
    (&[(Place::Global, "[o]\n\tk = global\n"), (Place::Xdg, "[o]\n\tk = xdg\n")], "o.k"),
    (&[(Place::Local, "[o]\n\tk = local\n"), (Place::Worktree, "[o]\n\tk = worktree\n")], "o.k"),
    (&[(Place::Local, "[o]\n\tk = 1\n\tk = 2\n[o]\n\tk = 3\n[p]\n\tk = 4\n")], "o.k"),
    (&[(Place::Local, "[o]\n\tk = before\n[include]\n\tpath = inc.cfg\n[o]\n\tk = after\n"),
       (Place::Include, "[o]\n\tk = included\n")], "o.k"),
    (&[(Place::Local, "[o]\n\tk = before\n[include]\n\tpath = inc.cfg\n"),
       (Place::Include, "[o]\n\tk = included\n")], "o.k"),
    // Two files from one section: gix reads them in the wrong order.
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n\tpath = inc2.cfg\n"),
       (Place::Include, "[o]\n\tk = first\n"), (Place::Include2, "[o]\n\tk = second\n")], "o.k"),
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n\tpath = other.cfg\n"),
       (Place::Include, "[include]\n\tpath = inc2.cfg\n")], "include.path"),
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n[include]\n\tpath = other.cfg\n"),
       (Place::Include, "[include]\n\tpath = inc2.cfg\n")], "include.path"),
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n"),
       (Place::Include, "[include]\n\tpath = inc2.cfg\n[o]\n\tk = after\n"),
       (Place::Include2, "[o]\n\tk = nested\n")], "o.k"),
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n"),
       (Place::Include, "[o]\n\tk = before\n[include]\n\tpath = inc2.cfg\n"),
       (Place::Include2, "[o]\n\tk = nested\n")], "o.k"),
    (&[(Place::Local, "[include]\n\tpath = inc.cfg\n"),
       (Place::Include, "[include]\n\tpath = inc.cfg\n")], "o.k"),
    (&[(Place::Global, "[o]\n\tk = global\n"), (Place::IncludeIf, "[o]\n\tk = conditional\n")],
     "o.k"),
    (&[(Place::Local, "[o \"a.b\"]\n\tk = dotted\n")], "o.a.b.k"),
    (&[(Place::Local, "[o \"a b\"]\n\tk = spaced\n")], "o.a b.k"),
    (&[(Place::Local, "[o]\n\tk = a\n[O]\n\tK = b\n")], "o.k"),
];

/// The environment of git and of the daemon: no `GIT_*` of the caller and
/// every configuration file in `dir`.
fn environment(dir: &Path) -> BTreeMap<OsString, OsString> {
    let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy().to_ascii_uppercase();
            !name.starts_with("GIT_") && name != "XDG_CONFIG_HOME"
        })
        .collect();
    vars.insert("HOME".into(), dir.join("home").into());
    vars.insert("XDG_CONFIG_HOME".into(), dir.join("xdg").into());
    vars.insert("GIT_CONFIG_SYSTEM".into(), dir.join("system.cfg").into());
    vars.insert("LC_ALL".into(), "C".into());
    vars
}

struct Worker {
    dir: tempfile::TempDir,
    repo: PathBuf,
    base: Vec<u8>,
    vars: BTreeMap<OsString, OsString>,
    env: Env,
    daemon: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    native: usize,
    wrong: Vec<String>,
}

impl Worker {
    fn new(extra: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        for sub in ["repo", "home", "xdg/git"] {
            std::fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let mut vars = environment(dir.path());
        vars.extend(extra.iter().map(|&(k, v)| (k.into(), v.into())));
        let git = |args: &[&str]| {
            let mut git = Command::new("git");
            let git = git.args(args).current_dir(&repo).env_clear().envs(&vars);
            assert!(git.status().unwrap().success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["config", "extensions.worktreeConfig", "true"]);
        git(&[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "base",
        ]);
        let base = std::fs::read(repo.join(".git/config")).unwrap();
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
            dir,
            repo,
            base,
            vars,
            env,
            daemon,
            input,
            output,
            native: 0,
            wrong: Vec::new(),
        }
    }

    fn path(&self, place: Place) -> PathBuf {
        let dir = self.dir.path();
        match place {
            Place::System => dir.join("system.cfg"),
            Place::Xdg => dir.join("xdg/git/config"),
            Place::Global => dir.join("home/.gitconfig"),
            Place::Local => self.repo.join(".git/config"),
            Place::Worktree => self.repo.join(".git/config.worktree"),
            Place::Include => self.repo.join(".git/inc.cfg"),
            Place::Include2 => self.repo.join(".git/inc2.cfg"),
            Place::IncludeIf => dir.join("home/conditional.cfg"),
        }
    }

    /// Every file as it was, then `text` appended to the file of `place`,
    /// and what makes git read the included files.
    fn write(&self, texts: &[(Place, &[u8])]) {
        for place in FILES {
            let _ = std::fs::remove_file(self.path(place));
        }
        std::fs::write(self.path(Place::Local), &self.base).unwrap();
        let mut local = self.base.clone();
        local.extend_from_slice(b"[include]\n\tpath = inc.cfg\n");
        let gitdir = self.repo.join(".git").to_str().unwrap().replace('\\', "/");
        let conditional = format!("[includeIf \"gitdir:{gitdir}/\"]\n\tpath = conditional.cfg\n");
        for &(place, text) in texts {
            let path = self.path(place);
            let mut old = std::fs::read(&path).unwrap_or_default();
            match place {
                Place::Include if !texts.iter().any(|t| matches!(t.0, Place::Local)) => {
                    std::fs::write(self.path(Place::Local), &local).unwrap();
                }
                Place::IncludeIf => {
                    let global = self.path(Place::Global);
                    let mut text = std::fs::read(&global).unwrap_or_default();
                    text.extend_from_slice(conditional.as_bytes());
                    std::fs::write(global, text).unwrap();
                }
                Place::Local => old.clone_from(&self.base),
                _ => {}
            }
            old.extend_from_slice(text);
            std::fs::write(path, old).unwrap();
        }
    }

    /// The daemon's answer, or `None` for a fallback.
    fn ask(&mut self, argv: &[&str]) -> Option<Output> {
        let request = Request {
            cwd: self.repo.to_str().unwrap().to_owned(),
            argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
            env: Some(self.env.clone()),
        };
        self.input.write_all(request.to_line().as_bytes()).unwrap();
        self.input.flush().unwrap();
        let mut stdout = Vec::new();
        loop {
            match read_frame(&mut self.output).unwrap() {
                Frame::Data(Stream::Stdout, bytes) => stdout.extend_from_slice(&bytes),
                Frame::Fallback => return None,
                Frame::Exit { code, route } => {
                    assert_eq!(route, Route::Native);
                    let status = git_status(code);
                    let stderr = Vec::new();
                    return Some(Output {
                        status,
                        stdout,
                        stderr,
                    });
                }
                other => unreachable!("{other:?}"),
            }
        }
    }

    /// Asks for `key` after `texts` are written. Returns whether the daemon
    /// answered in-process.
    fn check(&mut self, texts: &[(Place, &[u8])], key: &str) -> bool {
        self.write(texts);
        let argv = ["config", "--get", key];
        let Some(native) = self.ask(&argv) else {
            return false;
        };
        self.native += 1;
        let git = Command::new("git")
            .args(argv)
            .current_dir(&self.repo)
            .env_clear()
            .envs(&self.vars)
            .output()
            .unwrap();
        if (&git.status, &git.stdout, &git.stderr)
            != (&native.status, &native.stdout, &native.stderr)
        {
            self.wrong.push(format!(
                "{texts:?} {key}: git {git:?}, daemon {native:?}",
                texts = texts
                    .iter()
                    .map(|(p, t)| (p, String::from_utf8_lossy(t)))
                    .collect::<Vec<_>>()
            ));
        }
        true
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[cfg(unix)]
fn git_status(code: i32) -> std::process::ExitStatus {
    std::os::unix::process::ExitStatusExt::from_raw(code << 8)
}

#[cfg(windows)]
fn git_status(code: i32) -> std::process::ExitStatus {
    std::os::windows::process::ExitStatusExt::from_raw(code.cast_unsigned())
}

/// Every value of the corpus under every header, in one place.
fn values_in(place: Place) -> Worker {
    let mut worker = Worker::new(&[]);
    for (header, name, keys) in HEADERS {
        for value in VALUES {
            let mut text = format!("{header}\n\t{name}").into_bytes();
            text.extend_from_slice(value);
            text.push(b'\n');
            for key in *keys {
                let native = worker.check(&[(place, &text)], key);
                let plain = *value == b" = plain" && *header == "[sect]";
                assert!(!plain || native, "{place:?} {key}: a plain value fell back");
            }
        }
    }
    worker
}

#[test]
#[expect(clippy::print_stderr, reason = "the counts are the test's report")]
fn every_value_in_every_place_matches_git_or_falls_back() {
    let workers: Vec<Worker> = std::thread::scope(|scope| {
        let handles: Vec<_> = PLACES
            .iter()
            .map(|&place| scope.spawn(move || values_in(place)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let native: usize = workers.iter().map(|w| w.native).sum();
    let wrong: Vec<&String> = workers.iter().flat_map(|w| &w.wrong).collect();
    eprintln!("{native} answered in-process and run by git");
    assert!(wrong.is_empty(), "{} differ:\n{wrong:#?}", wrong.len());
}

#[test]
fn files_and_values_are_read_in_git_order() {
    let mut worker = Worker::new(&[]);
    for &(texts, key) in ORDERS {
        let texts: Vec<(Place, &[u8])> = texts.iter().map(|&(p, t)| (p, t.as_bytes())).collect();
        worker.check(&texts, key);
    }
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
    assert!(worker.native >= 6, "{} in-process", worker.native);
}

/// Values from the environment are git's, not gix's to read. gix makes
/// configuration of some variables, such as `committer.name` of
/// `GIT_COMMITTER_NAME`, which `git config` does not show.
#[test]
fn configuration_from_the_environment_is_not_shown() {
    let mut worker = Worker::new(&[
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "o.k"),
        ("GIT_CONFIG_VALUE_0", "env"),
    ]);
    let local: &[u8] = b"[o]\n\tk = local\n";
    assert!(!worker.check(&[(Place::Local, local)], "o.k"));
    assert!(!worker.check(&[(Place::Local, local)], "o.missing"));
    let mut worker = Worker::new(&[
        ("GIT_COMMITTER_NAME", "From Env"),
        ("GIT_AUTHOR_EMAIL", "env@example.invalid"),
        ("HTTPS_PROXY", "http://proxy.invalid"),
    ]);
    for key in ["committer.name", "author.email", "gitoxide.https.proxy"] {
        assert!(worker.check(&[], key), "{key}");
    }
    let file: &[u8] = b"[committer]\n\tname = From File\n";
    assert!(worker.check(&[(Place::Global, file)], "committer.name"));
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}
