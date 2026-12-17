//! The `log` template form against git, generated: commits written byte
//! by byte (idents, messages, encodings, parents), mailmaps, refs and HEAD
//! combined, and for each the form sent to `gitd --stdio`. A fallback is
//! always right; an in-process answer must be git's stdout, stderr and
//! exit code. Plain cases must be answered in-process.

#![expect(clippy::string_slice, reason = "Fixture object IDs are ASCII hex")]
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

const FORMAT: &str = "--format=%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B";
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
const AUTHOR: &[u8] = b"A U Thor <author@x> 1700000000 +0900";

/// The call VS Code makes, for two commits: the case's and its parent.
fn vscode(count: &str) -> Vec<String> {
    let argv = [
        "-c",
        "i18n.logOutputEncoding=UTF-8",
        "log",
        "-n",
        count,
        FORMAT,
        "-z",
    ];
    argv.iter().map(|&arg| arg.to_owned()).collect()
}

/// `author` lines after `author `.
#[rustfmt::skip]
const IDENTS: &[&[u8]] = &[
    AUTHOR, b"Commit Name <commit@d> 1 +0000", b"commit name <COMMIT@D> 1 +0000",
    b"Other <commit@d> 1 +0000", b"Spaced   Name  \t<spaced@x> 1 +0000", b" Lead <lead@x> 1 +0000",
    b"<noname@x> 1 +0000", b"Empty <> 1 +0000", b"Weird <w@x> y> 0001 -0000",
    b"\xc3\x9cn\xc3\xaf <\xc3\xbc@x> 1 +0000", b"Lat\xe9 <latin@x> 1 +0000", b"Two <a@x> <b@x> 1 +0000",
    b"NoZone <nz@x> 1", b"NoDate <nd@x>", b"Broken w@x> 1 +0000", b"Late <l@x> 1 x",
];

/// `.mailmap` contents.
#[rustfmt::skip]
const MAILMAPS: &[&[u8]] = &[
    b"Proper Name <commit@d>\n", b"<proper@d> <commit@d>\n", b"Proper Name <proper@d> <commit@d>\n",
    b"Proper Name <proper@d> Commit Name <commit@d>\n",
    b"Proper Name <proper@d> Commit Name <commit@d>\nSimple <simple@d> <commit@d>\n",
    b"# comment\n\nP <p@x> <spaced@x>\nE <e@x> <>\nN <n@x> <noname@x>\n \xc3\x9c <u@x> <\xc3\xbc@x>\n",
    b"A <a@x>\r\nB <b@x> <lead@x>\r\nC <c@x> <W@X>", b"<a@x> # not <b@x>\n", b"Bad <>\nNo email\n",
    b"Proper <proper@d> <author@x>\nOther <other@d> <AUTHOR@X>\n",
    b"P1 <p1@d> Commit Name <commit@d>\nP2 <p2@d> commit name <COMMIT@D>\n",
];

#[rustfmt::skip]
const MESSAGES: &[&[u8]] = &[
    b"", b"subject", b"subject\n", b"subject\n\nbody\n\n", b"\n\nx", b"\xff\xfe broken\n",
    b"crlf\r\n\r\nbody\r\n", b"\xed\x95\x9c\xea\xb8\x80\n", b"nul\0x\n", b"tab\tand %H\n",
];

const ENCODINGS: &[Option<&str>] = &[
    None,
    Some("UTF-8"),
    Some("utf8"),
    Some("ISO-8859-1"),
    Some("bogus"),
];

fn environment(dir: &Path) -> BTreeMap<OsString, OsString> {
    let mut vars: BTreeMap<OsString, OsString> = std::env::vars_os()
        .filter(|(name, _)| {
            let name = name.to_string_lossy().to_ascii_uppercase();
            !name.starts_with("GIT_") && name != "XDG_CONFIG_HOME"
        })
        .collect();
    vars.insert("HOME".into(), dir.join("home").into());
    vars.insert("GIT_CONFIG_NOSYSTEM".into(), "1".into());
    vars.insert("LC_ALL".into(), "C".into());
    vars
}

