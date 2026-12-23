//! The object and index reads the daemon answers in-process (`cat-file -s`,
//! `show --textconv`, `ls-files --stage`), against the real git.
//!
//! Three kinds of test: a table of repositories and argument lines (to cover
//! a case, add a line), a table of conditions, and a generated one that
//! builds a repository with many kinds of paths and asks every spelling of
//! every path, from several directories. Wherever the daemon answers, its
//! bytes are git's, with nothing on stderr and exit code 0; where it does
//! not, it hands the call back before it writes a byte.

#![expect(clippy::string_slice, reason = "Fixture object IDs are ASCII hex")]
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
        testkit::record_comparison("stdio", (name, self.harness.context()), args);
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
        ("main:tracked.txt", Native),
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
                let expect = match (native, fixture) {
                    // Only HEAD is ambiguous there.
                    (Native, Fixture::AmbiguousHead) if name.starts_with("main") => Native,
                    (Native, _) => expect,
                    _ => Fallback,
                };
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
        entry("x-g1234abcd", text("describe\n"), false),
        entry("x-gnot", text("not describe\n"), true),
        entry("x-1-g1234abcd", text("describe\n"), false),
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
            false,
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
    let first = git(&harness.repo, &["rev-parse", "HEAD^"]);
    let name = format!("HEAD:x-g{}", &first[..7]);
    for args in [
        &["cat-file", "-s", &name][..],
        &["cat-file", "-e", &name],
        &["show", &name],
        &["show", "--textconv", &name],
    ] {
        harness.assert(args, Fallback);
    }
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
            harness.case.replace(refname.clone());
            probe.expect(&["cat-file", "-s", &name(&id)], Fallback);
            probe.expect(&["cat-file", "-s", &name("HEAD")], Native);
            git(repo, &["update-ref", "-d", &refname]);
            harness.case.replace(String::new());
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
            harness.case.replace(format!("{entries:?}"));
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
        harness.case.replace(format!("{:?}", cases[0].1));
        Probe::new(&harness).expect(&["cat-file", "-s", "HEAD:a"], Native);
    }
}

/// Runs `git` in the repository with `input` on stdin.
fn git_stdin(repo: &Repo, args: &[&str], input: &str) {
    let mut command = repo.command("git");
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success(), "git {args:?}");
}

mod ls_files {
    use super::*;

