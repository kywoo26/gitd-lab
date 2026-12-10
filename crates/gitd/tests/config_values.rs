//! The configuration rules against git, generated from the rules.
//!
//! Every key the rules check (`gitd::config_rules::keys`) is set, one at a
//! time, to each value of a corpus for its kind: the spellings the kind
//! accepts and near misses (case, leading zeros, bases, units, ranges,
//! spaces, prefixes, missing and empty values). For each, every form is
//! sent to `gitd --stdio`. A fallback is always right; an in-process answer
//! must be what git prints, with nothing on stderr and exit code 0.
//! A key added to the rules is tried here without a change to this file.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Instant;

use gitd::config_rules::{Key, Value, keys};
use gitd_proto::env::{self, Env};
use gitd_proto::form;
use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use gitd_proto::request::Request;

/// Values every kind is tried with, and a key without `=`.
#[rustfmt::skip]
const NEAR_MISSES: &[&str] = &[
    "", " ", "bogus", "00", "08", "010", "0x10", "-1", "+1", "2147483648",
    "9223372036854775808", "TRUE", "True", " true", "true ",
];
#[rustfmt::skip]
const BOOL: &[&str] = &[
    "true", "false", "yes", "no", "on", "off", "1", "0", "2", "01", "Yes", "OFF", "1k",
];
const TEXT: &[&str] = &["x", "a b", "~/x", "%(prefix)/x"];
#[rustfmt::skip]
const NUMBERS: &[&str] = &[
    "0", "1", "9", "10", "1k", "1m", "1g", "1K", "1M", "1G", "1kb", "-0", "1.0", "-1k",
    "4294967296", "9223372036854775807", "-9223372036854775809",
];
#[rustfmt::skip]
const PATHS: &[&str] = &[
    "x", "./x", "~/x", "~", "~nobody/x", "%(prefix)/x", "/nowhere/x", "a*b", "a?b", "a<b", " x",
];
#[rustfmt::skip]
const COLOR_BOOLS: &[&str] = &[
    "never", "always", "auto", "Never", "AUTO", "Always", "true", "false", "1", "0", "2",
];
#[rustfmt::skip]
const COLORS: &[&str] = &[
    "red", "brightred", "bright red", "brightnormal", "brightdefault", "normal", "default", "Red",
    "RED", "red bold", "bold red", "red blue", "red blue green", "red  bold", " red", "#ff0000",
    "#FF0000", "#f00", "#ff00", "#gg0000", "0", "7", "8", "15", "16", "255", "256", "-1", "-2",
    "00", "07", "bold", "nobold", "no-bold", "NO-BOLD", "Bold", "noreset", "no-reset", "reset",
    "reset red", "ul blink reverse strike italic dim", "nostrike", "no-dim", "chartreuse",
];
#[rustfmt::skip]
const ABBREVS: &[&str] = &[
    "auto", "AUTO", "Auto", "no", "false", "off", "yes", "true", "on", "0", "1", "3", "4", "12",
    "40", "41", "04", "012", "0x10", "1k",
];
#[rustfmt::skip]
const DATES: &[&str] = &[
    "relative", "iso8601-strict", "iso-strict", "iso8601", "iso", "rfc2822", "rfc", "short",
    "default", "human", "raw", "unix", "local", "iso-local", "relative-local", "default-local",
    "local-local", "unix-local", "format:%Y", "format-local:%Y", "format:", "format", "auto:iso",
    "auto:", "ISO", "Iso", "iso ", "isox",
];

/// The values to try for a kind, near misses included.
fn corpus(kind: Value) -> Vec<Option<String>> {
    let mut values: Vec<String> = match kind {
        Value::Unread | Value::Text => owned(TEXT),
        Value::Bool => owned(BOOL),
        Value::BoolOr(words) => BOOL
            .iter()
            .copied()
            .chain(spellings(words))
            .map(String::from)
            .collect(),
        Value::OneOf(words) => spellings(words).map(String::from).collect(),
        Value::BoolOrInt(min, max) => owned(BOOL)
            .into_iter()
            .chain(corpus(Value::Int(min, max)).into_iter().flatten())
            .collect(),
        Value::Int(min, max) => {
            let (min, max) = (i128::from(min), i128::from(max));
            let ends = [min, max, min - 1, max + 1].map(|n| n.to_string());
            owned(NUMBERS).into_iter().chain(ends).collect()
        }
        Value::Path => owned(PATHS),
        Value::ColorBool => owned(COLOR_BOOLS),
        Value::Color => owned(COLORS),
        Value::Abbrev => owned(ABBREVS),
        Value::Date => owned(DATES),
    };
    values.extend(owned(NEAR_MISSES));
    let mut values: Vec<Option<String>> = values.into_iter().map(Some).collect();
    values.push(None);
    values.sort();
    values.dedup();
    values
}

fn owned(words: &[&str]) -> Vec<String> {
    words.iter().map(|&word| word.to_owned()).collect()
}

/// Each word as written, in other cases, and with a letter or space more.
fn spellings(words: &'static [&'static str]) -> impl Iterator<Item = &'static str> {
    words.iter().flat_map(|&word| {
        let upper: &'static str = word.to_ascii_uppercase().leak();
        let mut capital = word.to_owned();
        capital[..1].make_ascii_uppercase();
        let more: &'static str = format!("{word}x").leak();
        let spaced: &'static str = format!("{word} ").leak();
        [word, upper, capital.leak(), more, spaced]
    })
}