struct Worker {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    git_dir: PathBuf,
    config: Vec<u8>,
    base: String,
    vars: BTreeMap<OsString, OsString>,
    env: Env,
    daemon: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    native: usize,
    wrong: Vec<String>,
}

impl Worker {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(dir.path().join("home")).unwrap();
        let vars = environment(dir.path());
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
        let git_dir = repo.join(".git");
        let mut worker = Self {
            _dir: dir,
            repo,
            git_dir,
            config: Vec::new(),
            base: String::new(),
            vars,
            env,
            daemon,
            input,
            output,
            native: 0,
            wrong: Vec::new(),
        };
        worker.git(&["init", "-q", "--initial-branch=main"], None);
        worker.config = std::fs::read(worker.git_dir.join("config")).unwrap();
        worker.base = worker.commit(AUTHOR, b"", b"base\n", &[]);
        worker
    }

    fn git(&self, args: &[&str], stdin: Option<&[u8]>) -> Output {
        let mut git = Command::new("git");
        git.args(args)
            .current_dir(&self.repo)
            .env_clear()
            .envs(&self.vars)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = git.spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        input.write_all(stdin.unwrap_or_default()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    }

    fn object(&self, kind: &str, raw: &[u8]) -> String {
        let args = ["hash-object", "-t", kind, "-w", "--stdin", "--literally"];
        let done = self.git(&args, Some(raw));
        assert!(done.status.success(), "{done:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, author: &[u8], headers: &[u8], message: &[u8], parents: &[&str]) -> String {
        let mut raw = format!("tree {EMPTY_TREE}\n").into_bytes();
        for parent in parents {
            raw.extend_from_slice(format!("parent {parent}\n").as_bytes());
        }
        raw.extend_from_slice(b"author ");
        raw.extend_from_slice(author);
        raw.extend_from_slice(b"\ncommitter C O Mitter <c@x> 1700000001 +0000\n");
        raw.extend_from_slice(headers);
        raw.push(b'\n');
        raw.extend_from_slice(message);
        self.object("commit", &raw)
    }

    fn tag(&self, name: &str, target: &str, kind: &str) -> String {
        let raw =
            format!("object {target}\ntype {kind}\ntag {name}\ntagger T <t@x> 1 +0000\n\nt\n");
        self.object("tag", raw.as_bytes())
    }

    /// Every ref, the mailmap and the configuration as they were; `main` at
    /// `head` with HEAD on it.
    fn reset(&self, head: &str) {
        let refs = self.git_dir.join("refs");
        let _ = std::fs::remove_dir_all(&refs);
        let _ = std::fs::remove_file(self.git_dir.join("packed-refs"));
        let mailmap = self.repo.join(".mailmap");
        let _ = std::fs::remove_file(&mailmap).or_else(|_| std::fs::remove_dir_all(&mailmap));
        std::fs::write(self.git_dir.join("config"), &self.config).unwrap();
        self.set_ref("refs/heads/main", head);
        self.set_ref("HEAD", "ref: refs/heads/main");
    }

    /// Writes a loose ref: an id, or `ref: <name>`.
    fn set_ref(&self, name: &str, target: &str) {
        let path = self.git_dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("{target}\n")).unwrap();
    }

    fn ask(&mut self, argv: &[String]) -> Option<Output> {
        let request = Request {
            cwd: self.repo.to_str().unwrap().to_owned(),
            argv: argv.to_vec(),
            env: Some(self.env.clone()),
        };
        self.input.write_all(request.to_line().as_bytes()).unwrap();
        self.input.flush().unwrap();
        let mut stdout = Vec::new();
        loop {
            match read_frame(&mut self.output).unwrap() {
                Frame::Data(Stream::Stdout, bytes) => stdout.extend_from_slice(&bytes),
                Frame::Fallback => {
                    assert!(stdout.is_empty(), "fell back after output");
                    return None;
                }
                Frame::Exit { code, route } => {
                    assert_eq!(route, Route::Native);
                    assert_eq!(code, 0);
                    return Some(Output {
                        status: success(),
                        stdout,
                        stderr: Vec::new(),
                    });
                }
                other => unreachable!("{other:?}"),
            }
        }
    }

    /// Runs `argv` both ways. Returns whether the daemon answered.
    fn check(&mut self, case: &str, argv: &[String]) -> bool {
        let Some(native) = self.ask(argv) else {
            return false;
        };
        self.native += 1;
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        let git = self.git(&words, None);
        testkit::record_comparison("stdio", case, &words);
        if (&git.status, &git.stdout, &git.stderr)
            != (&native.status, &native.stdout, &native.stderr)
        {
            let lossy = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            self.wrong.push(format!(
                "{case} {argv:?}:\n git    {:?} {:?} {:?}\n daemon {:?}",
                git.status,
                lossy(&git.stdout),
                lossy(&git.stderr),
                lossy(&native.stdout),
            ));
        }
        true
    }

    fn report(&self) {
        assert!(
            self.wrong.is_empty(),
            "{} differ:\n{}",
            self.wrong.len(),
            self.wrong.join("\n")
        );
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[cfg(unix)]
fn success() -> std::process::ExitStatus {
    std::os::unix::process::ExitStatusExt::from_raw(0)
}

#[cfg(windows)]
fn success() -> std::process::ExitStatus {
    std::os::windows::process::ExitStatusExt::from_raw(0)
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn idents_under_every_mailmap() {
    let mut worker = Worker::new();
    let argv = vscode("2");
    for author in IDENTS {
        let base = worker.base.clone();
        let commit = worker.commit(author, b"", b"m\n", &[&base]);
        worker.reset(&commit);
        let plain = *author == AUTHOR;
        let native = worker.check(&format!("author {}", lossy(author)), &argv);
        assert!(native || !plain, "a plain commit fell back");
        for mailmap in MAILMAPS {
            worker.reset(&commit);
            std::fs::write(worker.repo.join(".mailmap"), mailmap).unwrap();
            let case = format!("author {} mailmap {}", lossy(author), lossy(mailmap));
            let native = worker.check(&case, &argv);
            assert!(native || !plain, "{case}: fell back");
        }
    }
    worker.report();
}

/// Templates of ids only, of the message only, and of everything.
const TEMPLATES: [&str; 3] = ["--format=%H", "--format=%B", FORMAT];

/// `log.mailmap` as the configuration file spells it: unset, on (also
/// without a value), off (also as an empty value).
const MAILMAP_SETTINGS: [&str; 6] = [
    "",
    "[log]\n\tmailmap = true\n",
    "[log]\n\tmailmap\n",
    "[log]\n\tmailmap = false\n",
    "[log]\n\tmailmap =\n",
    "[log]\n\tmailmap = 0\n",
];

/// A mailmap git reads, and ways it cannot read one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MailmapCase {
    Fine,
    LongLine,
    Directory,
    /// `mailmap.file` names nothing: git reads no file and says nothing.
    MissingMailmapFile,
    /// `mailmap.file` names a file at the top of the work tree.
    ReadableMailmapFile,
    IncludedMailmapFile,
    #[cfg(unix)]
    SymbolicLink,
    /// `mailmap.file` is a loop of symbolic links: git reports it.
    #[cfg(unix)]
    MailmapFileLoop,
}

impl MailmapCase {
    const ALL: &[Self] = &[
        Self::Fine,
        Self::LongLine,
        Self::Directory,
        Self::MissingMailmapFile,
        Self::ReadableMailmapFile,
        Self::IncludedMailmapFile,
        #[cfg(unix)]
        Self::SymbolicLink,
        #[cfg(unix)]
        Self::MailmapFileLoop,
    ];

    fn apply(self, worker: &Worker) {
        let mailmap = worker.repo.join(".mailmap");
        match self {
            Self::Fine => std::fs::write(mailmap, "P <p@x> <author@x>\n").unwrap(),
            Self::LongLine => {
                let long = format!("{} <author@x>\n", "x".repeat(1100));
                std::fs::write(mailmap, long).unwrap();
            }
            Self::Directory => std::fs::create_dir(mailmap).unwrap(),
            Self::MissingMailmapFile => {
                worker.git(&["config", "mailmap.file", "nowhere.txt"], None);
            }
            Self::ReadableMailmapFile => {
                std::fs::write(worker.repo.join("map.txt"), "P <p@x> <author@x>\n").unwrap();
                worker.git(&["config", "mailmap.file", "map.txt"], None);
            }
            Self::IncludedMailmapFile => {
                append(&worker.git_dir.join("config"), "[Include]\n\tpath = inc\n");
                let inc = worker.git_dir.join("inc");
                std::fs::write(inc, "[mailmap]\n\tfile = map.txt\n").unwrap();
            }
            #[cfg(unix)]
            Self::SymbolicLink => {
                let target = worker.repo.join("map");
                std::fs::write(&target, "P <p@x> <author@x>\n").unwrap();
                std::os::unix::fs::symlink(&target, mailmap).unwrap();
            }
            #[cfg(unix)]
            Self::MailmapFileLoop => {
                let looped = worker.repo.join("loop.txt");
                let _ = std::fs::remove_file(&looped);
                std::os::unix::fs::symlink("loop.txt", looped).unwrap();
                worker.git(&["config", "mailmap.file", "loop.txt"], None);
            }
        }
    }
}

fn append(path: &Path, text: &str) {
    let mut all = std::fs::read(path).unwrap();
    all.extend_from_slice(text.as_bytes());
    std::fs::write(path, all).unwrap();
}

#[test]
fn mailmaps_git_reads_otherwise_fall_back() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    for &case in MailmapCase::ALL {
        for setting in MAILMAP_SETTINGS {
            for template in TEMPLATES {
                worker.reset(&base);
                let _ = std::fs::remove_file(worker.git_dir.join("inc"));
                append(&worker.git_dir.join("config"), setting);
                case.apply(&worker);
                let argv = ["log", "-n", "1", template].map(str::to_owned);
                let name = format!("{case:?} {setting:?} {template}");
                let native = worker.check(&name, &argv);
                // A mailmap is read only when the template or the setting
                // asks for it. Read to map with, only `.mailmap` itself is
                // answered; read for nothing, any file git opens quietly.
                // An include section spelled otherwise falls back in any
                // case.
                let off = setting.contains("false")
                    || setting.ends_with("=\n")
                    || setting.contains("= 0");
                let maps = template == FORMAT;
                let opens = matches!(
                    case,
                    MailmapCase::Fine
                        | MailmapCase::LongLine
                        | MailmapCase::MissingMailmapFile
                        | MailmapCase::ReadableMailmapFile
                );
                let must = case != MailmapCase::IncludedMailmapFile
                    && (case == MailmapCase::Fine || (!maps && (off || opens)));
                assert!(native || !must, "{name}: fell back");
            }
        }
    }
    worker.report();
}

#[test]
fn messages_in_every_encoding() {
    let mut worker = Worker::new();
    let argv = vscode("2");
    for message in MESSAGES {
        for encoding in ENCODINGS {
            let headers = encoding.map_or(String::new(), |name| format!("encoding {name}\n"));
            let base = worker.base.clone();
            let commit = worker.commit(AUTHOR, headers.as_bytes(), message, &[&base]);
            worker.reset(&commit);
            let case = format!("message {:?} encoding {encoding:?}", lossy(message));
            let native = worker.check(&case, &argv);
            let plain = *message == b"subject\n" && encoding.is_none();
            assert!(native || !plain, "{case}: fell back");
        }
    }
    // A header without the empty line after it, and a second author.
    for raw in [
        format!("tree {EMPTY_TREE}\nauthor A <a> 1 +0000\ncommitter C <c> 1 +0000\n"),
        format!("tree {EMPTY_TREE}\nauthor A <a> 1 +0000\ncommitter C <c> 1 +0000"),
        format!(
            "tree {EMPTY_TREE}\nauthor A <a> 1 +0000\ncommitter C <c> 1 +0000\nauthor B <b> 2 +0000\n\nm\n"
        ),
    ] {
        let commit = worker.object("commit", raw.as_bytes());
        worker.reset(&commit);
        worker.check(&format!("raw {raw:?}"), &argv);
    }
    worker.report();
}

/// Refs that may point at the commit, each in turn on or off.
const REFS: [&str; 8] = [
    "refs/heads/feature",
    "refs/tags/v1",
    "refs/tags/v2",
    "refs/tags/v3",
    "refs/remotes/origin/main",
    "refs/remotes/origin/HEAD",
    "refs/stash",
    "refs/notes/commits",
];

#[test]
fn every_combination_of_refs_and_head() {
    let mut worker = Worker::new();
    let argv = vscode("2");
    let base = worker.base.clone();
    let commit = worker.commit(AUTHOR, b"", b"tip\n", &[&base]);
    let annotated = worker.tag("v2", &commit, "commit");
    let inner = worker.tag("inner", &commit, "commit");
    let nested = worker.tag("v3", &inner, "tag");
    for set in 0..1_u32 << REFS.len() {
        for detached in [false, true] {
            worker.reset(&commit);
            worker.set_ref("refs/heads/old", &base);
            worker.set_ref("refs/tags/base", &base);
            let mut names = Vec::new();
            for (bit, name) in REFS.iter().enumerate() {
                if set & (1 << bit) == 0 {
                    continue;
                }
                let target = match *name {
                    "refs/tags/v2" => annotated.clone(),
                    "refs/tags/v3" => nested.clone(),
                    "refs/remotes/origin/HEAD" => "ref: refs/remotes/origin/main".to_owned(),
                    _ => commit.clone(),
                };
                worker.set_ref(name, &target);
                names.push(*name);
            }
            if detached {
                worker.set_ref("HEAD", &commit);
            }
            let case = format!("refs {names:?} detached {detached}");
            // A dangling origin/HEAD falls back.
            let dangling = names.contains(&"refs/remotes/origin/HEAD")
                && !names.contains(&"refs/remotes/origin/main");
            let native = worker.check(&case, &argv);
            assert!(native || dangling, "{case}: fell back");
        }
    }
    worker.report();
}

#[test]
fn decoration_settings_and_odd_refs() {
    let mut worker = Worker::new();
    let argv = vscode("2");
    let base = worker.base.clone();
    let commit = worker.commit(AUTHOR, b"", "tip \u{e9}\n".as_bytes(), &[&base]);
    let settings: &[(&str, &str)] = &[
        ("log.excludeDecoration", "refs/tags"),
        ("log.decorate", "full"),
        ("log.decorate", "short"),
        ("log.initialDecorationSet", "all"),
        ("log.showSignature", "false"),
        ("i18n.logOutputEncoding", "ISO-8859-1"),
        ("i18n.commitEncoding", "ISO-8859-1"),
        ("core.abbrev", "12"),
    ];
    for (key, value) in settings {
        worker.reset(&commit);
        worker.set_ref("refs/tags/v1", &commit);
        worker.git(&["config", key, value], None);
        worker.check(&format!("{key}={value}"), &argv);
        // Without `-c`, the configured encoding is the output's.
        worker.check(&format!("{key}={value} without -c"), &argv[2..]);
    }
    let odd: &[(&str, &str)] = &[
        ("refs/stash/x", "commit"),
        ("refs/heads/refs/tags/x", "commit"),
        (
            "refs/tags/missing",
            "1111111111111111111111111111111111111111",
        ),
        ("refs/heads/garbage", "garbage"),
        ("refs/heads/link", "ref: refs/heads/main"),
        ("refs/prefetch/remotes/origin/main", "commit"),
    ];
    for (name, target) in odd {
        worker.reset(&commit);
        let target = if *target == "commit" {
            commit.as_str()
        } else {
            target
        };
        worker.set_ref(name, target);
        worker.check(&format!("ref {name}"), &argv);
    }
    // A branch at a tag object decorates the commit as a tag.
    worker.reset(&commit);
    let tag = worker.tag("v1", &commit, "commit");
    worker.set_ref("refs/heads/tagged", &tag);
    assert!(worker.check("branch at a tag", &argv));
    // HEAD on a branch through another symbolic ref.
    worker.reset(&commit);
    worker.set_ref("refs/heads/link", "ref: refs/heads/main");
    worker.set_ref("HEAD", "ref: refs/heads/link");
    worker.check("HEAD through a symbolic ref", &argv);
    // A tag of a tree, and refs in packed-refs.
    worker.reset(&commit);
    let tree_tag = worker.tag("t", EMPTY_TREE, "tree");
    worker.set_ref("refs/tags/tree", &tree_tag);
    worker.set_ref("refs/tags/v1", &commit);
    assert!(worker.check("tag of a tree", &argv));
    worker.git(&["pack-refs", "--all"], None);
    assert!(worker.check("packed refs", &argv));
    worker.report();
}

#[test]
fn merges_and_every_shape_of_output() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    let one = worker.commit(AUTHOR, b"", b"one\n", &[&base]);
    let two = worker.commit(AUTHOR, b"", b"two", &[&base]);
    let merge = worker.commit(AUTHOR, b"", b"merge\n", &[&one, &two]);
    let octopus = worker.commit(AUTHOR, b"", b"", &[&merge, &one, &two]);
    let root = worker.commit(AUTHOR, b"", b"root\n", &[]);
    let tip = worker.commit(AUTHOR, b"", b"tip\n", &[&octopus, &root]);
    worker.reset(&tip);
    worker.set_ref("refs/tags/v1", &merge);
    let templates = [
        FORMAT,
        "--format=tformat:%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
        "--format=format:%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
        "--pretty=%B",
        "--format=%P",
        "--format=[%D]%%%n",
        "--format=%H%x00%s%x00%P",
        "--format=%aN <%aE> %at %ct",
    ];
    for template in templates {
        for count in ["0", "1", "3", "10"] {
            for (c, z) in [(true, true), (true, false), (false, true), (false, false)] {
                let mut argv: Vec<String> = Vec::new();
                if c {
                    argv.extend(["-c".into(), "i18n.logOutputEncoding=UTF-8".into()]);
                }
                argv.extend(["log".into(), "-n".into(), count.into(), template.into()]);
                if z {
                    argv.push("-z".into());
                }
                assert!(
                    worker.check(&format!("{template} {count}"), &argv),
                    "{argv:?}"
                );
            }
        }
    }
    worker.report();
}