    /// How the daemon answers at the top of the work tree.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Index {
        /// A plain index, or one with entries and extensions that do not
        /// matter to the listing.
        Listed,
        /// The daemon hands every call back.
        Refused,
    }

    struct State {
        name: &'static str,
        /// Changes the index of the lab, whose index is HEAD's tree before.
        setup: fn(&Repo),
        index: Index,
        /// Paths with entries that are unmerged.
        unmerged: &'static [&'static str],
    }

    const fn state(name: &'static str, setup: fn(&Repo), index: Index) -> State {
        State {
            name,
            setup,
            index,
            unmerged: &[],
        }
    }

    fn version(repo: &Repo, version: &str) {
        git(repo, &["update-index", "--index-version", version]);
    }

    fn flag(repo: &Repo, flag: &str, paths: &[&str]) {
        for path in paths {
            git(repo, &["update-index", flag, path]);
        }
    }

    fn rewrite(repo: &Repo, config: &[&str]) {
        let mut args = Vec::new();
        for pair in config {
            args.extend(["-c", pair]);
        }
        args.extend(["update-index", "--force-write-index"]);
        git(repo, &args);
    }

    fn unmerge(repo: &Repo, path: &str) {
        let (one, two, three) = (blob(repo, b"1\n"), blob(repo, b"2\n"), blob(repo, b"3\n"));
        let nothing = format!("0 {}\t{path}\n", "0".repeat(40));
        let stages =
            format!("100644 {one} 1\t{path}\n100644 {two} 2\t{path}\n100644 {three} 3\t{path}\n");
        git_stdin(
            repo,
            &["update-index", "--index-info"],
            &(nothing + &stages),
        );
    }

    const STATES: &[State] = &[
        state("plain", |_| {}, Index::Listed),
        state("version 2", |r| version(r, "2"), Index::Listed),
        state(
            "version 3 by flags",
            |r| {
                version(r, "2");
                flag(r, "--skip-worktree", &["a.txt"]);
            },
            Index::Listed,
        ),
        state("version 4", |r| version(r, "4"), Index::Listed),
        state(
            "version 4 with flags",
            |r| {
                version(r, "4");
                flag(r, "--skip-worktree", &["a.txt", "dir/b.txt"]);
            },
            Index::Listed,
        ),
        state(
            "skip-worktree",
            |r| {
                flag(
                    r,
                    "--skip-worktree",
                    &["a.txt", "dir/sub/c.txt", "with space", "link"],
                );
            },
            Index::Listed,
        ),
        state(
            "assume-unchanged",
            |r| {
                flag(
                    r,
                    "--assume-unchanged",
                    &["a.txt", "dir/b.txt", "bin/run.sh", "link"],
                );
            },
            Index::Listed,
        ),
        state(
            "intent-to-add",
            |r| {
                fs::write(r.path().join("new.txt"), "new\n").unwrap();
                fs::write(r.path().join("dir/new.txt"), "new\n").unwrap();
                git(r, &["add", "-N", "new.txt", "dir/new.txt"]);
            },
            Index::Listed,
        ),
        state(
            "cache tree",
            |r| {
                git(r, &["write-tree"]);
            },
            Index::Listed,
        ),
        state(
            "threads (offset table)",
            |r| {
                rewrite(r, &["index.threads=2"]);
            },
            Index::Listed,
        ),
        state(
            "untracked cache",
            |r| {
                git(r, &["update-index", "--force-untracked-cache"]);
            },
            Index::Listed,
        ),
        state(
            "file system monitor extension",
            |r| {
                git(r, &["update-index", "--fsmonitor"]);
            },
            Index::Listed,
        ),
        state(
            "resolve-undo",
            |r| {
                unmerge(r, "dir/b.txt");
                git(r, &["add", "dir/b.txt"]);
            },
            Index::Listed,
        ),
        State {
            unmerged: &["dir/b.txt"],
            ..state("unmerged", |r| unmerge(r, "dir/b.txt"), Index::Listed)
        },
        State {
            unmerged: &["a.txt", "dir/sub/c.txt"],
            ..state(
                "unmerged twice",
                |r| {
                    unmerge(r, "a.txt");
                    unmerge(r, "dir/sub/c.txt");
                },
                Index::Listed,
            )
        },
        state(
            "split index",
            |r| {
                git(r, &["update-index", "--split-index"]);
            },
            Index::Refused,
        ),
        state(
            "split index with changes",
            |r| {
                git(r, &["update-index", "--split-index"]);
                flag(r, "--skip-worktree", &["a.txt"]);
            },
            Index::Refused,
        ),
    ];

    /// Argument lines for one index: each path of the entries, the
    /// directories above it, and paths git reads in its own ways.
    fn lines(entries: &[Entry]) -> Vec<Vec<String>> {
        let mut lines: Vec<Vec<String>> = Vec::new();
        let mut dirs: Vec<String> = Vec::new();
        for entry in entries {
            lines.push(vec![entry.path.clone()]);
            if let Some((dir, _)) = entry.path.rsplit_once('/')
                && !dirs.iter().any(|known| known == dir)
            {
                dirs.push(dir.to_owned());
            }
        }
        lines.extend(dirs.iter().map(|dir| vec![dir.clone()]));
        let odd = [
            "*",
            "*.txt",
            ":(glob)**",
            ":/",
            ":(top)a.txt",
            "dir/",
            "./dir",
            "../dir",
            "dir/..",
            ".",
            "",
            "nope",
            "dir/nope",
            "libs",
            "libs/mod/x",
            "CASE.TXT",
            "bin",
            "bin/",
            "di",
            "dir//b.txt",
            "dir/./b.txt",
            "/a.txt",
            "a.txt/",
            "a.txt/x",
            ".git",
            ".git/config",
            "dir\\b.txt",
            "d?r",
            "[d]ir",
        ];
        lines.extend(odd.iter().map(|path| vec![(*path).to_owned()]));
        // Several paths: one after another, nested, repeated, in any order.
        let pairs = [
            ["a.txt", "dir/b.txt"],
            ["dir/b.txt", "a.txt"],
            ["dir", "dir/b.txt"],
            ["dir/b.txt", "dir"],
            ["a.txt", "a.txt"],
            ["dir/sub", "dir"],
            ["libs/mod", "a.txt"],
            ["nope", "a.txt"],
            ["a.txt", "*"],
        ];
        lines.extend(pairs.iter().map(|pair| pair.map(str::to_owned).to_vec()));
        lines.push(
            ["a.txt", "dir", "bin/run.sh", "link", "한글"]
                .map(str::to_owned)
                .to_vec(),
        );
        lines
    }

    fn argv(paths: &[String]) -> Vec<&str> {
        let mut args = vec!["ls-files", "--stage", "--"];
        args.extend(paths.iter().map(String::as_str));
        args
    }

    /// Whether the daemon is expected to answer: the paths are ones it takes,
    /// the index is, and no unmerged entry is among those listed.
    fn answered(state: &State, paths: &[String]) -> bool {
        let line: Vec<String> = argv(paths).iter().map(|&arg| arg.to_owned()).collect();
        let accepted = gitd_proto::form::parse(&line).is_ok();
        let unmerged = state.unmerged.iter().any(|entry| {
            paths.iter().any(|path| {
                entry
                    .strip_prefix(path.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
        });
        accepted && state.index == Index::Listed && !unmerged
    }

    #[test]
    fn every_index_and_every_path_is_git_s_or_left_to_it() {
        let entries: Vec<Entry> = entries()
            .into_iter()
            .filter(|entry| !entry.path.starts_with("size/"))
            .collect();
        let (mut harness, _, entries) = lab(entries);
        let lines = lines(&entries);
        let mut answers = 0;
        for state in STATES {
            git(&harness.repo, &["read-tree", "HEAD"]);
            (state.setup)(&harness.repo);
            state.name.clone_into(&mut harness.name);
            harness.cwd = harness.repo.path().to_owned();
            {
                let mut probe = Probe::new(&harness);
                for paths in &lines {
                    let native = probe.check(&argv(paths));
                    let listed = answered(state, paths);
                    let entry = paths.len() == 1 && entries.iter().any(|e| e.path == paths[0]);
                    assert!(
                        !(listed && entry) || native,
                        "{}: {paths:?} is left to git",
                        state.name
                    );
                    assert!(listed || !native, "{}: {paths:?} is answered", state.name);
                }
            }
            // Below the top of the work tree git names the paths relative
            // to where it is, and the daemon leaves every call to it.
            harness.cwd = harness.repo.path().join("dir/sub");
            let mut probe = Probe::new(&harness);
            for paths in &lines {
                assert!(
                    !probe.check(&argv(paths)),
                    "{}: {paths:?} below the top",
                    state.name
                );
            }
            answers += 1;
        }
        assert_eq!(answers, STATES.len());
    }
}

mod ls_files_fixtures {
    use super::*;

    const ARGS: &[(&[&str], bool)] = &[
        (&["ls-files", "--stage", "--", "tracked.txt"], true),
        (
            &["ls-files", "--stage", "--", "tracked.txt", "untracked.txt"],
            true,
        ),
        (&["ls-files", "--stage", "--", "nothing"], true),
        (&["ls-files", "--stage", "--", "in", "out", "in/file"], true),
        (&["ls-files", "--stage", "--", "module"], true),
        (&["ls-files", "--stage", "--", "module/tracked.txt"], true),
        (
            &[
                "ls-files",
                "--stage",
                "--",
                "renamed.txt",
                "with space",
                "한글",
            ],
            true,
        ),
        (&["ls-files", "--stage", "--", "with\"quote"], true),
        // Not forms.
        (&["ls-files", "--stage"], false),
        (&["ls-files", "-s", "--", "tracked.txt"], false),
        (&["ls-files", "--stage", "tracked.txt"], false),
        (&["ls-files", "--stage", "--", "*.txt"], false),
        (&["ls-files", "--stage", "--", "./tracked.txt"], false),
    ];

    /// What the daemon does with a call that is a form.
    fn expected(fixture: Fixture, args: &[&str]) -> Expect {
        let submodule = matches!(
            fixture,
            Fixture::SubmoduleClean | Fixture::SubmoduleModified
        );
        match fixture {
            // The index is sparse, gix cannot read reftable, and there is no
            // index file.
            Fixture::SparseIndex | Fixture::Reftable | Fixture::Unborn => Fallback,
            // `tracked.txt` is unmerged.
            Fixture::MergeConflict if args.contains(&"tracked.txt") => Fallback,
            // git takes a path below a submodule, and older versions refuse
            // it; the daemon leaves it to git where there is one.
            _ if submodule && args.contains(&"module/tracked.txt") => Fallback,
            _ => Native,
        }
    }

    const FIXTURES: &[Fixture] = &[
        Fixture::Clean,
        Fixture::Modified,
        Fixture::Staged,
        Fixture::Untracked,
        Fixture::Deleted,
        Fixture::Renamed,
        Fixture::DetachedHead,
        Fixture::AheadBehind,
        Fixture::MergeConflict,
        Fixture::SpecialPaths,
        Fixture::SubmoduleClean,
        Fixture::SubmoduleModified,
        Fixture::SparseIndex,
        Fixture::Reftable,
        Fixture::Unborn,
        Fixture::Merges,
        Fixture::AmbiguousHead,
        Fixture::Shallow,
        Fixture::Replaced,
        Fixture::PackedRefs,
        Fixture::LinkedWorktree,
    ];

    #[test]
    fn staged_entries_match_git_in_every_fixture() {
        for &fixture in FIXTURES {
            if let Some(reason) = fixture.skip_reason() {
                let mut stderr = std::io::stderr().lock();
                writeln!(stderr, "skipping {fixture:?}: {reason}").unwrap();
                continue;
            }
            let harness = Harness::new(fixture);
            for &(args, form) in ARGS {
                let expect = if form {
                    expected(fixture, args)
                } else {
                    Fallback
                };
                harness.assert(args, expect);
            }
        }
    }
}

mod ls_files_conditions {
    use super::*;

    /// A repository with three entries in a version 2 index, with the
    /// listing the daemon is asked for.
    fn lab() -> Harness {
        let harness = Harness::new(Fixture::Clean);
        let repo = &harness.repo;
        for name in ["b.txt", "a.txt"] {
            fs::write(repo.path().join(name), format!("{name}\n")).unwrap();
        }
        git(repo, &["add", "a.txt", "b.txt"]);
        git(repo, &["update-index", "--index-version", "2"]);
        harness
    }

    const LINES: &[&[&str]] = &[
        &["ls-files", "--stage", "--", "a.txt"],
        &["ls-files", "--stage", "--", "tracked.txt", "b.txt"],
        &["ls-files", "--stage", "--", "nothing"],
    ];

    fn expect(harness: &Harness, expect: Expect) {
        let mut probe = Probe::new(harness);
        for args in LINES {
            probe.expect(args, expect);
        }
    }

    /// `index.threads` is read with the index: a value git rejects costs
    /// `ls-files` its answer and no other form.
    #[test]
    fn index_threads_costs_only_the_listing() {
        let harness = lab();
        git(&harness.repo, &["config", "index.threads", "bogus"]);
        let mut probe = Probe::new(&harness);
        probe.expect(&["ls-files", "--stage", "--", "a.txt"], Fallback);
        probe.expect(&["rev-parse", "HEAD"], Native);
        probe.expect(&["cat-file", "-s", "HEAD:tracked.txt"], Native);
        probe.expect(&["log", "-n", "1", "--format=%H"], Native);
    }

    /// The settings that matter to reading an index, and to listing it.
    #[test]
    fn configuration_that_the_listing_reads() {
        let cases: &[(&str, &str, Expect)] = &[
            ("core.quotePath", "false", Native),
            ("core.quotePath", "true", Native),
            ("core.quotePath", "bogus", Fallback),
            ("core.fsmonitor", "true", Fallback),
            ("core.fsmonitor", "false", Fallback),
            ("core.fsmonitor", "/nonexistent/hook", Fallback),
            ("core.untrackedCache", "true", Native),
            ("core.untrackedCache", "false", Native),
            ("core.untrackedCache", "keep", Native),
            ("core.ignoreCase", "true", Native),
            ("core.ignoreCase", "false", Native),
            ("core.sparseCheckout", "true", Native),
            ("core.sparseCheckoutCone", "true", Native),
            ("core.splitIndex", "true", Native),
            ("core.symlinks", "false", Native),
            ("core.protectNTFS", "true", Native),
            ("core.precomposeUnicode", "true", Native),
            ("core.trustctime", "false", Native),
            ("core.checkStat", "minimal", Native),
            ("core.preloadIndex", "true", Native),
            ("core.preloadIndex", "false", Native),
            ("index.sparse", "true", Native),
            ("index.version", "4", Native),
            ("index.version", "1", Fallback),
            ("index.skipHash", "true", Native),
            ("index.skipHash", "false", Native),
            ("index.threads", "3", Native),
            ("feature.manyFiles", "true", Native),
            ("feature.experimental", "true", Native),
            ("splitIndex.maxPercentChange", "50", Native),
            ("status.showUntrackedFiles", "all", Native),
            ("status.aheadBehind", "false", Native),
            ("submodule.recurse", "true", Native),
            ("attr.tree", "HEAD", Native),
            ("extensions.worktreeConfig", "true", Native),
            ("extensions.sparseIndex", "true", Fallback),
        ];
        for &(key, value, expected) in cases {
            let mut harness = lab();
            format!("{key}={value}").clone_into(&mut harness.name);
            git(&harness.repo, &["config", key, value]);
            expect(&harness, expected);
        }
    }

    #[test]
    fn a_listing_with_config_that_sets_the_index_up() {
        // `core.splitIndex` and `feature.manyFiles` write the next index
        // that way; the one they wrote is read.
        for config in [
            &["core.splitIndex=true"][..],
            &["feature.manyFiles=true"],
            &["index.version=4", "index.skipHash=true"],
        ] {
            let mut harness = lab();
            config.join(" ").clone_into(&mut harness.name);
            let args: Vec<&str> = config.iter().flat_map(|pair| ["-c", pair]).collect();
            let mut command = args.clone();
            command.extend(["update-index", "--add", "--cacheinfo"]);
            let id = git(&harness.repo, &["rev-parse", "HEAD:tracked.txt"]);
            let entry = format!("100644,{id},c.txt");
            command.push(&entry);
            git(&harness.repo, &command);
            let mut probe = Probe::new(&harness);
            probe.check(&["ls-files", "--stage", "--", "c.txt", "a.txt"]);
        }
    }

    /// The index file as it is, and as git rejects it.
    #[test]
    fn a_file_git_reads_in_a_way_of_its_own_is_left_to_it() {
        let mut harness = lab();
        let path = harness.repo.path().join(".git/index");
        let good = fs::read(&path).unwrap();
        expect(&harness, Native);

        // A byte flipped, and a file cut short: the checksum is wrong.
        let mut flipped = good.clone();
        flipped[40] ^= 1;
        let cut = good[..good.len() - 7].to_vec();
        for (name, bytes) in [("flipped", flipped), ("cut", cut), ("empty", Vec::new())] {
            name.clone_into(&mut harness.name);
            fs::write(&path, bytes).unwrap();
            expect(&harness, Fallback);
        }

        // Entries out of order and extensions git does not know, with the
        // checksum `index.skipHash` writes so that nothing else is wrong.
        let skip_hash = |mut bytes: Vec<u8>| {
            let at = bytes.len() - 20;
            bytes[at..].fill(0);
            bytes
        };
        fs::write(&path, skip_hash(good.clone())).unwrap();
        "no checksum".clone_into(&mut harness.name);
        expect(&harness, Native);

        // Version 2 entries: 62 bytes, the name, padded to eight bytes.
        let size = |at: usize| {
            let name = usize::from(u16::from_be_bytes([good[at + 60], good[at + 61]]) & 0xfff);
            (62 + name + 8) & !7
        };
        let first = 12;
        let second = first + size(first);
        let third = second + size(second);
        let mut swapped = good[..first].to_vec();
        swapped.extend_from_slice(&good[second..third]);
        swapped.extend_from_slice(&good[first..second]);
        swapped.extend_from_slice(&good[third..]);
        "entries out of order".clone_into(&mut harness.name);
        fs::write(&path, skip_hash(swapped)).unwrap();
        expect(&harness, Fallback);

        let ending = good.len() - 20;
        for (name, extension) in [
            ("optional extension", b"XXXX\0\0\0\x02hi".as_slice()),
            ("required extension", b"xxxx\0\0\0\x02hi"),
        ] {
            name.clone_into(&mut harness.name);
            let mut with = good[..ending].to_vec();
            with.extend_from_slice(extension);
            with.extend_from_slice(&[0; 20]);
            fs::write(&path, with).unwrap();
            let mut probe = Probe::new(&harness);
            for args in LINES {
                probe.check(args);
            }
        }
    }
}

mod show {
    use super::*;

    /// A home of its own, so that nothing of the developer's own
    /// `~/.config/git/attributes` is read.
    fn isolate(harness: &mut Harness) -> std::path::PathBuf {
        let home = harness.repo.path().with_file_name("home");
        fs::create_dir_all(home.join(".config/git")).unwrap();
        let home_text = home.to_str().unwrap().to_owned();
        let xdg = home.join(".config").to_str().unwrap().to_owned();
        harness.env.push(("HOME".to_owned(), home_text));
        harness.env.push(("XDG_CONFIG_HOME".to_owned(), xdg));
        home
    }

    /// The same call, without and with the encoding setting.
    fn calls(name: &str) -> [Vec<String>; 2] {
        let show = ["show", "--textconv", name].map(str::to_owned);
        let utf8 = ["-c", "i18n.logOutputEncoding=UTF-8"].map(str::to_owned);
        [show.to_vec(), utf8.into_iter().chain(show).collect()]
    }

    fn argv(call: &[String]) -> Vec<&str> {
        call.iter().map(String::as_str).collect()
    }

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
        (Fixture::Shallow, Fallback),
        // HEAD has no commit.
        (Fixture::Unborn, Fallback),
        // gix cannot read reftable.
        (Fixture::Reftable, Fallback),
        // git warns on stderr that HEAD is ambiguous.
        (Fixture::AmbiguousHead, Fallback),
        // git reads the replacement.
        (Fixture::Replaced, Fallback),
    ];

    #[test]
    fn blobs_match_git_in_every_fixture() {
        for &(fixture, expect) in FIXTURES {
            if let Some(reason) = fixture.skip_reason() {
                let mut stderr = std::io::stderr().lock();
                writeln!(stderr, "skipping {fixture:?}: {reason}").unwrap();
                continue;
            }
            let mut harness = Harness::new(fixture);
            isolate(&mut harness);
            for call in calls("HEAD:tracked.txt") {
                harness.assert(&argv(&call), expect);
            }
            for name in [
                "HEAD:missing",
                "HEAD:",
                "HEAD:./tracked.txt",
                "HEAD",
                "HEAD:tracked.txt/",
            ] {
                for call in calls(name) {
                    harness.assert(&argv(&call), Fallback);
                }
            }
            // Not the form.
            for args in [
                &["show", "--no-textconv", "HEAD:tracked.txt"][..],
                &["show", "--textconv", "HEAD:tracked.txt", "HEAD:tracked.txt"],
                &[
                    "-c",
                    "core.pager=cat",
                    "show",
                    "--textconv",
                    "HEAD:tracked.txt",
                ],
                &[
                    "-c",
                    "i18n.logOutputEncoding=UTF-8",
                    "-c",
                    "x.y=z",
                    "show",
                    "--textconv",
                    "HEAD:tracked.txt",
                ],
            ] {
                harness.assert(args, Fallback);
            }
        }
    }

    /// The largest blob the daemon holds in memory, and one more.
    const LIMIT: usize = 16 << 20;

    /// The paths of `entries()` that `show` takes as they are written, and
    /// the two sizes around the limit.
    fn show_entries() -> Vec<Entry> {
        let mut entries = entries();
        for size in [LIMIT, LIMIT + 1] {
            entries.push(entry(
                &format!("size/{size}"),
                Content::File(bytes(size)),
                true,
            ));
        }
        entries
    }

    /// Whether the daemon is expected to answer `HEAD:<path>`.
    fn answered(entry: &Entry) -> bool {
        let big = entry.path == format!("size/{}", LIMIT + 1);
        let revision = entry.path.contains("..") || entry.path.contains('^');
        entry.plain && !big && !revision && !matches!(entry.content, Content::Submodule)
    }

    #[test]
    fn every_spelling_of_every_path_is_git_s_or_left_to_it() {
        let (mut harness, id, entries) = lab(show_entries());
        isolate(&mut harness);
        if !cfg!(windows) {
            // A file with the name of the argument makes it ambiguous.
            fs::write(harness.repo.path().join("HEAD:a.txt"), "x").unwrap();
            fs::create_dir(harness.repo.path().join("HEAD:dir")).unwrap();
        }
        for directory in DIRECTORIES {
            harness.cwd = harness.repo.path().join(directory);
            let mut probe = Probe::new(&harness);
            for entry in &entries {
                for rev in ["HEAD", id.as_str()] {
                    for spelling in spellings(&entry.path) {
                        for call in calls(&format!("{rev}:{spelling}")) {
                            probe.check(&argv(&call));
                        }
                    }
                }
                let name = format!("HEAD:{}", entry.path);
                // A file of that name is in the directory the call runs in.
                let ambiguous = !cfg!(windows) && directory.is_empty() && name == "HEAD:a.txt";
                for call in calls(&name) {
                    let native = probe.check(&argv(&call));
                    let expected = answered(entry) && !ambiguous;
                    assert_eq!(native, expected, "{name} in {directory:?}");
                }
            }
            let ambiguous = usize::from(directory.is_empty());
            assert!(probe.native > 100 + ambiguous, "{}", probe.native);
        }
    }

    /// What the daemon is told to look at when git looks for a driver.
    #[test]
    fn attribute_files_are_read_as_git_reads_them() {
        const QUIET: &str = "# comment\n*.txt text eol=lf -diff\n\n*.bin binary\n";
        const MACRO: &str = "[attr]mine text eol=lf\n*.txt mine diff=mine\n";
        const BAD: &[&str] = &[
            "*.txt a$b\n",
            "!*.txt text\n",
            "*.txt text\n*.txt =x\n",
            "\"*.txt\" text\n",
            "\u{feff}*.txt text\n",
            "*.txt text\r\r\n",
        ];
        let (mut harness, _, _) = lab(entries());
        let home = isolate(&mut harness);
        let repo = harness.repo.path().to_owned();
        // Each place git looks.
        let places = [
            ("root", repo.join(".gitattributes")),
            ("dir", repo.join("dir/.gitattributes")),
            ("sub", repo.join("dir/sub/.gitattributes")),
            ("info", repo.join(".git/info/attributes")),
            ("xdg", home.join(".config/git/attributes")),
        ];
        let paths = ["a.txt", "dir/b.txt", "dir/sub/c.txt", "dir/sub/deep/d.txt"];
        for (place, file) in &places {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            // A macro is for the files at the top.
            let macros = matches!(*place, "root" | "info" | "xdg");
            let contents = [(QUIET, true), (MACRO, macros)];
            for (content, quiet) in contents
                .into_iter()
                .chain(BAD.iter().map(|bad| (*bad, false)))
            {
                fs::write(file, content).unwrap();
                harness.name = format!("{place} {content:?}");
                let mut probe = Probe::new(&harness);
                for path in paths {
                    // The attributes are looked up for the path's directories,
                    // and for the others, not at all.
                    let in_chain = match *place {
                        "dir" => path.starts_with("dir/"),
                        "sub" => path.starts_with("dir/sub/"),
                        _ => true,
                    };
                    let expect = if quiet || !in_chain { Native } else { Fallback };
                    probe.expect(&["show", "--textconv", &format!("HEAD:{path}")], expect);
                }
            }
            fs::remove_file(file).unwrap();
        }
    }

    /// What is at the place of an attribute file, other than a file of lines.
    #[test]
    fn what_is_not_a_plain_attribute_file_is_left_to_git() {
        let mut harness = Harness::new(Fixture::Clean);
        isolate(&mut harness);
        let file = harness.repo.path().join(".gitattributes");
        let call = ["show", "--textconv", "HEAD:tracked.txt"];
        fs::write(&file, "*.txt text\r\n\r\n# crlf\r\n").unwrap();
        "crlf".clone_into(&mut harness.name);
        Probe::new(&harness).expect(&call, Native);
        fs::remove_file(&file).unwrap();
        fs::create_dir(&file).unwrap();
        "directory".clone_into(&mut harness.name);
        Probe::new(&harness).check(&call);
        Probe::new(&harness).expect(&call, Fallback);
        fs::remove_dir(&file).unwrap();
        fs::write(harness.repo.path().join("elsewhere"), "*.txt text\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("elsewhere", &file).unwrap();
            "symbolic link".clone_into(&mut harness.name);
            Probe::new(&harness).expect(&call, Fallback);
            fs::remove_file(&file).unwrap();
        }
        fs::write(&file, vec![b'#'; 2 << 20]).unwrap();
        "large".clone_into(&mut harness.name);
        Probe::new(&harness).check(&call);
        fs::write(&file, format!("*.txt {}\n", "a".repeat(3000))).unwrap();
        "long line".clone_into(&mut harness.name);
        Probe::new(&harness).expect(&call, Fallback);
    }

    /// A driver with a `textconv` is in the way only where the attributes
    /// give it to the path, as Git for Windows' own `astextplain` is given to
    /// `*.doc` and the like.
    #[test]
    fn a_textconv_driver_in_the_way_is_left_to_git() {
        // The attribute file, whether the daemon answers for `w.txt`, and
        // for `w.doc`.
        let cases: &[(&str, &str, Expect, Expect)] = &[
            ("", "", Native, Native),
            ("*.doc diff=astextplain\n", "info", Native, Fallback),
            ("*.doc diff=other\n", "info", Native, Native),
            ("*.doc -diff\n*.doc diff\n", "info", Native, Native),
            ("*.DOC diff=astextplain\n", "info", Native, Fallback),
            ("w.doc diff=astextplain\n", "info", Native, Fallback),
            ("w.txt diff=astextplain\n", "info", Fallback, Native),
            ("**/*.doc diff=astextplain\n", "info", Fallback, Fallback),
            (
                "*.doc text diff=astextplain eol=lf\n",
                "root",
                Native,
                Fallback,
            ),
            (
                "[attr]word diff=astextplain\n*.doc word\n",
                "root",
                Native,
                Fallback,
            ),
            (
                "[attr]a diff=astextplain\n[attr]b a\n*.doc b\n",
                "root",
                Native,
                Fallback,
            ),
            (
                "[attr]word diff=other\n*.doc word\n",
                "root",
                Native,
                Native,
            ),
            ("*.doc diff=astextplain\n", "dir", Native, Native),
            ("*.doc diff=astextplain\n", "xdg", Native, Fallback),
        ];
        for (content, place, txt, doc) in cases {
            let mut harness = Harness::new(Fixture::Clean);
            let home = isolate(&mut harness);
            format!("{place} {content:?}").clone_into(&mut harness.name);
            for name in ["w.txt", "w.doc", "dir/w.doc"] {
                fs::create_dir_all(harness.repo.path().join(name).parent().unwrap()).unwrap();
                fs::write(harness.repo.path().join(name), "banana\n").unwrap();
            }
            git(&harness.repo, &["add", "w.txt", "w.doc", "dir/w.doc"]);
            commit(&harness.repo);
            git(
                &harness.repo,
                &["config", "diff.astextplain.textconv", "sed s/a/Z/"],
            );
            let file = match *place {
                "root" => harness.repo.path().join(".gitattributes"),
                "dir" => harness.repo.path().join("other/.gitattributes"),
                "info" => harness.repo.path().join(".git/info/attributes"),
                _ => home.join(".config/git/attributes"),
            };
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, content).unwrap();
            let mut probe = Probe::new(&harness);
            for call in calls("HEAD:w.txt") {
                probe.expect(&argv(&call), *txt);
            }
            // Git for Windows' own attributes give `*.doc` to `astextplain`.
            let doc = if cfg!(windows) { Fallback } else { *doc };
            for call in calls("HEAD:w.doc") {
                probe.expect(&argv(&call), doc);
            }
            if *place == "info" && doc == Fallback && !content.contains("**") {
                // The same file name in a directory.
                probe.expect(&["show", "--textconv", "HEAD:dir/w.doc"], Fallback);
            }
        }
    }

    /// A driver with a `textconv` changes what git prints, wherever it is
    /// set; the daemon leaves every call to git then.
    #[test]
    fn a_textconv_driver_is_left_to_git() {
        type Case<'a> = (&'a str, &'a [(&'a str, &'a str)], Expect);
        let cases: &[Case] = &[
            ("nothing", &[], Native),
            (
                "a driver without textconv",
                &[("diff.x.cachetextconv", "true")],
                Native,
            ),
            (
                "a driver's other keys",
                &[("diff.x.funcname", "^f"), ("diff.x.binary", "true")],
                Native,
            ),
            ("textconv", &[("diff.x.textconv", "sed s/a/Z/")], Fallback),
            (
                // Drivers are named as written.
                "textconv, other case",
                &[("Diff.X.TextConv", "sed s/a/Z/")],
                Native,
            ),
            (
                "textconv of another driver",
                &[("diff.y.textconv", "sed s/a/Z/")],
                Native,
            ),
            ("an unrelated textconv", &[("textconv.x", "y")], Native),
            (
                "log.showSignature",
                &[("log.showSignature", "false")],
                Fallback,
            ),
            (
                "core.attributesFile",
                &[("core.attributesFile", "/nowhere")],
                Fallback,
            ),
            ("attr.tree", &[("attr.tree", "HEAD")], Fallback),
            (
                "notes.displayRef",
                &[("notes.displayRef", "bogus")],
                Fallback,
            ),
            (
                "notes.displayRef set",
                &[("notes.displayRef", "refs/notes/*")],
                Fallback,
            ),
            (
                "notes.rewriteRef",
                &[("notes.rewriteRef", "refs/notes/x")],
                Native,
            ),
            ("diff.external", &[("diff.external", "true")], Native),
            ("core.pager", &[("core.pager", "cat")], Native),
        ];
        for (name, config, expect) in cases {
            let mut harness = Harness::new(Fixture::Clean);
            isolate(&mut harness);
            (*name).clone_into(&mut harness.name);
            fs::write(harness.repo.path().join(".gitattributes"), "*.txt diff=x\n").unwrap();
            fs::write(harness.repo.path().join("a.txt"), "banana\n").unwrap();
            git(&harness.repo, &["add", "a.txt"]);
            commit(&harness.repo);
            for (key, value) in *config {
                git(&harness.repo, &["config", key, value]);
            }
            let mut probe = Probe::new(&harness);
            for path in ["a.txt", "tracked.txt"] {
                for call in calls(&format!("HEAD:{path}")) {
                    probe.expect(&argv(&call), *expect);
                }
            }
        }
        // In a file the configuration includes.
        let mut harness = Harness::new(Fixture::Clean);
        isolate(&mut harness);
        let included = harness.repo.path().join(".git/more.cfg");
        fs::write(included, "[diff \"x\"]\n\ttextconv = sed s/a/Z/\n").unwrap();
        git(&harness.repo, &["config", "include.path", "more.cfg"]);
        fs::create_dir_all(harness.repo.path().join(".git/info")).unwrap();
        fs::write(
            harness.repo.path().join(".git/info/attributes"),
            "*.txt diff=x\n",
        )
        .unwrap();
        Probe::new(&harness).expect(&["show", "--textconv", "HEAD:tracked.txt"], Fallback);
    }
}

