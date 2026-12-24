//! Every command that takes a revision, with every spelling of one, in every
//! state of the refs. A command, a spelling or a state is one row here.

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::fs;
use std::path::PathBuf;

use super::{Expect, Expect::Fallback, Expect::Native, Fixture, Harness, git};

/// Leads through a tag, and to a tree of any name.
const TREE: &[&str] = &["cat-file", "-e", "{}^{tree}"];

/// `{}` is the revision. The first prints its ID and reads no object.
const COMMANDS: &[&[&str]] = &[
    &["rev-parse", "{}"],
    &["ls-tree", "-r", "--name-only", "-z", "{}", "--"],
    &["cat-file", "-e", "{}:tracked.txt"],
    &["cat-file", "-e", "{}^{commit}"],
    TREE,
    &["ls-tree", "-l", "{}", "--", "tracked.txt"],
    &["show", "{}:tracked.txt"],
    &["show", "{}:./tracked.txt", "--"],
    &["log", "-1", "--format=%H", "{}", "--"],
    &["log", "--format=%H", "{}..main", "--"],
    &["diff", "--name-status", "{}", "--"],
    &["rev-list", "--count", "old..{}"],
    &["merge-base", "--is-ancestor", "{}", "main"],
];

/// Longer than an ID, so git does not take it for an abbreviated one.
const HEX: &str = "abcdef0123456789abcdef0123456789abcdef012";
const HEX_BRANCH: &str = "refs/heads/abcdef0123456789abcdef0123456789abcdef012";

/// Each spelling and the ref it stands for.
const SPELLINGS: &[(&str, &str)] = &[
    ("HEAD", "HEAD"),
    ("main", "refs/heads/main"),
    ("refs/heads/main", "refs/heads/main"),
    ("heads/main", "refs/heads/main"),
    ("feat.x", "refs/heads/feat.x"),
    ("1_topic", "refs/heads/1_topic"),
    ("team/-topic", "refs/heads/team/-topic"),
    (HEX, HEX_BRANCH),
    (HEX_BRANCH, HEX_BRANCH),
    ("light", "refs/tags/light"),
    ("origin/main", "refs/remotes/origin/main"),
    ("origin", "refs/remotes/origin/HEAD"),
    // The full ID, which is not looked up.
    ("", ""),
];

const PLACES: [&str; 6] = [
    "{}",
    "refs/{}",
    "refs/tags/{}",
    "refs/heads/{}",
    "refs/remotes/{}",
    "refs/remotes/{}/HEAD",
];