/// The environment of both git and the daemon: no `GIT_*` of the caller,
/// a home of its own, no system configuration.
fn environment(home: &Path) -> BTreeMap<OsString, OsString> {
    let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy().to_ascii_uppercase();
            !name.starts_with("GIT_") && name != "XDG_CONFIG_HOME"
        })
        .collect();
    vars.insert("HOME".into(), home.into());
    vars.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    vars.insert("LC_ALL".into(), "C".into());
    vars
}

/// The status form `form::examples` has no example of: the first porcelain
/// format reads the same settings another way.
const STATUS_V1: &[&str] = &["status", "-z", "-uall"];

struct Worker {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    config: PathBuf,
    base: Vec<u8>,
    vars: BTreeMap<OsString, OsString>,
    env: Env,
    daemon: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Worker {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (repo, home) = (dir.path().join("repo"), dir.path().join("home"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let vars = environment(&home);
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env_clear()
                .envs(&vars)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        // A file to change and one to find, for the forms that look at the
        // work tree.
        std::fs::write(repo.join("tracked.txt"), "one\r\ntwo\n").unwrap();
        git(&["add", "tracked.txt"]);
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
        std::fs::write(repo.join("tracked.txt"), "one\r\ntwo\nthree\r\n").unwrap();
        std::fs::create_dir(repo.join("new")).unwrap();
        std::fs::write(repo.join("new/\u{d55c}.txt"), "untracked\n").unwrap();
        let config = repo.join(".git/config");
        let base = std::fs::read(&config).unwrap();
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
            _dir: dir,
            repo,
            config,
            base,
            vars,
            env,
            daemon,
            input,
            output,
        }
    }

    fn set(&self, key: &Key, value: Option<&str>) {
        let mut text = self.base.clone();
        match &key.subsection {
            Some(subsection) => writeln!(text, "[{} \"{subsection}\"]", key.section),
            None => writeln!(text, "[{}]", key.section),
        }
        .unwrap();
        match value {
            Some(value) => {
                let quoted = value.replace('\\', "\\\\").replace('"', "\\\"");
                writeln!(text, "\t{} = \"{quoted}\"", key.name)
            }
            None => writeln!(text, "\t{}", key.name),
        }
        .unwrap();
        std::fs::write(&self.config, text).unwrap();
    }

    /// The daemon's stdout, or `None` for a fallback.
    fn ask(&mut self, argv: &[&str]) -> Option<Vec<u8>> {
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

    fn git(&self, argv: &[&str]) -> std::process::Output {
        Command::new("git")
            .args(argv)
            .current_dir(&self.repo)
            .env_clear()
            .envs(&self.vars)
            .output()
            .unwrap()
    }

    /// Tries every value of `key`. Returns what was tried and what differed.
    ///
    /// Every value meets every form where a git process is cheap. On
    /// Windows one costs some twenty times more, and the whole product no
    /// longer fits the time CI gives a job; there every value meets one
    /// form, each in turn. Values are checked by the same code on both.
    fn try_key(&mut self, key: &Key) -> (usize, usize, Vec<String>) {
        let (mut tried, mut native, mut wrong) = (0, 0, Vec::new());
        let examples = form::examples().into_iter().map(|(_, argv)| argv);
        let forms: Vec<&[&str]> = examples.chain([STATUS_V1]).collect();
        // Keys with few values start at different forms.
        let first = key.section.len() + key.name.len();
        for (turn, value) in corpus(key.value).into_iter().enumerate() {
            self.set(key, value.as_deref());
            let one = [forms[(first + turn) % forms.len()]];
            let chosen = if cfg!(windows) { &one[..] } else { &forms[..] };
            for &argv in chosen {
                tried += 1;
                let Some(stdout) = self.ask(argv) else {
                    continue;
                };
                native += 1;
                let git = self.git(argv);
                if git.status.code() != Some(0) || !git.stderr.is_empty() || git.stdout != stdout {
                    let place = key
                        .subsection
                        .as_ref()
                        .map_or(String::new(), |s| format!(" \"{s}\""));
                    wrong.push(format!(
                        "[{}{place}] {} = {value:?}, git {}: code {:?}, stderr {:?}",
                        key.section,
                        key.name,
                        argv.join(" "),
                        git.status.code(),
                        String::from_utf8_lossy(&git.stderr),
                    ));
                }
            }
        }
        (tried, native, wrong)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[test]
#[expect(
    clippy::print_stderr,
    reason = "the counts and the time are the test's report"
)]
fn every_checked_key_and_value_matches_git_or_falls_back() {
    let start = Instant::now();
    let keys = keys();
    assert!(keys.len() > 100, "{} keys", keys.len());
    let workers = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8);
    let chunk = keys.len().div_ceil(workers);
    let results: Vec<(usize, usize, Vec<String>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = keys
            .chunks(chunk)
            .map(|keys| {
                scope.spawn(move || {
                    let mut worker = Worker::new();
                    let mut total = (0, 0, Vec::new());
                    for key in keys {
                        let (tried, native, wrong) = worker.try_key(key);
                        total.0 += tried;
                        total.1 += native;
                        total.2.extend(wrong);
                    }
                    total
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    let tried: usize = results.iter().map(|r| r.0).sum();
    let native: usize = results.iter().map(|r| r.1).sum();
    let wrong: Vec<&String> = results.iter().flat_map(|r| &r.2).collect();
    eprintln!(
        "{} keys, {tried} requests, {native} answered in-process and run by git, {:.1?}",
        keys.len(),
        start.elapsed()
    );
    assert!(native > 0);
    assert!(
        wrong.is_empty(),
        "{} differ from git:\n{}",
        wrong.len(),
        wrong
            .iter()
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}