/// The extensions of an index, each as git reads it: a body git reads
/// without a word is let through, and one it complains about is left to it.
mod ls_files_extensions {
    use super::*;
    use sha1::{Digest as _, Sha1};

    type Extension = ([u8; 4], Vec<u8>);

    /// What an index is made of: the header and entries, and its
    /// extensions in order (the last is `EOIE`).
    struct Parts {
        head: Vec<u8>,
        extensions: Vec<Extension>,
    }

    fn be32(bytes: &[u8]) -> usize {
        usize::try_from(u32::from_be_bytes(bytes[..4].try_into().unwrap())).unwrap()
    }

    /// Takes an index written with `EOIE`, which says where the extensions
    /// begin, apart.
    fn split(file: &[u8]) -> Parts {
        let end = file.len() - 20;
        let eoie = end - 32;
        assert_eq!(&file[eoie..eoie + 4], b"EOIE", "an index without EOIE");
        let mut at = be32(&file[eoie + 8..]);
        let head = file[..at].to_vec();
        let mut extensions = Vec::new();
        while at < end {
            let length = be32(&file[at + 4..]);
            let signature: [u8; 4] = file[at..at + 4].try_into().unwrap();
            extensions.push((signature, file[at + 8..at + 8 + length].to_vec()));
            at += 8 + length;
        }
        Parts { head, extensions }
    }