/// What a ref file holds, `{}` being the ID of the commit `old`, or where a
/// link leads.
enum Ref {
    File(&'static str),
    Directory,
    #[cfg(unix)]
    Link(&'static str),
}
#[cfg(unix)]
use Ref::Link;
use Ref::{Directory, File};

struct Lab {
    h: Harness,
    old: String,
    id: String,
}

impl Lab {
    fn new(fixture: Fixture) -> Self {
        let h = Harness::new(fixture);
        git(&h, &["branch", "old"]);
        let old = git(&h, &["rev-parse", "HEAD"]);
        git(&h, &["commit", "--allow-empty", "-m", "second"]);
        let id = git(&h, &["rev-parse", "HEAD"]);
        for &(_, full) in SPELLINGS.iter().filter(|(_, full)| full.contains('/')) {
            git(&h, &["update-ref", full, &id]);
        }
        let head = ["refs/remotes/origin/HEAD", "refs/remotes/origin/main"];
        git(&h, &["symbolic-ref", head[0], head[1]]);
        Self { h, old, id }
    }

    /// Each spelling as it is written here, with its ref.
    fn spellings(&self) -> impl Iterator<Item = (&str, &'static str)> {
        let id = |name: &'static str| if name.is_empty() { &*self.id } else { name };
        SPELLINGS.iter().map(move |&(name, full)| (id(name), full))
    }

    fn assert(&self, command: &[&str], rev: &str, route: Expect) {
        let args: Vec<_> = command.iter().map(|arg| arg.replace("{}", rev)).collect();
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        self.h.assert(&args, route);
    }

    fn assert_all(&self, rev: &str, route: Expect) {
        for command in COMMANDS {
            self.assert(command, rev, route);
        }
    }

    /// Puts the ref `full` in place of what is there.
    fn put(&self, full: &str, content: &Ref) -> PathBuf {
        let path = self.h.cwd.join(".git").join(full);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        drop(fs::remove_file(&path).or_else(|_| fs::remove_dir(&path)));
        match content {
            File(text) => fs::write(&path, text.replace("{}", &self.old)).unwrap(),
            Directory => fs::create_dir(&path).unwrap(),
            #[cfg(unix)]
            Link(target) => std::os::unix::fs::symlink(target, &path).unwrap(),
        }
        path
    }
}

#[test]
fn every_command_takes_every_spelling() {
    check_spellings(Fixture::Clean);
}

#[test]
fn every_command_takes_every_spelling_in_a_linked_worktree() {
    check_spellings(Fixture::LinkedWorktree);
}

fn check_spellings(fixture: Fixture) {
    let lab = Lab::new(fixture);
    for state in ["loose", "packed", "loose over packed", "HEAD is remote"] {
        lab.h.case.replace(state.into());
        match state {
            "packed" => drop(git(&lab.h, &["pack-refs", "--all"])),
            "loose over packed" => {
                drop(git(&lab.h, &["commit", "--allow-empty", "-m", "third"]));
                for name in ["main", "feat.x"] {
                    let full = format!("refs/heads/{name}");
                    git(&lab.h, &["update-ref", &full, "HEAD"]);
                }
            }
            "HEAD is remote" => {
                let full = "refs/remotes/origin/main";
                drop(git(&lab.h, &["symbolic-ref", "HEAD", full]));
            }
            _ => {}
        }
        for (rev, _) in lab.spellings() {
            lab.assert_all(rev, Native);
        }
        // HEAD without its name.
        for command in [&["status", "-z"][..], &["log", "-1", "--format=%H"]] {
            lab.h.assert(command, Native);
        }
    }
    lab.h.case.replace("what git alone resolves".into());
    git(&lab.h, &["config", "branch.main.remote", "."]);
    git(&lab.h, &["config", "branch.main.merge", "refs/heads/old"]);
    git(&lab.h, &["update-ref", "ORIG_HEAD", "main"]);
    let id = &lab.id;
    for rev in [
        "ORIG_HEAD",
        "HEAD~1",
        "HEAD^",
        "@{u}",
        "main@{u}",
        "@",
        "nowhere",
        id.get(..10).unwrap(),
    ] {
        lab.assert_all(rev, Fallback);
    }
}

/// A second ref of the name, in each place git looks at and in each form.
/// Over the table every spelling meets every place, and every place every
/// form.
#[test]
fn a_second_ref_of_the_name_is_left_to_git() {
    let forms = [
        File("{}\n"),
        File("ref: refs/heads/old\n"),
        File("ref: refs/heads/none\n"),
        File("garbage\n"),
        File("{}Z\n"),
        #[cfg(unix)]
        Link("refs/heads/old"),
        #[cfg(unix)]
        Link("refs/heads/none"),
    ];
    let lab = Lab::new(Fixture::Clean);
    for (i, (rev, full)) in lab.spellings().enumerate() {
        let places = PLACES.map(|place| place.replace("{}", rev));
        // Neither the ref itself nor above or below another.
        let free = |place: &&String| {
            let path = lab.h.cwd.join(".git").join(place.as_str());
            let used = path
                .read_dir()
                .is_ok_and(|mut below| below.next().is_some());
            *place != full && !used && !path.parent().unwrap().is_file()
        };
        let places: Vec<_> = places.iter().filter(free).collect();
        for (j, command) in COMMANDS.iter().enumerate() {
            let (place, form) = (places[(i + j) % places.len()], (2 * i + j) % forms.len());
            lab.h.case.replace(format!("{place}, form {form}"));
            let path = lab.put(place, &forms[form]);
            lab.assert(command, rev, Fallback);
            // A directory is no ref.
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            lab.assert(command, rev, Native);
            fs::remove_dir(&path).unwrap();
            #[cfg(unix)]
            {
                let path = lab.put(place, &Link("."));
                lab.assert(command, rev, Native);
                fs::remove_file(path).unwrap();
            }
        }
    }
}

/// The states of the ref itself, with the routes by its name, through HEAD
/// and as an upstream. Git shows a symbolic upstream by another name.
#[test]
fn a_ref_is_read_as_git_reads_it() {
    const TAKEN: [Expect; 3] = [Native; 3];
    const SYMBOLIC: [Expect; 3] = [Native, Native, Fallback];
    const LEFT: [Expect; 3] = [Fallback; 3];
    let states = [
        (File("{}"), TAKEN),
        (File("{}\r\n"), TAKEN),
        (File("{} more\n"), TAKEN),
        (File("ref: refs/heads/old\n"), SYMBOLIC),
        (File("ref:  refs/heads/old\r\n\n"), SYMBOLIC),
        // As many steps as git takes, and through HEAD one more.
        (
            File("ref: refs/heads/deep3\n"),
            [Native, Fallback, Fallback],
        ),
        (File("ref: refs/heads/deep4\n"), LEFT),
        (File("ref: refs/heads/none\n"), LEFT),
        (File("ref: refs/heads/old\nmore\n"), LEFT),
        (File("ref: ORIG_HEAD\n"), LEFT),
        (File("{}Z\n"), LEFT),
        (File(" {}\n"), LEFT),
        (File(""), LEFT),
        // The packed ref is what git takes then, but not behind a link.
        (Directory, TAKEN),
        #[cfg(unix)]
        (Link("../tags"), [Fallback, Fallback, Native]),
        #[cfg(unix)]
        (Link("old"), TAKEN),
        #[cfg(unix)]
        (Link("refs/heads/old"), LEFT),
        #[cfg(unix)]
        (Link("refs/heads/none"), LEFT),
        #[cfg(unix)]
        (Link("none"), LEFT),
    ];
    let lab = Lab::new(Fixture::Clean);
    for (deep, next) in ["old", "deep1", "deep2", "deep3"].iter().enumerate() {
        let full = format!("refs/heads/deep{}", deep + 1);
        git(
            &lab.h,
            &["symbolic-ref", &full, &format!("refs/heads/{next}")],
        );
    }
    // Where a link to refs/heads/old would lead as a path.
    git(&lab.h, &["update-ref", "refs/heads/refs/heads/old", "main"]);
    git(&lab.h, &["update-ref", "ORIG_HEAD", "main"]);
    // Under every state is a packed ref of another commit.
    git(&lab.h, &["update-ref", "refs/heads/topic", "main"]);
    git(&lab.h, &["pack-refs", "--all", "--no-prune"]);
    git(&lab.h, &["config", "branch.main.remote", "."]);
    git(&lab.h, &["config", "branch.main.merge", "refs/heads/topic"]);
    let tracking = ["status", "--porcelain=v2", "-b"];
    for (index, (state, [name, head, upstream])) in states.iter().enumerate() {
        lab.h.case.replace(format!("state {index}"));
        lab.put("refs/heads/topic", state);
        lab.assert_all("topic", *name);
        lab.h.assert(&tracking, *upstream);
        lab.put("HEAD", &File("ref: refs/heads/topic\n"));
        lab.assert_all("HEAD", *head);
        for command in [
            &tracking[..],
            &["status", "-z"],
            &["log", "-n", "5", "--format=%H"],
        ] {
            lab.h.assert(command, *head);
        }
        lab.put("HEAD", &File("ref: refs/heads/main\n"));
    }
    // Without the space gix, which finds the branch for `status -b`, does not
    // read it.
    lab.h.case.replace("no space".into());
    lab.put("refs/heads/topic", &File("ref:refs/heads/old \n"));
    lab.assert_all("topic", Native);
    #[cfg(unix)]
    {
        lab.h
            .case
            .replace("link to the tag `refs`, not to refs/".into());
        git(&lab.h, &["tag", "refs", "old"]);
        lab.put("refs/tags/linked", &Link("refs"));
        lab.assert_all("linked", Native);
    }
}

/// Only an ID to print needs no commit behind the name.
#[test]
fn a_ref_to_another_object() {
    let lab = Lab::new(Fixture::Clean);
    git(&lab.h, &["tag", "-a", "annotated", "-m", "tag"]);
    for (name, object) in [("tree", "main^{tree}"), ("blob", "main:tracked.txt")] {
        git(&lab.h, &["tag", name, object]);
    }
    let missing = "1".repeat(40);
    for state in ["loose", "packed"] {
        lab.h.case.replace(state.into());
        if state == "packed" {
            git(&lab.h, &["pack-refs", "--all"]);
        }
        let gone = lab.h.cwd.join(".git/refs/tags/gone");
        fs::write(&gone, &missing).unwrap();
        for rev in ["annotated", "tree", "blob", "gone", &missing] {
            for command in COMMANDS {
                let leads = *command == TREE && ["annotated", "tree"].contains(&rev);
                let native = command[0] == "rev-parse" || leads;
                lab.assert(command, rev, if native { Native } else { Fallback });
            }
        }
        fs::remove_file(gone).unwrap();
    }
}

/// `git pack-refs` puts a new file in place and then removes the loose refs.
/// gix does not read it again if its time is not later.
#[cfg(unix)]
#[test]
fn a_ref_packed_while_it_is_read() {
    let lab = Lab::new(Fixture::Clean);
    let [packed, topic] =
        ["packed-refs", "refs/heads/topic"].map(|p| lab.h.cwd.join(".git").join(p));
    git(&lab.h, &["branch", "topic", "old"]);
    git(&lab.h, &["pack-refs", "--all"]);
    let before = fs::read(&packed).unwrap();
    let time = packed.metadata().unwrap().modified().unwrap();
    git(&lab.h, &["update-ref", "refs/heads/topic", "main"]);
    git(&lab.h, &["branch", "pad", "main"]);
    git(&lab.h, &["pack-refs", "--all", "--no-prune"]);
    let after = fs::read(&packed).unwrap();
    let replace = |content: &[u8]| {
        let new = packed.with_extension("new");
        fs::write(&new, content).unwrap();
        let file = fs::File::options().write(true).open(&new).unwrap();
        file.set_modified(time).unwrap();
        fs::rename(new, &packed).unwrap();
    };
    let args: Vec<_> = ["rev-parse", "old"]
        .into_iter()
        .chain(std::iter::repeat_n("pad", 1000))
        .chain(["topic"])
        .collect();
    let request = lab.h.request(&args);
    for delay in 0..20 {
        // The branch is at `main` throughout.
        fs::write(&topic, &lab.id).unwrap();
        replace(&before);
        let conn = lab.h.connect();
        let exchange = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(delay));
                replace(&after);
                fs::remove_file(&topic).unwrap();
            });
            lab.h.exchange(conn, &request)
        });
        let answer = String::from_utf8(exchange.stdout).unwrap();
        let last = answer.lines().last().unwrap_or(&lab.id);
        assert_eq!(last, lab.id, "delay {delay}");
    }
}