/// Encoding names, and whether git takes them for UTF-8.
const OUTPUT_ENCODINGS: [(&str, bool); 8] = [
    ("UTF-8", true),
    ("utf8", true),
    ("Utf-8", true),
    ("UTF8", true),
    ("UTF-16LE", false),
    ("ISO-8859-1", false),
    ("cp949", false),
    ("euc-kr", false),
];

#[test]
fn output_encodings_under_every_template() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    let commit = worker.commit(AUTHOR, b"", "tip \u{e9}\n".as_bytes(), &[&base]);
    let keys = ["i18n.logOutputEncoding", "i18n.commitEncoding"];
    let templates = ["--format=%H", "--format=tformat:text%%", FORMAT];
    // One key set; both, the output key deciding; one key twice, the last
    // deciding.
    let mut settings: Vec<(Vec<(&str, &str)>, bool)> = Vec::new();
    for key in keys {
        for (value, utf8) in OUTPUT_ENCODINGS {
            settings.push((vec![(key, value)], utf8));
        }
    }
    let [output, commit_key] = keys;
    settings.extend([
        (vec![(output, "UTF-8"), (commit_key, "cp949")], true),
        (vec![(commit_key, "cp949"), (output, "UTF-8")], true),
        (vec![(output, "cp949"), (commit_key, "UTF-8")], false),
        (vec![(output, "cp949"), (output, "UTF-8")], true),
        (vec![(output, "UTF-8"), (output, "cp949")], false),
        (vec![(commit_key, "cp949"), (commit_key, "utf8")], true),
        (vec![(commit_key, "utf8"), (commit_key, "euc-kr")], false),
    ]);
    for (values, utf8) in settings {
        worker.reset(&commit);
        for (key, value) in &values {
            worker.git(&["config", "--add", key, value], None);
        }
        for template in templates {
            let with_c = [
                "-c",
                "i18n.logOutputEncoding=UTF-8",
                "log",
                "-n",
                "2",
                template,
            ]
            .map(str::to_owned);
            let case = format!("{values:?} {template}");
            assert!(worker.check(&case, &with_c), "{case}: fell back with -c");
            let native = worker.check(&format!("{case} without -c"), &with_c[2..]);
            assert!(native || !utf8, "{case}: fell back without -c");
        }
    }
    worker.report();
}