    /// The file for these parts, its `EOIE` and checksum made right.
    fn join(parts: &Parts, fix_eoie: bool) -> Vec<u8> {
        let mut file = parts.head.clone();
        let mut headers = Vec::new();
        for (signature, body) in &parts.extensions {
            let mut body = body.clone();
            if fix_eoie && signature == b"EOIE" {
                body = u32::try_from(parts.head.len())
                    .unwrap()
                    .to_be_bytes()
                    .to_vec();
                body.extend_from_slice(&Sha1::digest(&headers));
            }
            let length = u32::try_from(body.len()).unwrap().to_be_bytes();
            headers.extend_from_slice(signature);
            headers.extend_from_slice(&length);
            file.extend_from_slice(signature);
            file.extend_from_slice(&length);
            file.extend_from_slice(&body);
        }
        let sum = Sha1::digest(&file);
        file.extend_from_slice(&sum);
        file
    }

    /// Each way to spoil one body, and the extension left out.
    fn spoiled(body: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        let mut changes = vec![
            ("empty", Vec::new()),
            ("one byte short", body[..body.len() - 1].to_vec()),
            ("half", body[..body.len() / 2].to_vec()),
            ("three bytes", body[..body.len().min(3)].to_vec()),
            ("a byte more", [body, &[0]].concat()),
            ("garbage after", [body, &[0xff; 9]].concat()),
        ];
        // Cut before the last byte, which the untracked cache ends with a
        // NUL for, so that what is cut is inside.
        for cut in [1, 4, 8, 12, 16, 20, 24, 36, 56, 100, 150] {
            if body.len() > cut + 1 {
                let name = Box::leak(format!("{cut} bytes cut inside").into_boxed_str());
                let mut inside = body[..body.len() - 1 - cut].to_vec();
                inside.push(*body.last().unwrap());
                changes.push((name, inside));
            }
        }
        let mut first = body.to_vec();
        if first.len() >= 4 {
            // The version of the ones that have one, the first byte of the
            // others.
            let at = if body[..3] == [0; 3] { 3 } else { 0 };
            first[at] = first[at].wrapping_add(1);
            changes.push(("first byte up", first));
            let mut last = body.to_vec();
            *last.last_mut().unwrap() ^= 0xff;
            changes.push(("last byte flipped", last));
        }
        changes
    }

