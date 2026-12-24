//! `config --get` against git, generated: every way of writing a value in
//! a corpus, in every place git reads configuration from, asked for with
//! the key spelled several ways. For each, the request goes to
//! `gitd --stdio`. A fallback is always right; an in-process answer must be
//! git's stdout, stderr and exit code. Plain values must be answered
//! in-process wherever they are, or the form is of no use.

#![expect(
    clippy::disallowed_methods,
    reason = "Integration tests launch gitd and git for comparison"
)]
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

/// `path` with links and short names resolved, without Windows' `\\?\`.
fn real_path(path: &Path) -> PathBuf {
    let real = std::fs::canonicalize(path).unwrap();
    let text = real.to_str().unwrap();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
}

struct Worker {
    _dir: tempfile::TempDir,
    /// The directory's real path: a `gitdir:` condition is matched against
    /// the real path of the git dir.
    root: PathBuf,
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
    /// A repository whose configuration files are all in the worker's
    /// directory, and a daemon, both with `extra` on top of `environment`.
    fn new(extra: &[(&str, &str)]) -> Self {
        Self::without(&[], extra)
    }

    /// The same, but `unset` removed from `environment` first.
    fn without(unset: &[&str], extra: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = real_path(dir.path());
        let repo = root.join("repo");
        for sub in ["repo", "home", "xdg/git"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let mut vars = environment(&root);
        vars.retain(|name, _| !unset.iter().any(|unset| name.eq_ignore_ascii_case(unset)));
        // `@` in a value stands for this worker's directory.
        let at = root.to_str().unwrap();
        vars.extend(
            extra
                .iter()
                .map(|&(k, v)| (k.into(), v.replace('@', at).into())),
        );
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
            .current_dir(&root)
            .env_clear()
            .envs(&vars)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = daemon.stdin.take().unwrap();
        let output = BufReader::new(daemon.stdout.take().unwrap());
        Self {
            _dir: dir,
            root,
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

    /// Asks from `cwd`, entered by the name `pwd`.
    #[cfg(unix)]
    fn enter(&mut self, cwd: PathBuf, pwd: PathBuf) {
        self.vars.insert("PWD".into(), pwd.into());
        self.env = env::for_request(self.vars.clone(), cwd.to_str().unwrap()).unwrap();
        self.repo = cwd;
    }

    fn path(&self, place: Place) -> PathBuf {
        let dir = &self.root;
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
        // `gitdir:<dir>/` holds for every git dir under `<dir>`.
        let gitdir = self.repo.to_str().unwrap().replace('\\', "/");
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
                Frame::Fallback => {
                    assert!(stdout.is_empty(), "a fallback after output");
                    return None;
                }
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
        let what = texts
            .iter()
            .map(|(p, t)| match std::str::from_utf8(t) {
                Ok(s) => format!("{p:?} {s:?}"),
                Err(_) => format!("{p:?} {t:?}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.compare(&what, key)
    }

    /// Asks for `key` as the files are now. Returns whether the daemon
    /// answered in-process.
    fn compare(&mut self, what: &str, key: &str) -> bool {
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
        testkit::record_comparison("stdio", what, &argv);
        if (&git.status, &git.stdout, &git.stderr)
            != (&native.status, &native.stdout, &native.stderr)
        {
            self.wrong
                .push(format!("{what} {key}: git {git:?}, daemon {native:?}"));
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
    // Of what gix makes settings of, this alone changes what it reads.
    assert!(!Worker::new(&[("GIX_PARSE_PRECIOUS", "1")]).check(&[], "o.missing"));
    let file: &[u8] = b"[committer]\n\tname = From File\n";
    assert!(worker.check(&[(Place::Global, file)], "committer.name"));
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}

/// How a file can be there and still not be one git reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Broken {
    Directory,
    /// A symbolic link to itself.
    Loop,
    /// A symbolic link to nothing: git and gix skip it as missing.
    Dangling,
    /// A symbolic link to a good file: git and gix read it.
    Link,
    NoPermission,
}

impl Worker {
    /// Makes the file of `place` one of the `Broken` kinds. `false` if the
    /// platform cannot make it.
    fn break_file(&self, place: Place, kind: Broken) -> bool {
        let path = self.path(place);
        let _ = std::fs::remove_file(&path);
        match kind {
            Broken::Directory => {
                std::fs::create_dir_all(&path).unwrap();
                true
            }
            #[cfg(unix)]
            Broken::Loop | Broken::Dangling | Broken::Link => {
                let target = match kind {
                    Broken::Loop => path.clone(),
                    Broken::Dangling => self.root.join("nowhere"),
                    _ => {
                        let good = self.root.join("good.cfg");
                        std::fs::write(&good, "[o]\n\tk = linked\n").unwrap();
                        good
                    }
                };
                std::os::unix::fs::symlink(target, &path).unwrap();
                true
            }
            #[cfg(unix)]
            Broken::NoPermission => {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::write(&path, "[o]\n\tk = hidden\n").unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
                true
            }
            #[cfg(not(unix))]
            _ => false,
        }
    }

    fn unbreak(&self, place: Place) {
        let path = self.path(place);
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_file(&path);
    }
}

/// Every file git may read, broken each way. A link to a good file must be
/// answered, and a dangling one too.
#[test]
fn files_git_cannot_read() {
    const KINDS: [Broken; 5] = [
        Broken::Directory,
        Broken::Loop,
        Broken::Dangling,
        Broken::Link,
        Broken::NoPermission,
    ];
    let places = [
        Place::System,
        Place::Xdg,
        Place::Global,
        Place::Worktree,
        Place::Include,
        Place::IncludeIf,
    ];
    let mut worker = Worker::new(&[]);
    for place in places {
        for kind in KINDS {
            worker.write(&[(place, b"[o]\n\tk = v\n")]);
            if !worker.break_file(place, kind) {
                continue;
            }
            for key in ["o.k", "o.missing"] {
                let native = worker.compare(&format!("{place:?} {kind:?}"), key);
                let readable = matches!(kind, Broken::Dangling | Broken::Link);
                assert!(native || !readable, "{place:?} {kind:?} {key}: fell back");
            }
            worker.unbreak(place);
        }
    }
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}

/// Include sections in each case git takes them, with `path` in each
/// case, in every file that can have one. As gix spells them they must be
/// answered.
#[test]
fn include_sections_in_any_case() {
    let mut worker = Worker::new(&[]);
    let target = worker.path(Place::Include2);
    let target = target.to_str().unwrap().replace('\\', "/");
    let gitdir = worker.repo.to_str().unwrap().replace('\\', "/");
    let conditional = format!("\"gitdir:{gitdir}/\"");
    let headers = [
        ("include".to_owned(), true),
        ("Include".to_owned(), false),
        ("INCLUDE".to_owned(), false),
        (format!("includeIf {conditional}"), true),
        (format!("includeif {conditional}"), false),
        (format!("INCLUDEIF {conditional}"), false),
        (format!("IncludeIf {conditional}"), false),
    ];
    for place in [Place::System, Place::Global, Place::Local, Place::Worktree] {
        for (header, gix_spelling) in &headers {
            for key in ["path", "Path", "PATH"] {
                let text = format!("[o]\n\tk = before\n[{header}]\n\t{key} = {target}\n");
                let included: &[u8] = b"[o]\n\tk = included\n";
                let texts = [(place, text.as_bytes()), (Place::Include2, included)];
                let native = worker.check(&texts, "o.k");
                assert!(
                    native || !gix_spelling,
                    "{place:?} [{header}] {key}: fell back"
                );
            }
        }
    }
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}

/// One file reached from two places: git reads it each time, gix once.
/// Files git does not open may be anything: an include target that is
/// missing (a `~/.gitconfig-work` meant for another machine), the target of
/// an `includeIf` whose condition does not hold, and `config.worktree`
/// without `extensions.worktreeConfig`. Each must be answered.
#[test]
fn files_git_does_not_open() {
    let mut worker = Worker::new(&[]);
    let home = worker.root.join("home");
    let gitdir = worker.repo.to_str().unwrap().replace('\\', "/");
    let cases = [
        ("[include]\n\tpath = ~/.gitconfig-work\n", None),
        ("[include]\n\tpath = missing.cfg\n", None),
        (
            "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/work.cfg\n",
            None,
        ),
        (
            "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/work.cfg\n",
            Some("work.cfg"),
        ),
        (
            "[includeIf \"onbranch:other\"]\n\tpath = ~/work.cfg\n",
            Some("work.cfg"),
        ),
        (
            &*format!("[includeIf \"gitdir:{gitdir}/\"]\n\tpath = ~/missing.cfg\n"),
            None,
        ),
    ];
    for (include, directory) in cases {
        let text = format!("[o]\n\tk = global\n{include}");
        worker.write(&[(Place::Global, text.as_bytes())]);
        if let Some(name) = directory {
            std::fs::create_dir_all(home.join(name)).unwrap();
        }
        let what = format!("{include:?} directory {directory:?}");
        assert!(worker.compare(&what, "o.k"), "{what}: fell back");
        if let Some(name) = directory {
            std::fs::remove_dir(home.join(name)).unwrap();
        }
    }
    // The same `includeIf` once it holds: git reads a directory as empty,
    // and dies on a loop of symbolic links.
    let text =
        format!("[o]\n\tk = global\n[includeIf \"gitdir:{gitdir}/\"]\n\tpath = ~/work.cfg\n");
    worker.write(&[(Place::Global, text.as_bytes())]);
    std::fs::create_dir_all(home.join("work.cfg")).unwrap();
    worker.compare("includeIf that holds, of a directory", "o.k");
    std::fs::remove_dir(home.join("work.cfg")).unwrap();
    #[cfg(unix)]
    for (condition, holds) in [
        ("gitdir:~/work/", false),
        (&*format!("gitdir:{gitdir}/"), true),
    ] {
        let text = format!("[o]\n\tk = global\n[includeIf \"{condition}\"]\n\tpath = ~/loop.cfg\n");
        worker.write(&[(Place::Global, text.as_bytes())]);
        std::os::unix::fs::symlink("loop.cfg", home.join("loop.cfg")).unwrap();
        let native = worker.compare(&format!("includeIf {condition} of a loop"), "o.k");
        assert!(
            native != holds,
            "includeIf {condition} of a loop: native {native}"
        );
        std::fs::remove_file(home.join("loop.cfg")).unwrap();
    }
    // `config.worktree` a directory, read only with the extension on.
    for on in ["false", "true"] {
        worker.write(&[(Place::Global, b"[o]\n\tk = global\n")]);
        let local = String::from_utf8(worker.base.clone()).unwrap();
        let local = local.replace("worktreeConfig = true", &format!("worktreeConfig = {on}"));
        std::fs::write(worker.path(Place::Local), local).unwrap();
        std::fs::create_dir_all(worker.path(Place::Worktree)).unwrap();
        let native = worker.compare(&format!("config.worktree directory, extension {on}"), "o.k");
        assert!(native || on == "true", "extension {on}: fell back");
        std::fs::remove_dir(worker.path(Place::Worktree)).unwrap();
    }
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}

/// git matches `gitdir:` against the real path of the git dir, gix against
/// the path it was given. Asked through a symbolic link, such a condition
/// is answered only when git agrees; other conditions always are.
#[cfg(unix)]
#[test]
fn gitdir_conditions_through_a_symbolic_link() {
    let mut worker = Worker::new(&[]);
    let real = worker.repo.clone();
    let link = worker.root.join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let (real_text, link_text) = (real.to_str().unwrap(), link.to_str().unwrap());
    let home = worker.root.join("home");
    std::fs::write(home.join("cond.cfg"), "[o]\n\tk = included\n").unwrap();
    for cwd in [&real, &link] {
        for condition in [
            None,
            Some("onbranch:nowhere".to_owned()),
            Some(format!("gitdir:{link_text}/")),
            Some(format!("gitdir:{real_text}/")),
            Some(format!("gitdir/i:{link_text}/")),
        ] {
            let include = condition.as_ref().map_or(String::new(), |condition| {
                format!("[includeIf \"{condition}\"]\n\tpath = ~/cond.cfg\n")
            });
            let text = format!("[o]\n\tk = global\n{include}");
            worker.write(&[(Place::Global, text.as_bytes())]);
            worker.repo.clone_from(cwd);
            let what = format!("cwd {cwd:?} condition {condition:?}");
            let native = worker.compare(&what, "o.k");
            worker.repo.clone_from(&real);
            let gitdir = condition
                .as_deref()
                .is_some_and(|c| c.starts_with("gitdir"));
            assert!(native || (gitdir && cwd == &link), "{what}: fell back");
        }
    }
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}

/// git takes `~/` and `./` in a condition from the real path of the home
/// directory and of the file, gix from the path it was given. gitd judges `~/`
/// and is native where the link makes no difference. It leaves `./` and
/// brackets to git, and must not take the file for one git does not open,
/// whether it could be read or not.
#[cfg(unix)]
#[test]
fn conditions_behind_symbolic_links() {
    use std::os::unix::fs::symlink;
    // The repository, the home (`alias` and `re` lead to the directory they
    // are in), the file its `.gitconfig` leads to, the condition, the file to
    // include, the name the repository is entered by, and whether it is native.
    #[rustfmt::skip]
    let cases = [
        ("repo", "", "x/config", "gitdir:~/repo/", "file", "repo", true),
        ("repo", "", "x/config", "gitdir:~/work/", "file", "repo", true),
        ("repo", "alias", "x/config", "gitdir:~/repo/", "file", "repo", false),
        ("repo", "alias", "x/config", "gitdir:~/work/", "file", "repo", true),
        ("repo", "re", "x/config", "gitdir:~/repo/", "file", "repo", false),
        ("x/repo", "x", ".gitconfig", "gitdir:./repo/", "x/repo", "repo", false),
        ("x/repo", "x", ".gitconfig", "gitdir:./repo/", "loop", "repo", false),
        ("x/repo", "y", ".gitconfig", "gitdir:./repo/", "file", "repo", false),
        ("base/repo", "", "base/.gitconfig", "gitdir/i:./[!R]*/", "base", "base/repo", false),
        ("aaa/project", "aaa", "bbb/.gitconfig", "gitdir:./project/", "file", "aaa/project", false),
        ("aaa/project", "bbb", "AAA/.gitconfig", "gitdir/i:./project/", "file", "aaa/project", false),
    ];
    for (repo, home, config, condition, target, pwd, native) in cases {
        let mut worker = Worker::new(&[("HOME", &format!("@/{home}"))]);
        let root = worker.root.clone();
        for dir in ["x", "y", "aaa", "bbb", "AAA", "base"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        if repo != "repo" {
            std::fs::rename(root.join("repo"), root.join(repo)).unwrap();
        }
        for (to, link) in [(".", "alias"), (".", "re"), ("loop", "loop"), (repo, pwd)] {
            if to != link || to == "loop" {
                symlink(to, root.join(link)).unwrap();
            }
        }
        std::fs::write(root.join("file"), "[o]\n\tk = included\n").unwrap();
        let path = root.join(target);
        let text = format!("[includeIf \"{condition}\"]\n\tpath = {}\n", path.display());
        std::fs::write(root.join(config), text).unwrap();
        symlink(root.join(config), root.join(home).join(".gitconfig")).unwrap();
        for cwd in [repo, pwd] {
            worker.enter(root.join(cwd), root.join(pwd));
            let what = format!("{home}/.gitconfig {condition} {target} from {cwd} as {pwd}");
            assert_eq!(worker.compare(&what, "o.k"), native, "{what}");
        }
        assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
    }
}

/// Without `HOME` git reads no `~/.gitconfig`, but gix asks the system for a
/// home directory. Git for Windows has `USERPROFILE`, as gix does.
#[test]
#[rustfmt::skip]
fn a_caller_without_a_home() {
    let homes = ["HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "XDG_CONFIG_HOME"];
    let global = b"[o]\n\tk = global\n[includeIf \"gitdir:~/\"]\n\tpath = conditional.cfg\n";
    let texts: &[(Place, &[u8])] = &[
        (Place::Xdg, b"[o]\n\tk = xdg\n"),
        (Place::Global, global),
        (Place::IncludeIf, b"[o]\n\tk = conditional\n"),
    ];
    for (extra, native) in [
        (None, false),
        (Some(("HOME", "")), false),
        (Some(("XDG_CONFIG_HOME", "@/xdg")), false),
        (Some(("GIT_CONFIG_GLOBAL", "@/home/.gitconfig")), false),
        (Some(("USERPROFILE", "@/home")), cfg!(windows)),
        (Some(("HOME", "@/home")), true),
    ] {
        let mut worker = Worker::without(&homes, extra.as_slice());
        worker.write(texts);
        assert_eq!(worker.compare(&format!("{extra:?}"), "o.k"), native, "{extra:?}");
        assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
    }
}

#[test]
fn one_file_in_two_places() {
    let texts: &[(Place, &[u8])] = &[
        (Place::System, b"[o]\n\tk = system\n"),
        (Place::Xdg, b"[o]\n\tk = xdg\n"),
        (Place::Global, b"[o]\n\tk = global\n"),
    ];
    let envs: &[&[(&str, &str)]] = &[
        &[("GIT_CONFIG_SYSTEM", "@/home/.gitconfig")],
        &[("GIT_CONFIG_SYSTEM", "@/xdg/git/config")],
        &[("GIT_CONFIG_GLOBAL", "@/system.cfg")],
        &[("GIT_CONFIG_GLOBAL", "@/repo/.git/config")],
        &[
            ("GIT_CONFIG_SYSTEM", "@/home/.gitconfig"),
            ("GIT_CONFIG_GLOBAL", "@/home/.gitconfig"),
        ],
    ];
    for extra in envs {
        let mut worker = Worker::new(extra);
        worker.write(texts);
        worker.check(texts, "o.k");
        assert!(worker.wrong.is_empty(), "{extra:?}: {:#?}", worker.wrong);
    }
    // The same file by two names, and included twice: read twice by both.
    let mut worker = Worker::new(&[]);
    #[cfg(unix)]
    {
        worker.write(&[(Place::Xdg, b"[o]\n\tk = xdg\n\tk = again\n")]);
        let global = worker.path(Place::Global);
        std::os::unix::fs::symlink(worker.path(Place::Xdg), &global).unwrap();
        worker.write(&[(Place::System, b"[o]\n\tk = system\n")]);
        std::fs::write(worker.path(Place::Xdg), "[o]\n\tk = xdg\n").unwrap();
        assert!(worker.compare("one file by two names", "o.k"));
        let _ = std::fs::remove_file(global);
    }
    let global = worker.path(Place::Global);
    let global = global.to_str().unwrap().replace('\\', "/");
    let local =
        format!("[include]\n\tpath = {global}\n[o]\n\tk = local\n[include]\n\tpath = {global}\n");
    let texts: [(Place, &[u8]); 2] = [
        (Place::Global, b"[o]\n\tk = global\n"),
        (Place::Local, local.as_bytes()),
    ];
    assert!(worker.check(&texts, "o.k"));
    assert!(worker.wrong.is_empty(), "{:#?}", worker.wrong);
}
