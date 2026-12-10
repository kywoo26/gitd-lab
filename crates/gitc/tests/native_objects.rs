//! The object and index reads the daemon answers in-process (`cat-file -s`,
//! `show --textconv`, `ls-files --stage`), against the real git.
//!
//! Three kinds of test: a table of repositories and argument lines (to cover
//! a case, add a line), a table of conditions, and a generated one that
//! builds a repository with many kinds of paths and asks every spelling of
//! every path, from several directories. Wherever the daemon answers, its
//! bytes are git's, with nothing on stderr and exit code 0; where it does
//! not, it hands the call back before it writes a byte.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

mod common;

use std::fs;
use std::io::{BufReader, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};

use common::{Expect, Harness, gitd};
use gitd_proto::frame::{Frame, Route, Stream, read_frame};
use testkit::{Fixture, Repo};

use Expect::{Fallback, Native};

/// A `gitd --stdio` helper in the environment of a harness, asked for many
/// calls in a row.
struct Probe<'a> {
    harness: &'a Harness,
    helper: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    native: usize,
    fallback: usize,
}

impl<'a> Probe<'a> {
    fn new(harness: &'a Harness) -> Self {
        let mut helper = harness.command(gitd());
        helper
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut helper = helper.spawn().unwrap();
        let input = helper.stdin.take().unwrap();
        let output = BufReader::new(helper.stdout.take().unwrap());
        Self {
            harness,
            helper,
            input,
            output,
            native: 0,
            fallback: 0,
        }
    }

    /// The daemon's stdout, or `None` for a fallback.
    fn ask(&mut self, args: &[&str]) -> Option<Vec<u8>> {
        let line = self.harness.request(args).to_line();
        self.input.write_all(line.as_bytes()).unwrap();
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
                    assert_eq!(other, native, "git {args:?}");
                    return Some(stdout);
                }
            }
        }
    }

    /// Asks the daemon and git, and returns whether the daemon answered.
    /// An answer must be what git prints, with nothing on stderr and 0.
    fn check(&mut self, args: &[&str]) -> bool {
        let answer = self.ask(args);
        let Some(stdout) = answer else {
            self.fallback += 1;
            return false;
        };
        self.native += 1;
        let git = self.harness.git(args);
        let at = self.harness.cwd.display();
        let name = &self.harness.name;
        assert!(
            git.status.success() && git.stderr.is_empty(),
            "{name} in {at}, git {args:?} is not a plain success: {git:?}"
        );
        assert!(
            git.stdout == stdout,
            "{name} in {at}, git {args:?}: the daemon's {} bytes are not git's {} bytes",
            stdout.len(),
            git.stdout.len(),
        );
        true
    }

    /// `check`, and the daemon answers or not as `expect` says.
    fn expect(&mut self, args: &[&str], expect: Expect) {
        let native = self.check(args);
        let expected = expect == Native;
        assert_eq!(
            native,
            expected,
            "{} in {}, git {args:?}: expected {expect:?}",
            self.harness.name,
            self.harness.cwd.display()
        );
    }
}

impl Drop for Probe<'_> {
    fn drop(&mut self) {
        let _ = self.helper.kill();
        let _ = self.helper.wait();
    }
}