    /// An index with every extension there is: resolve-undo, the file
    /// system monitor, the untracked cache, the cache tree, and the two
    /// tables that `index.threads` brings.
    fn every_extension(repo: &Repo) -> Vec<u8> {
        let (one, two, three) = (blob(repo, b"1\n"), blob(repo, b"2\n"), blob(repo, b"3\n"));
        let path = "dir/b.txt";
        let nothing = format!("0 {}\t{path}\n", "0".repeat(40));
        let stages =
            format!("100644 {one} 1\t{path}\n100644 {two} 2\t{path}\n100644 {three} 3\t{path}\n");
        git_stdin(
            repo,
            &["update-index", "--index-info"],
            &(nothing + &stages),
        );
        git(repo, &["add", path]);
        git(repo, &["update-index", "--force-untracked-cache"]);
        // A look at the work tree fills the untracked cache.
        fs::create_dir_all(repo.path().join("extra/deep")).unwrap();
        fs::write(repo.path().join("extra/deep/new.txt"), "new\n").unwrap();
        fs::write(repo.path().join("untracked.txt"), "new\n").unwrap();
        git(repo, &["status", "--short"]);
        git(repo, &["status", "--short"]);
        git(repo, &["write-tree"]);
        // The next read drops the monitor's token, so it is made with the
        // write.
        git(
            repo,
            &[
                "-c",
                "index.threads=2",
                "update-index",
                "--fsmonitor",
                "--force-write-index",
            ],
        );
        fs::read(repo.path().join(".git/index")).unwrap()
    }