/// Git asks for a `--` where the argument is a file as well. Elsewhere a file
/// changes nothing.
#[test]
fn a_file_of_the_name() {
    let lab = Lab::new(Fixture::Clean);
    let show = ["show", "{}:tracked.txt"];
    let bare = ["diff", "--name-only", "{}"];
    for (rev, _) in lab.spellings().filter(|(rev, _)| !rev.contains('/')) {
        lab.assert(&bare, rev, Native);
        fs::write(lab.h.cwd.join(rev), "file").unwrap();
        lab.assert(&bare, rev, Fallback);
        for command in COMMANDS.iter().filter(|command| ***command != show) {
            lab.assert(command, rev, Native);
        }
        // A colon starts the name of a stream there. HEAD and an ID are left
        // as they were.
        let stream = cfg!(windows) && rev != "HEAD" && rev != lab.id;
        lab.assert(&show, rev, if stream { Fallback } else { Native });
        #[cfg(unix)]
        {
            let both = lab.h.cwd.join(format!("{rev}:tracked.txt"));
            fs::write(&both, "file").unwrap();
            lab.assert(&show, rev, Fallback);
            fs::remove_file(both).unwrap();
        }
        fs::remove_file(lab.h.cwd.join(rev)).unwrap();
    }
    // `c:tracked.txt` is that file, if the directory is on this drive.
    let drive = lab.h.cwd.to_str().unwrap().get(..1).unwrap();
    let drive = drive.to_ascii_lowercase();
    if cfg!(windows) {
        git(&lab.h, &["branch", &drive]);
        lab.assert(&show, &drive, Fallback);
    }
}

/// A link of the name of another ref. Where git warns of none it still takes
/// the first of the two, here never the one gix finds.
#[cfg(unix)]
#[test]
fn a_link_of_the_name_is_left_to_git() {
    let kinds = ["heads", "tags", "remotes"];
    let lab = Lab::new(Fixture::Clean);
    for warn in ["true", "false"] {
        git(&lab.h, &["config", "core.warnAmbiguousRefs", warn]);
        for (at, link) in kinds.iter().flat_map(|a| kinds.map(|b| (*a, b))) {
            if at == link {
                continue;
            }
            git(&lab.h, &["update-ref", &format!("refs/{at}/x"), "main"]);
            for target in ["../heads/old", "refs/heads/old", "refs/heads/none"] {
                lab.h
                    .case
                    .replace(format!("{at}, {link} to {target}, {warn}"));
                let path = lab.put(&format!("refs/{link}/x"), &Link(target));
                lab.assert_all("x", Fallback);
                fs::remove_file(path).unwrap();
            }
            git(&lab.h, &["update-ref", "-d", &format!("refs/{at}/x")]);
        }
    }
}