#[test]
fn tags_of_every_declared_and_actual_type() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    let commit = worker.commit(AUTHOR, b"", b"tip\n", &[&base]);
    let blob = worker.object("blob", b"blob\n");
    let inner = worker.tag("inner", &commit, "commit");
    let targets = [
        ("commit", commit.clone()),
        ("tree", EMPTY_TREE.to_owned()),
        ("blob", blob),
        ("tag", inner),
    ];
    let argv = vscode("2");
    for (actual, target) in &targets {
        for declared in ["commit", "tree", "blob", "tag", "bogus", "Commit"] {
            let tag = worker.tag("v1", target, declared);
            // Directly, and inside a well-formed tag of a tag.
            let outer = worker.tag("outer", &tag, "tag");
            for (how, name) in [("direct", &tag), ("nested", &outer)] {
                worker.reset(&commit);
                worker.set_ref("refs/tags/v1", name);
                let case = format!("{how} tag declared {declared} of a {actual}");
                let native = worker.check(&case, &argv);
                assert!(native || declared != *actual, "{case}: fell back");
            }
        }
    }
    // Tags git reads in part: it skips the ref, or decorates with it.
    let short = &commit[..39];
    let malformed = [
        format!("object {commit}\ntype commit\n\nno tag line\n"),
        format!("object {}\ntype commit\ntag v1\n", commit.to_uppercase()),
        format!("object {commit}\ntype commit\ntag v1"),
        format!("object {commit}\ntype commit\n"),
        format!("object {commit}\ntype tag\ntag \n"),
        format!("object {commit}x\ntype commit\ntag v1\n\nmessage\n"),
        format!("object {short}\ntype commit\ntag v1\n\nmessage here\n"),
        // git reads the type up to a NUL.
        format!("object {commit}\ntype commit\0x\ntag v1\n\nmessage\n"),
        // A type of 20 bytes is not read; of 19 it is, and unknown.
        format!("object {commit}\ntype commitcommitcommitco\ntag v1\n\nm\n"),
        format!("type commit\nobject {commit}\ntag v1\n\nmessage\n"),
    ];
    for raw in malformed {
        worker.reset(&commit);
        let tag = worker.object("tag", raw.as_bytes());
        worker.set_ref("refs/tags/v1", &tag);
        assert!(worker.check(&format!("tag {raw:?}"), &argv), "{raw:?}");
    }
    worker.reset(&commit);
    let raw = format!("object {commit}\ntype commitcommitcommitc\ntag v1\n\nm\n");
    let tag = worker.object("tag", raw.as_bytes());
    worker.set_ref("refs/tags/v1", &tag);
    worker.check("unknown type of 19 bytes", &argv);
    worker.reset(&commit);
    let raw = format!("object {commit}\ntype tree\0commit\ntag v1\n\nm\n");
    let tag = worker.object("tag", raw.as_bytes());
    worker.set_ref("refs/tags/v1", &tag);
    worker.check("a tree up to the NUL", &argv);
    worker.report();
}

/// A commit-graph git loads is answered; one it reports on stderr as it
/// loads it falls back (`native::commit_graph`).
#[test]
fn commit_graphs_git_loads_and_cannot_load() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    let commit = worker.commit(AUTHOR, b"", b"tip\n", &[&base]);
    worker.reset(&commit);
    let graph = worker.git_dir.join("objects/info/commit-graph");
    let forms = [
        vscode("2"),
        ["log", "-n", "2", "--format=%H"]
            .map(str::to_owned)
            .to_vec(),
    ];
    // Ours first: the file git writes is read-only.
    std::fs::write(&graph, "oops").unwrap();
    for argv in &forms {
        assert!(!worker.check("four bytes", argv), "{argv:?}: answered");
    }
    std::fs::remove_file(&graph).unwrap();
    let done = worker.git(&["commit-graph", "write", "--reachable"], None);
    assert!(done.status.success(), "{done:?}");
    for argv in &forms {
        assert!(worker.check("written by git", argv), "{argv:?}: fell back");
    }
    worker.report();
}

#[path = "log_format/single.rs"]
mod single;