    /// The index as written, each extension left out, and each spoilt.
    fn cases(written: &[u8]) -> Vec<(String, Vec<u8>)> {
        let parts = split(written);
        assert_eq!(
            join(&parts, true),
            written,
            "the file is put together as git does"
        );
        let with = |at: usize, body: Option<Vec<u8>>| {
            let mut parts = Parts {
                head: parts.head.clone(),
                extensions: parts.extensions.clone(),
            };
            match body {
                Some(body) => parts.extensions[at].1 = body,
                None => {
                    parts.extensions.remove(at);
                }
            }
            parts
        };
        let mut cases = vec![("as written".to_owned(), written.to_vec())];
        for (at, (signature, body)) in parts.extensions.iter().enumerate() {
            let name = String::from_utf8_lossy(signature).into_owned();
            // The tables are made right but for the one spoilt.
            let fix = signature != b"EOIE";
            cases.push((format!("{name} left out"), join(&with(at, None), fix)));
            for (how, changed) in spoiled(body) {
                cases.push((format!("{name} {how}"), join(&with(at, Some(changed)), fix)));
            }
            if signature == b"TREE" {
                // A subtree twice, where git dies.
                let twice = [&b"\0-1 2\n"[..], b"dir\0-1 0\n", b"dir\0-1 0\n"].concat();
                cases.push((
                    "TREE subtree twice".to_owned(),
                    join(&with(at, Some(twice)), true),
                ));
            }
        }
        cases
    }

    /// The index git writes in every version, with and without the offset
    /// table that threads bring, is answered. (v4 drops from each name the
    /// part it has in common with the one before, but for the first of each
    /// block of the table, which drops all of the name before it.)
    #[test]
    fn indexes_git_writes_with_offset_tables_are_answered() {
        let entries: Vec<Entry> = entries()
            .into_iter()
            .filter(|entry| !entry.path.starts_with("size/"))
            .collect();
        let (mut harness, _, _) = lab(entries);
        let file = harness.repo.path().join(".git/index");
        let lines: &[&[&str]] = &[
            &["ls-files", "--stage", "--", "a.txt"],
            &["ls-files", "--stage", "--", "dir"],
            &[
                "ls-files",
                "--stage",
                "--",
                "dir/b.txt",
                "bin/run.sh",
                "link",
            ],
        ];
        // (version, whether an entry is flagged, so that v3 needs extra bytes)
        let kinds = [("2", false), ("3", true), ("4", false), ("4", true)];
        for (version, flagged) in kinds {
            for threads in ["1", "2", "3", "4"] {
                let repo = &harness.repo;
                git(repo, &["read-tree", "HEAD"]);
                git(repo, &["update-index", "--index-version", "2"]);
                if flagged {
                    git(
                        repo,
                        &["update-index", "--skip-worktree", "a.txt", "dir/b.txt"],
                    );
                }
                git(repo, &["update-index", "--index-version", version]);
                git(repo, &["config", "index.threads", threads]);
                git(repo, &["update-index", "--force-write-index"]);
                format!("version {version} flagged {flagged} threads {threads}")
                    .clone_into(&mut harness.name);
                let written = fs::read(&file).unwrap();
                let expected = if flagged && version == "2" {
                    "3"
                } else {
                    version
                };
                assert_eq!(
                    &written[4..8],
                    &expected.parse::<u32>().unwrap().to_be_bytes()
                );
                {
                    let mut probe = Probe::new(&harness);
                    for args in lines {
                        probe.expect(args, Native);
                    }
                }
                if threads == "1" {
                    continue;
                }
                let parts = split(&written);
                let at = parts
                    .extensions
                    .iter()
                    .position(|(signature, _)| signature == b"IEOT")
                    .expect("an IEOT");
                if version != "4" {
                    continue;
                }
                // Spoil the name of the first entry of the second block: it
                // drops nothing of the name before it, which git ignores when
                // it reads by blocks and gix does not.
                let block = be32(&parts.extensions[at].1[4 + 8..]);
                let flags = u16::from_be_bytes([parts.head[block + 60], parts.head[block + 61]]);
                let fixed = if flags & 0x4000 != 0 { 64 } else { 62 };
                let mut spoilt = Parts {
                    head: parts.head.clone(),
                    extensions: parts.extensions.clone(),
                };
                assert!(spoilt.head[block + fixed] < 0x80 && spoilt.head[block + fixed] > 0);
                spoilt.head[block + fixed] = 0;
                fs::write(&file, join(&spoilt, true)).unwrap();
                format!("{} spoilt", harness.name).clone_into(&mut harness.name);
                let mut probe = Probe::new(&harness);
                for args in lines {
                    probe.expect(args, Fallback);
                }
            }
        }
    }