fn git(repo: &Repo, args: &[&str]) -> String {
    let done = repo.git(args).unwrap();
    assert!(done.status.success(), "git {args:?}: {done:?}");
    String::from_utf8(done.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

/// Writes `content` as a blob, and returns its id.
fn blob(repo: &Repo, content: &[u8]) -> String {
    let mut command = repo.command("git");
    command
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(content).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Puts an entry in the index without a file in the work tree.
fn stage(repo: &Repo, mode: &str, id: &str, path: &str) {
    git(
        repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("{mode},{id},{path}"),
        ],
    );
}

fn commit(repo: &Repo) {
    git(
        repo,
        &["commit", "--allow-empty", "--no-gpg-sign", "-qm", "files"],
    );
}

/// Bytes that are not text: every value, repeated.
fn bytes(len: usize) -> Vec<u8> {
    (0..len).map(|at| u8::try_from(at % 251).unwrap()).collect()
}

mod cat_file {
    use super::*;

    const ARGS: &[(&str, Expect)] = &[
        ("HEAD:tracked.txt", Native),
        // Not names of blobs: git prints a tree's size, or an error.
        ("HEAD:", Fallback),
        ("HEAD:missing", Fallback),
        ("HEAD:tracked.txt/x", Fallback),
        ("HEAD:./tracked.txt", Fallback),
        ("HEAD:../tracked.txt", Fallback),
        ("HEAD:tracked.txt/", Fallback),
        ("HEAD", Fallback),
        ("head:tracked.txt", Fallback),
        ("HEAD~0:tracked.txt", Fallback),
        ("@:tracked.txt", Fallback),
        ("main:tracked.txt", Fallback),
        (":tracked.txt", Fallback),
        (":0:tracked.txt", Fallback),
        ("HEAD^{tree}:tracked.txt", Fallback),
    ];

    /// Every fixture, and what the daemon does with `HEAD:tracked.txt`.
    const FIXTURES: &[(Fixture, Expect)] = &[
        (Fixture::Clean, Native),
        (Fixture::Modified, Native),
        (Fixture::Staged, Native),
        (Fixture::Untracked, Native),
        (Fixture::Deleted, Native),
        (Fixture::Renamed, Native),
        (Fixture::DetachedHead, Native),
        (Fixture::AheadBehind, Native),
        (Fixture::MergeConflict, Native),
        (Fixture::SpecialPaths, Native),
        (Fixture::SubmoduleClean, Native),
        (Fixture::SubmoduleModified, Native),
        (Fixture::SparseIndex, Native),
        (Fixture::Merges, Native),
        (Fixture::PackedRefs, Native),
        (Fixture::LinkedWorktree, Native),
        (Fixture::Shallow, Native),
        // HEAD has no commit: git fails with a message.
        (Fixture::Unborn, Fallback),
        // gix cannot read reftable.
        (Fixture::Reftable, Fallback),
        // git warns on stderr that HEAD is ambiguous.
        (Fixture::AmbiguousHead, Fallback),
        // git reads the replacement.
        (Fixture::Replaced, Fallback),
    ];

    #[test]
    fn the_size_of_a_path_matches_git_in_every_fixture() {
        for &(fixture, expect) in FIXTURES {
            if let Some(reason) = fixture.skip_reason() {
                let mut stderr = std::io::stderr().lock();
                writeln!(stderr, "skipping {fixture:?}: {reason}").unwrap();
                continue;
            }
            let harness = Harness::new(fixture);
            for &(name, native) in ARGS {
                let expect = if native == Native { expect } else { Fallback };
                harness.assert(&["cat-file", "-s", name], expect);
            }
        }
    }

    /// Not the form: git takes these too.
    #[test]
    fn other_spellings_stay_with_git() {
        let harness = Harness::new(Fixture::Clean);
        for args in [
            &["cat-file", "-t", "HEAD:tracked.txt"][..],
            &["cat-file", "-p", "HEAD:tracked.txt"],
            &["cat-file", "blob", "HEAD:tracked.txt"],
            &["cat-file", "-s", "HEAD:tracked.txt", "HEAD:tracked.txt"],
        ] {
            harness.assert(args, Fallback);
        }
    }
}

/// What a path in the generated repository holds.
enum Content {
    File(Vec<u8>),
    Executable(Vec<u8>),
    Link(&'static str),
    /// A submodule commit, which is not in the object database.
    Submodule,
}

/// A path, and whether the daemon is expected to answer for it: paths of
/// blobs and plain names. The others may be answered or not.
struct Entry {
    path: String,
    content: Content,
    plain: bool,
}

fn entry(path: &str, content: Content, plain: bool) -> Entry {
    Entry {
        path: path.to_owned(),
        content,
        plain,
    }
}

/// Paths of every kind: names git quotes or reads specially, sizes around
/// the frame sizes, the modes a tree has. Windows cannot hold some of these
/// names, and for Git for Windows they are not paths.
fn entries() -> Vec<Entry> {
    let text = |text: &str| Content::File(text.as_bytes().to_vec());
    let mut entries = vec![
        entry("a.txt", text("a\n"), true),
        entry("dir/b.txt", text("b\n"), true),
        entry("dir/sub/c.txt", text("c\n"), true),
        entry("dir/sub/deep/d.txt", text("d\n"), true),
        entry("with space", text("space\n"), true),
        entry("한글", text("hangul\n"), true),
        entry("café.txt", text("nfc\n"), true),
        entry("cafe\u{301}.txt", text("nfd\n"), true),
        entry("emoji🙂.txt", text("emoji\n"), true),
        entry("-dash", text("dash\n"), true),
        entry("#hash", text("hash\n"), true),
        entry("it's", text("apostrophe\n"), true),
        entry("[bracket]", text("bracket\n"), true),
        entry("percent%20", text("percent\n"), true),
        entry("brace{1}", text("brace\n"), true),
        entry("at@{1}", text("reflog\n"), true),
        entry("tilde~1", text("tilde\n"), true),
        entry("dots..txt", text("dots\n"), true),
        entry("caret^x", text("caret\n"), true),
        entry("x-g1234abcd", text("describe\n"), true),
        entry("x-gnot", text("not describe\n"), true),
        entry("x-1-g1234abcd", text("describe\n"), true),
        entry("empty", Content::File(Vec::new()), true),
        entry("bin.dat", Content::File(bytes(300)), true),
        entry("crlf.txt", text("a\r\nb\r\n"), true),
        entry(
            "bin/run.sh",
            Content::Executable(b"#!/bin/sh\n".to_vec()),
            true,
        ),
        entry("link", Content::Link("a.txt"), true),
        entry("dir/link", Content::Link("../a.txt"), true),
        entry("libs/mod", Content::Submodule, false),
        entry("Case.txt", text("upper\n"), true),
    ];
    for size in [
        1,
        65_535,
        65_536,
        65_537,
        1 << 20,
        (1 << 20) + 1,
        (1 << 20) - 1,
    ] {
        entries.push(entry(
            &format!("size/{size}"),
            Content::File(bytes(size)),
            true,
        ));
    }
    if !cfg!(windows) {
        let names = [
            "with\"quote",
            "star*.txt",
            "question?",
            "back\\slash",
            "tab\there",
            "new\nline",
            "HEAD:colon",
            "a:b",
            "case.txt",
            "trailing.",
        ];
        for name in names {
            entries.push(entry(name, text("odd\n"), true));
        }
        entries.push(entry("bell\u{7}", text("bell\n"), true));
    }
    entries
}

/// A repository with the entries committed, a work tree that has only the
/// directories, and the id of the commit. Paths are added that look like the
/// output of `git describe` for the first commit.
fn lab(mut entries: Vec<Entry>) -> (Harness, String, Vec<Entry>) {
    let harness = Harness::new(Fixture::Clean);
    let repo = &harness.repo;
    let first = git(repo, &["rev-parse", "HEAD"]);
    for describe in [
        format!("x-g{}", &first[..7]),
        format!("x-1-g{}", &first[..7]),
    ] {
        entries.push(entry(
            &describe,
            Content::File(b"describe\n".to_vec()),
            true,
        ));
    }
    git(repo, &["rm", "-q", "--cached", "tracked.txt"]);
    for entry in &entries {
        let (mode, id) = match &entry.content {
            Content::File(bytes) => ("100644", blob(repo, bytes)),
            Content::Executable(bytes) => ("100755", blob(repo, bytes)),
            Content::Link(target) => ("120000", blob(repo, target.as_bytes())),
            Content::Submodule => ("160000", "1".repeat(40)),
        };
        stage(repo, mode, &id, &entry.path);
    }
    commit(repo);
    for dir in ["dir/sub/deep", "libs/mod", "bin"] {
        fs::create_dir_all(repo.path().join(dir)).unwrap();
    }
    let id = git(repo, &["rev-parse", "HEAD"]);
    (harness, id, entries)
}

/// The spellings of a path that git reads in its own ways, and the paths
/// near it.
fn spellings(path: &str) -> Vec<String> {
    let mut all = vec![
        path.to_owned(),
        format!("./{path}"),
        format!("../{path}"),
        format!("{path}/"),
        format!("{path}/x"),
        format!("/{path}"),
        format!("{path}//"),
        format!("./{path}/"),
        path.to_uppercase(),
        path.replace('/', "//"),
        format!("dir/../{path}"),
    ];
    if let Some((parent, _)) = path.rsplit_once('/') {
        all.push(parent.to_owned());
        all.push(format!("{parent}/"));
    }
    all.dedup();
    all
}

const DIRECTORIES: &[&str] = &["", "dir", "dir/sub", "dir/sub/deep", "libs/mod"];

#[test]
fn every_spelling_of_every_path_is_git_s_or_left_to_it() {
    let (mut harness, id, entries) = lab(entries());
    let mut probe_counts = (0, 0);
    for directory in DIRECTORIES {
        harness.cwd = harness.repo.path().join(directory);
        let mut probe = Probe::new(&harness);
        for entry in &entries {
            for rev in ["HEAD", id.as_str()] {
                for spelling in spellings(&entry.path) {
                    let name = format!("{rev}:{spelling}");
                    probe.check(&["cat-file", "-s", &name]);
                }
            }
            // Where the path is read as it is written, a plain blob is
            // answered.
            let name = format!("HEAD:{}", entry.path);
            let answered = probe.check(&["cat-file", "-s", &name]);
            let blob = !matches!(entry.content, Content::Submodule);
            if entry.plain && blob {
                assert!(answered, "{name} in {directory:?} is left to git");
            }
            if !blob {
                assert!(!answered, "{name} is a submodule");
            }
        }
        probe_counts = (
            probe_counts.0 + probe.native,
            probe_counts.1 + probe.fallback,
        );
    }
    // The generated cases are not all fallbacks, nor all answers.
    assert!(probe_counts.0 > 400, "{probe_counts:?}");
    assert!(probe_counts.1 > 400, "{probe_counts:?}");
}

/// A mode, a name and an id.
type RawEntry<'a> = (&'a str, &'a str, &'a str);

/// Writes a tree object from entries as given, in the order given and with
/// the modes as written (which `git mktree` would not do), and a commit of
/// it that `main` then names.
fn commit_raw_tree(repo: &Repo, entries: &[RawEntry]) -> String {
    let mut raw = Vec::new();
    for (mode, name, id) in entries {
        raw.extend_from_slice(format!("{mode} {name}\0").as_bytes());
        raw.extend((0..20).map(|at| u8::from_str_radix(&id[at * 2..at * 2 + 2], 16).unwrap()));
    }
    let mut command = repo.command("git");
    command
        .args(["hash-object", "-t", "tree", "-w", "--literally", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    child.stdin.take().unwrap().write_all(&raw).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let tree = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    let id = git(repo, &["commit-tree", &tree, "-m", "raw"]);
    git(repo, &["update-ref", "refs/heads/main", &id]);
    id
}

mod conditions {
    use super::*;

    /// A clean repository with a probe's worth of conditions made by
    /// `setup`, and what the daemon does with `HEAD:tracked.txt`.
    fn run(name: &str, setup: impl FnOnce(&Harness), expect: Expect) {
        let mut harness = Harness::new(Fixture::Clean);
        name.clone_into(&mut harness.name);
        setup(&harness);
        Probe::new(&harness).expect(&["cat-file", "-s", "HEAD:tracked.txt"], expect);
    }

    /// `cat-file` reads the diff drivers' keys as the configuration is
    /// read: a value git rejects costs it its answer, and not the forms
    /// that do not read it.
    #[test]
    fn a_diff_driver_key_costs_only_cat_file() {
        let harness = Harness::new(Fixture::Clean);
        git(&harness.repo, &["config", "diff.x.binary", "bogus"]);
        let mut probe = Probe::new(&harness);
        probe.expect(&["cat-file", "-s", "HEAD:tracked.txt"], Fallback);
        probe.expect(&["rev-parse", "HEAD"], Native);
    }

    #[test]
    fn the_object_database_is_read_as_git_reads_it() {
        run("nothing", |_| {}, Native);
        run(
            "packed",
            |h| {
                git(&h.repo, &["gc", "-q"]);
            },
            Native,
        );
        run(
            "blob replaced",
            |h| {
                let other = blob(&h.repo, b"other\n");
                let blob = git(&h.repo, &["rev-parse", "HEAD:tracked.txt"]);
                git(&h.repo, &["replace", &blob, &other]);
            },
            Fallback,
        );
        run(
            "blob missing",
            |h| {
                let blob = git(&h.repo, &["rev-parse", "HEAD:tracked.txt"]);
                let loose = h.repo.path().join(".git/objects").join(&blob[..2]);
                fs::remove_file(loose.join(&blob[2..])).unwrap();
            },
            Fallback,
        );
        run(
            "tree missing",
            |h| {
                let tree = git(&h.repo, &["rev-parse", "HEAD^{tree}"]);
                let loose = h.repo.path().join(".git/objects").join(&tree[..2]);
                fs::remove_file(loose.join(&tree[2..])).unwrap();
            },
            Fallback,
        );
    }

    /// Revisions that are ids: the commit, and what is not a commit.
    #[test]
    fn a_full_id_is_a_commit() {
        let harness = Harness::new(Fixture::Clean);
        let repo = &harness.repo;
        git(repo, &["tag", "-a", "-m", "tag", "v1"]);
        let mut probe = Probe::new(&harness);
        let id = git(repo, &["rev-parse", "HEAD"]);
        let name = |rev: &str| format!("{rev}:tracked.txt");
        let blob = git(repo, &["rev-parse", "HEAD:tracked.txt"]);
        let tag = git(repo, &["rev-parse", "v1"]);
        let tree = git(repo, &["rev-parse", "HEAD^{tree}"]);
        probe.expect(&["cat-file", "-s", &name(&id)], Native);
        for other in [&blob, &tag, &tree] {
            probe.expect(&["cat-file", "-s", &name(other)], Fallback);
        }
        probe.expect(&["cat-file", "-s", &name(&"0".repeat(40))], Fallback);
        // git warns, on stderr, that the name is ambiguous.
        for refname in [
            format!("refs/heads/{id}"),
            format!("refs/tags/{id}"),
            format!("refs/{id}"),
            format!("refs/remotes/{id}"),
            format!("refs/remotes/{id}/HEAD"),
        ] {
            git(repo, &["update-ref", &refname, &id]);
            probe.expect(&["cat-file", "-s", &name(&id)], Fallback);
            probe.expect(&["cat-file", "-s", &name("HEAD")], Native);
            git(repo, &["update-ref", "-d", &refname]);
            probe.expect(&["cat-file", "-s", &name(&id)], Native);
        }
        // Nor does a file of that name in the git directory go unnoticed.
        let file = repo.path().join(".git").join(&id);
        fs::write(&file, format!("{id}\n")).unwrap();
        probe.expect(&["cat-file", "-s", &name(&id)], Fallback);
        fs::remove_file(file).unwrap();
        probe.expect(&["cat-file", "-s", &name(&id)], Native);
    }

    /// Trees git reads in ways of its own: it stops where a tree is out of
    /// order, and takes any file mode with the regular file bits as a blob.
    #[test]
    fn trees_out_of_git_s_order_are_left_to_it() {
        let harness = Harness::new(Fixture::Clean);
        let repo = &harness.repo;
        let one = blob(repo, b"one\n");
        let two = blob(repo, b"two!\n");
        let sub = commit_raw_tree(repo, &[("100644", "z", &one)]);
        let sub_tree = git(repo, &["rev-parse", &format!("{sub}^{{tree}}")]);
        let cases: &[(&str, &[RawEntry])] = &[
            ("sorted", &[("100644", "a", &one), ("100644", "b", &two)]),
            ("unsorted", &[("100644", "b", &two), ("100644", "a", &one)]),
            ("duplicate", &[("100644", "a", &one), ("100644", "a", &two)]),
            (
                "file and directory",
                &[
                    ("100644", "a", &one),
                    ("40000", "a", &sub_tree),
                    ("100644", "b", &two),
                ],
            ),
            (
                "directory and file",
                &[
                    ("40000", "a", &sub_tree),
                    ("100644", "a", &one),
                    ("100644", "b", &two),
                ],
            ),
            ("odd mode", &[("100664", "a", &one), ("100600", "b", &two)]),
            (
                "symbolic link and executable",
                &[("120000", "a", &one), ("100755", "b", &two)],
            ),
            ("dot", &[("100644", ".", &one), ("100644", "a", &two)]),
        ];
        let mut answered = 0;
        for (_, entries) in cases {
            commit_raw_tree(repo, entries);
            let mut probe = Probe::new(&harness);
            for path in ["a", "b", "a/z", ".", "a/."] {
                probe.check(&["cat-file", "-s", &format!("HEAD:{path}")]);
            }
            answered += probe.native;
        }
        assert!(answered > 4, "{answered}");
        // Out of order is left to git, even where the entry is found.
        commit_raw_tree(repo, cases[1].1);
        Probe::new(&harness).expect(&["cat-file", "-s", "HEAD:a"], Fallback);
        commit_raw_tree(repo, cases[0].1);
        Probe::new(&harness).expect(&["cat-file", "-s", "HEAD:a"], Native);
    }
}