    #[test]
    fn extensions_are_read_as_git_reads_them_or_left_to_it() {
        let entries: Vec<Entry> = entries()
            .into_iter()
            .filter(|entry| !entry.path.starts_with("size/"))
            .collect();
        let (mut harness, _, _) = lab(entries);
        let written = every_extension(&harness.repo);
        let names: Vec<_> = split(&written)
            .extensions
            .iter()
            .map(|(signature, _)| String::from_utf8_lossy(signature).into_owned())
            .collect();
        for wanted in ["TREE", "REUC", "UNTR", "FSMN", "IEOT", "EOIE"] {
            assert!(
                names.iter().any(|name| name == wanted),
                "{wanted} in {names:?}"
            );
        }
        let cases = cases(&written);
        let lines: &[&[&str]] = &[
            &["ls-files", "--stage", "--", "a.txt"],
            &["ls-files", "--stage", "--", "dir/b.txt", "bin/run.sh"],
        ];
        let file = harness.repo.path().join(".git/index");
        let mut git_complained = Vec::new();
        let mut answered = Vec::new();
        for threads in [None, Some("3")] {
            if let Some(count) = threads {
                git(&harness.repo, &["config", "index.threads", count]);
            }
            for (name, bytes) in &cases {
                fs::write(&file, bytes).unwrap();
                format!("{name} (threads {threads:?})").clone_into(&mut harness.name);
                let mut probe = Probe::new(&harness);
                for args in lines {
                    let git = harness.git(args);
                    if probe.check(args) {
                        answered.push(name.clone());
                    } else if !git.status.success() || !git.stderr.is_empty() {
                        git_complained.push(name.clone());
                    }
                }
            }
        }
        // The index as written, with all of its extensions, is answered, and
        // so are those left out.
        assert!(answered.iter().any(|name| name == "as written"));
        for signature in ["TREE", "REUC", "UNTR", "FSMN", "IEOT"] {
            let name = format!("{signature} left out");
            assert!(answered.contains(&name), "{name} is answered");
        }
        // The cases that matter are ones where git says something. (It says
        // nothing of a spoilt untracked cache, which it drops; where it
        // crashes on one depends on the path the cache names.)
        for signature in ["REUC", "FSMN", "IEOT", "TREE"] {
            let found = git_complained
                .iter()
                .any(|name| name.starts_with(signature));
            assert!(found, "{signature}: git complains about no case");
        }
    }
}

/// What `show` reads on the way to a blob that has nothing to do with it,
/// and tells git's caller of on stderr: the notes of the default ref.
mod show_reads {
    use super::*;

    const CALLS: &[&[&str]] = &[
        &["show", "--textconv", "HEAD:tracked.txt"],
        &[
            "-c",
            "i18n.logOutputEncoding=UTF-8",
            "show",
            "--textconv",
            "HEAD:tracked.txt",
        ],
        &["show", "main:tracked.txt"],
    ];

    fn run(name: &str, setup: impl FnOnce(&Repo), expect: Expect) {
        let mut harness = Harness::new(Fixture::Clean);
        name.clone_into(&mut harness.name);
        setup(&harness.repo);
        let mut probe = Probe::new(&harness);
        for args in CALLS {
            probe.expect(args, expect);
        }
    }

    /// What `show` reads of the configuration (the keys of the log family, the
    /// diff drivers', the notes') costs the forms that do not read it nothing.
    #[test]
    fn what_show_reads_of_the_configuration_costs_the_other_forms_nothing() {
        for (key, value) in [
            ("diff.color.meta", "bogus"),
            ("notes.displayRef", "bogus"),
            ("mailmap.blob", "bogus"),
        ] {
            let mut harness = Harness::new(Fixture::Clean);
            format!("{key}={value}").clone_into(&mut harness.name);
            git(&harness.repo, &["config", key, value]);
            let mut probe = Probe::new(&harness);
            probe.expect(CALLS[0], Fallback);
            probe.expect(&["rev-parse", "HEAD"], Native);
            probe.expect(&["ls-files", "--stage", "--", "tracked.txt"], Native);
        }
    }

    fn notes_ref(repo: &Repo, content: &str) {
        let path = repo.path().join(".git/refs/notes");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("commits"), content).unwrap();
    }

    #[test]
    fn the_default_notes_ref_is_read_as_git_reads_it() {
        let blob_id = |repo: &Repo| git(repo, &["rev-parse", "HEAD:tracked.txt"]);
        run("no notes", |_| {}, Native);
        run(
            "notes of another ref",
            |r| {
                git(r, &["notes", "--ref=other", "add", "-m", "x", "HEAD"]);
            },
            Native,
        );
        run(
            "a ref that is not the notes ref",
            |r| git(r, &["update-ref", "refs/notes/commits-not", "HEAD"]).clear(),
            Native,
        );
        run(
            "notes",
            |r| {
                git(r, &["notes", "add", "-m", "x", "HEAD"]);
            },
            Fallback,
        );
        run(
            "notes, packed",
            |r| {
                git(r, &["notes", "add", "-m", "x", "HEAD"]);
                git(r, &["pack-refs", "--all"]);
            },
            Fallback,
        );
        run(
            "a blob",
            |r| {
                let id = blob_id(r);
                git(r, &["update-ref", "refs/notes/commits", &id]);
            },
            Fallback,
        );
        run(
            "a blob, packed",
            |r| {
                let id = blob_id(r);
                git(r, &["update-ref", "refs/notes/commits", &id]);
                git(r, &["pack-refs", "--all"]);
            },
            Fallback,
        );
        run(
            "a commit",
            |r| {
                git(r, &["update-ref", "refs/notes/commits", "HEAD"]);
            },
            Fallback,
        );
        run(
            "an id that is not an object",
            |r| notes_ref(r, &format!("{}\n", "a".repeat(40))),
            Fallback,
        );
        run("a broken ref", |r| notes_ref(r, "not an id\n"), Fallback);
        run("an empty ref", |r| notes_ref(r, ""), Fallback);
        run(
            "a dangling symbolic ref",
            |r| notes_ref(r, "ref: refs/notes/missing\n"),
            Fallback,
        );
        run(
            "a symbolic ref to notes",
            |r| {
                git(r, &["notes", "--ref=real", "add", "-m", "x", "HEAD"]);
                notes_ref(r, "ref: refs/notes/real\n");
            },
            Fallback,
        );
        run(
            "core.notesRef",
            |r| {
                git(r, &["config", "core.notesRef", "refs/notes/mine"]);
            },
            Fallback,
        );
        run(
            "core.notesRef with notes",
            |r| {
                git(r, &["config", "core.notesRef", "refs/notes/mine"]);
                git(r, &["notes", "add", "-m", "x", "HEAD"]);
            },
            Fallback,
        );
    }

    /// Git looks for it in every place that it looks for a revision in.
    #[test]
    fn the_default_notes_ref_is_looked_up_as_a_revision() {
        for place in [
            "refs/{}",
            "refs/tags/{}",
            "refs/heads/{}",
            "refs/remotes/{}",
            "refs/remotes/{}/HEAD",
        ] {
            let full = place.replace("{}", "refs/notes/commits");
            // Git packs no branch that is not a commit.
            let branch = full.starts_with("refs/heads/");
            let target = if branch { "HEAD" } else { "HEAD:tracked.txt" };
            for packed in [false, true] {
                let setup = |r: &Repo| {
                    let path = r.path().join(".git").join(&full);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, git(r, &["rev-parse", target])).unwrap();
                    if packed {
                        git(r, &["pack-refs", "--all"]);
                    }
                };
                run(&format!("{full}, packed {packed}"), setup, Fallback);
            }
        }
    }

    /// The mailmap git reads for every `show` unless `log.mailmap` is off:
    /// `.mailmap` at the top of the work tree (not followed if a link),
    /// `mailmap.file` and `mailmap.blob`. A file it cannot open shows on
    /// stderr.
    #[test]
    fn the_mailmap_is_read_as_git_reads_it() {
        let top = |r: &Repo, name: &str| r.path().join(name);
        run("no mailmap", |_| {}, Native);
        run(
            "a .mailmap",
            |r| fs::write(top(r, ".mailmap"), "A <a@example.invalid>\n").unwrap(),
            Native,
        );
        run(
            "an empty .mailmap",
            |r| fs::write(top(r, ".mailmap"), "").unwrap(),
            Native,
        );
        run(
            ".mailmap and mailmap.file",
            |r| {
                fs::write(top(r, ".mailmap"), "A <a@example.invalid>\n").unwrap();
                fs::write(top(r, "other-map"), "B <b@example.invalid>\n").unwrap();
                git(r, &["config", "mailmap.file", "other-map"]);
            },
            Native,
        );
        run(
            "a mailmap.file that is not there",
            |r| {
                git(r, &["config", "mailmap.file", "nowhere"]);
            },
            Native,
        );
        run(
            "a .mailmap that is a directory",
            |r| fs::create_dir(top(r, ".mailmap")).unwrap(),
            Fallback,
        );
        run(
            "mailmap.blob",
            |r| {
                git(r, &["config", "mailmap.blob", "HEAD"]);
            },
            Fallback,
        );
        run(
            "mailmap.blob that is not there",
            |r| {
                git(r, &["config", "mailmap.blob", &"1".repeat(40)]);
            },
            Fallback,
        );
        run(
            "mailmap.blob that is a blob",
            |r| {
                git(r, &["config", "mailmap.blob", "HEAD:tracked.txt"]);
            },
            Fallback,
        );
        // With `log.mailmap` off git reads none of them.
        run(
            "mailmap.blob, log.mailmap off",
            |r| {
                git(r, &["config", "log.mailmap", "false"]);
                git(r, &["config", "mailmap.blob", "HEAD"]);
            },
            Native,
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_mailmap_git_cannot_open_is_left_to_it() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let top = |r: &Repo, name: &str| r.path().join(name);
        // A file nobody may read, unless the test runs as root, which
        // opens it, and git says nothing.
        let unreadable = |path: &std::path::Path| {
            fs::write(path, "A <a@example.invalid>\n").unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            fs::File::open(path).is_err()
        };
        run(
            "a .mailmap that is a link",
            |r| {
                fs::write(top(r, "real-map"), "A <a@example.invalid>\n").unwrap();
                symlink("real-map", top(r, ".mailmap")).unwrap();
            },
            Fallback,
        );
        run(
            "a .mailmap that is a link to nothing",
            |r| symlink("nowhere", top(r, ".mailmap")).unwrap(),
            Fallback,
        );
        run(
            "a .mailmap that is a link, log.mailmap off",
            |r| {
                git(r, &["config", "log.mailmap", "false"]);
                symlink("nowhere", top(r, ".mailmap")).unwrap();
            },
            Native,
        );
        for (name, key) in [
            ("an unreadable .mailmap", None),
            ("an unreadable mailmap.file", Some("mailmap.file")),
        ] {
            let mut harness = Harness::new(Fixture::Clean);
            name.clone_into(&mut harness.name);
            let file = top(&harness.repo, ".mailmap");
            if !unreadable(&file) {
                continue;
            }
            if let Some(key) = key {
                fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
                fs::rename(&file, top(&harness.repo, "unreadable")).unwrap();
                git(&harness.repo, &["config", key, "unreadable"]);
                fs::set_permissions(
                    top(&harness.repo, "unreadable"),
                    fs::Permissions::from_mode(0o000),
                )
                .unwrap();
            }
            let mut probe = Probe::new(&harness);
            for args in CALLS {
                probe.expect(args, Fallback);
            }
            // `log` reads the same files, and shares the check.
            probe.expect(&["log", "-n", "1", "--format=%H"], Fallback);
            // Put back, so the directory can be removed.
            for file in [
                top(&harness.repo, ".mailmap"),
                top(&harness.repo, "unreadable"),
            ] {
                let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o644));
            }
        }
    }
}

/// A key the daemon does not know, in a section these forms read or one
/// they do not, costs no form its in-process answer: only keys git reads on
/// the way to the answer are checked.
#[test]
fn unknown_keys_that_git_does_not_read_cost_no_form() {
    let mut harness = Harness::new(Fixture::Clean);
    "unknown keys".clone_into(&mut harness.name);
    let home = harness.repo.path().with_file_name("home");
    fs::create_dir_all(&home).unwrap();
    harness
        .env
        .push(("HOME".to_owned(), home.to_str().unwrap().to_owned()));
    harness.env.push((
        "XDG_CONFIG_HOME".to_owned(),
        home.to_str().unwrap().to_owned(),
    ));
    for (key, value) in [
        ("index.somethingNew", "1"),
        ("remote.origin.gh-resolved", "base"),
        ("branch.main.vscode-merge-base", "origin/main"),
        ("gpg.format", "openpgp"),
        ("submodule.recurse", "true"),
        ("splitIndex.maxPercentChange", "50"),
        ("notes.rewriteRef", "refs/notes/x"),
        ("diff.x.cachetextconv", "true"),
        ("vscode.setting", "x"),
    ] {
        git(&harness.repo, &["config", key, value]);
    }
    let mut probe = Probe::new(&harness);
    for args in [
        &["rev-parse", "HEAD"][..],
        &["log", "-n", "1", "--format=%H"],
        &["cat-file", "-s", "HEAD:tracked.txt"],
        &["ls-files", "--stage", "--", "tracked.txt"],
        &["show", "--textconv", "HEAD:tracked.txt"],
        &[
            "-c",
            "i18n.logOutputEncoding=UTF-8",
            "show",
            "--textconv",
            "HEAD:tracked.txt",
        ],
    ] {
        probe.expect(args, Native);
    }
}
