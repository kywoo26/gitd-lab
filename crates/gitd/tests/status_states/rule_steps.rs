//! Steps on what git reads beside the files it compares, where it writes to
//! stderr or dies and gix says nothing: ignore and attribute files that
//! are links, cannot be read or hold lines git complains about,
//! `.gitmodules` beside a submodule entry, a filter with and without its
//! driver, a name that is not UTF-8, a call from inside `.git`.

use std::fs;

use super::lab::Lab;
use super::steps::Rng;

const RULE_FILES: &[&str] = &[
    ".gitignore",
    "dir/.gitignore",
    "fresh/.gitignore",
    ".gitattributes",
    "dir/.gitattributes",
    "dir/sub/.gitattributes",
];

/// A rule file that is not a file git can read: a link to nothing or to
/// rules, a directory, or a file without permissions.
pub(crate) fn rule_file(lab: &mut Lab, rng: &mut Rng) -> String {
    let file = rng.pick(RULE_FILES);
    let what = rng.below(4);
    let path = lab.path(file);
    let _ = fs::create_dir_all(path.parent().unwrap());
    let _ = fs::remove_file(&path);
    // Now and then a file at the size from which git reads none of it,
    // or just below; sometimes one the index has and the work tree lost.
    if rng.below(6) == 0 {
        let size = (100 << 20) + rng.below(3) as u64 - 1;
        lab.write(file, b"*.txt -text\nb.txt\n#");
        let grown = fs::File::options().write(true).open(&path);
        let _ = grown.and_then(|file| file.set_len(size));
        let indexed = rng.below(4) == 0;
        if indexed {
            lab.git(&["add", "-f", file]);
            let _ = fs::remove_file(&path);
        }
        return format!("{file}:{size}:{indexed}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        match what {
            0 => drop(symlink("nowhere", &path)),
            1 => {
                lab.write("rules", b"*.txt text\n");
                drop(symlink(lab.path("rules"), &path));
            }
            2 => drop(fs::create_dir(&path)),
            _ => {
                lab.write(file, b"*.log\n");
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o000));
            }
        }
    }
    #[cfg(not(unix))]
    drop(fs::create_dir(&path));
    format!("{file}:{what}")
}

/// A rule file in one of the shapes git and gix may read differently, or
/// git with a warning, beside the common ones: a byte order mark, a
/// carriage return that ends no line, mixed line ends, no line end at the
/// end, a NUL, a line near a length that matters, an ASCII prefix read as
/// a byte order mark, a whitespace-only pattern, and globs with uncommon
/// stars or ranges. In the work tree or, now and then, in the index alone.
pub(crate) fn shape(lab: &mut Lab, rng: &mut Rng) -> String {
    let file = rng.pick(RULE_FILES);
    let ignore = file.ends_with(".gitignore");
    let rules: [&[u8]; 2] = if ignore {
        [b"*.txt", b"un*"]
    } else {
        [b"*.txt text eol=crlf", b"\"sp ace.txt\" -text"]
    };
    let [one, two] = rules;
    let padded = |len: usize| [one, b" ", &[b'x'; 2100][..]].concat()[..len].to_vec();
    let what = rng.below(22);
    let content: Vec<u8> = match what {
        0 => [b"\xef\xbb\xbf", one, b"\n", two, b"\n"].concat(),
        1 => [one, b"\n", two, b"\r"].concat(),
        2 => [one, b"\r", two, b"\n"].concat(),
        3 => [one, b"\r\n", two, b"\n"].concat(),
        4 => [one, b"\r\n", two, b"\r\n"].concat(),
        5 => [one, b"\n", two].concat(),
        6 => [one, b"\r\n", two].concat(),
        7 => [one, b"\0\n", two, b"\n"].concat(),
        8 => [one, b"\n\n# ", two, b"\n"].concat(),
        9 => [b"+/v8", one, b"\r\n", two, b"\r\n"].concat(),
        10 if ignore => b"\t\r\n".to_vec(),
        10 => b"\" \" text eol=crlf\r\n".to_vec(),
        11 if ignore => {
            if cfg!(unix) {
                lab.write(&rule_target(file, "\t"), b"visible\n");
            }
            b"*\n!\t\n".to_vec()
        }
        11 => pattern_rule(lab, file, "\x0c", "\x0c"),
        12 => pattern_rule(lab, file, &"*a".repeat(64), &"a".repeat(64)),
        13 => {
            lab.git(&["config", "core.ignoreCase", "true"]);
            let (pattern, name) = if ignore {
                ("[A-z]", "_")
            } else {
                ("[z-a]", "b")
            };
            pattern_rule(lab, file, pattern, name)
        }
        14 => pattern_rule(lab, file, "a**/b", if ignore { "ab" } else { "a/x/b" }),
        15 => {
            lab.git(&["config", "core.ignoreCase", "true"]);
            pattern_rule(lab, file, rng.pick(&["[A]", "[!A]"]), "a")
        }
        16 => pattern_rule(lab, file, "a/b**", "a/bc/d"),
        _ => {
            let len = [1023, 1024, 1025, 2046, 2047, 2048][rng.below(6)];
            let end: &[u8] = [&b"\n"[..], b"\r\n", b"\r", b""][rng.below(4)];
            [&padded(len)[..], end].concat()
        }
    };
    lab.write(file, &content);
    let indexed = rng.below(4) == 0;
    if indexed {
        lab.git(&["add", "-f", file]);
        let _ = fs::remove_file(lab.path(file));
    }
    format!("{file}:{what}:{indexed}")
}

fn rule_target(file: &str, name: &str) -> String {
    file.rsplit_once('/')
        .map_or_else(|| name.to_owned(), |(dir, _)| format!("{dir}/{name}"))
}

fn pattern_rule(lab: &Lab, file: &str, pattern: &str, name: &str) -> Vec<u8> {
    let target = rule_target(file, name);
    if file.ends_with(".gitignore") {
        lab.write(&target, b"visible\n");
        return format!("{pattern}\n").into_bytes();
    }
    if cfg!(unix) || name != "\x0c" {
        // Store LF in the index and leave CRLF on disk, with a changed
        // timestamp so the candidate pattern decides the comparison.
        lab.write(file, b"* text eol=crlf\n");
        lab.write(&target, b"abc\r\n");
        lab.git(&["add", "-f", "--", &target]);
        if let Ok(file) = fs::File::options().write(true).open(lab.path(&target)) {
            let _ = file.set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000),
            );
        }
    }
    format!("{pattern} text eol=crlf\n").into_bytes()
}

/// Attribute lines git reports, or skips with a warning. A long one last.
const LOUD: &[&str] = &[
    "* [",
    "!a.txt text",
    "*.txt -",
    "*.txt builtin_objectmode=100644",
    "[attr]mine text",
    "[attr]-mine text",
    "\"a.txt\" text",
    "*.txt te/xt",
    "",
];

pub(crate) fn loud_attributes(lab: &mut Lab, rng: &mut Rng) -> String {
    let file = rng.pick(&[
        ".gitattributes",
        "dir/.gitattributes",
        ".git/info/attributes",
    ]);
    let line = match rng.pick(LOUD) {
        "" => format!("*.txt {}", "x".repeat(2100)),
        line => line.to_owned(),
    };
    let mut content = fs::read(lab.path(file)).unwrap_or_default();
    content.extend_from_slice(format!("{line}\n").as_bytes());
    lab.write(file, &content);
    format!("{file}:{}", &line[..line.len().min(40)])
}

/// What `.gitmodules` may say about the path the `gitlink` step uses.
const MODULES: &[&str] = &[
    "[submodule \"module\"]\n\tpath = module\n\turl = https://example.invalid/m.git\n",
    "[submodule \"module\"]\n\tpath = module\n\turl = ./m\n\tignore = all\n\tshallow = true\n",
    "[submodule \"module\"]\n\tpath = module\n\turl = ./m\n\tignore = invalid\n",
    "[submodule \"module\"]\n\tpath = module\n\turl = ./m\n\tupdate = !rm\n",
    "[submodule \"module\"]\n\tpath = module\n\turl = -upload\n",
    "[submodule \"../up\"]\n\tpath = module\n\turl = ./m\n",
    "[submodule incomplete\n",
    "[submodule \"a\"]\n\tpath = module\n[submodule \"b\"]\n\tpath = module\n",
    "",
];

pub(crate) fn modules(lab: &mut Lab, rng: &mut Rng) -> String {
    let which = rng.below(MODULES.len());
    lab.write(".gitmodules", MODULES[which].as_bytes());
    if rng.below(2) == 0 {
        lab.git(&["add", ".gitmodules"]);
    }
    which.to_string()
}

/// A filter attribute, a driver for it, a driver nothing asks for, or all
/// it takes for git to run one: the attribute, its driver and a file to
/// read. The driver leaves a mark when it runs (`Lab::filter`).
pub(crate) fn driver(lab: &mut Lab, rng: &mut Rng) -> String {
    let what = rng.below(6);
    let attribute = |lab: &Lab, file: &str, line: &[u8]| {
        let mut content = fs::read(lab.path(file)).unwrap_or_default();
        content.extend_from_slice(line);
        lab.write(file, &content);
    };
    match what {
        0 | 1 => {
            let file = rng.pick(&[".gitattributes", "dir/.gitattributes"]);
            attribute(lab, file, b"*.txt filter=missing\n");
        }
        2 => drop(lab.git(&["config", "filter.missing.clean", &lab.filter()])),
        3 => {
            let key = rng.pick(&["filter.unused.clean", "filter.upper.clean"]);
            lab.git(&["config", key, &lab.filter()]);
        }
        _ => {
            let key = rng.pick(&["clean", "process", "smudge"]);
            lab.git(&["config", &format!("filter.run.{key}"), &lab.filter()]);
            attribute(lab, ".gitattributes", b"* filter=run\n");
            // Other bytes of the same length, or the same bytes again.
            let path = rng.tracked();
            if let Ok(mut content) = fs::read(lab.path(path)) {
                if let (0, Some(first)) = (rng.below(2), content.first_mut()) {
                    *first = first.wrapping_add(1);
                }
                lab.write(path, &content);
            }
        }
    }
    what.to_string()
}

/// An upstream whose name is not UTF-8, where a file may be called that.
/// Elsewhere the branch is left with an upstream that is not there.
pub(crate) fn upstream_in_bytes(lab: &mut Lab, _: &mut Rng) -> String {
    lab.git(&["config", "remote.origin.url", "https://example.invalid/x"]);
    let fetch = "+refs/heads/*:refs/remotes/origin/*";
    lab.git(&["config", "remote.origin.fetch", fetch]);
    lab.git(&["config", "branch.main.remote", "origin"]);
    lab.git(&["config", "branch.main.merge", "refs/heads/topic"]);
    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let mut merge = lab.command(&["config", "branch.main.merge"]);
        let _ = merge
            .arg(OsStr::from_bytes(b"refs/heads/topic\xff"))
            .output();
        let mut update = lab.command(&["update-ref"]);
        update.arg(OsStr::from_bytes(b"refs/remotes/origin/topic\xff"));
        let _ = update.arg("HEAD").output();
    }
    String::new()
}

/// A commit graph: one git wrote, whole or as a chain, or one it cannot
/// load.
pub(crate) fn commit_graph(lab: &mut Lab, rng: &mut Rng) -> String {
    let what = rng.pick(&[
        "written",
        "split",
        "no graph",
        "cut short",
        "chain of nothing",
    ]);
    let info = lab.path(".git/objects/info");
    let graph = info.join("commit-graph");
    match what {
        "written" => drop(lab.git(&["commit-graph", "write", "--reachable"])),
        "split" => drop(lab.git(&["commit-graph", "write", "--reachable", "--split"])),
        "no graph" => {
            let _ = fs::remove_file(&graph);
            let _ = fs::write(&graph, "no commit graph\n");
        }
        "cut short" => {
            drop(lab.git(&["commit-graph", "write", "--reachable"]));
            if let Ok(bytes) = fs::read(&graph) {
                let _ = fs::remove_file(&graph);
                let _ = fs::write(&graph, &bytes[..bytes.len() / 2]);
            }
        }
        _ => {
            let _ = fs::create_dir_all(info.join("commit-graphs"));
            let chain = info.join("commit-graphs/commit-graph-chain");
            let _ = fs::write(chain, format!("{}\n", "0".repeat(40)));
        }
    }
    what.to_owned()
}

/// The forms are asked inside the repository's own directory from here on.
pub(crate) fn enter_git(lab: &mut Lab, rng: &mut Rng) -> String {
    lab.cwd = rng.pick(&[".git", ".git/objects", ".git/info"]);
    lab.cwd.to_owned()
}

/// Things in the work tree that are neither file, link nor directory, or
/// that cannot be read, and links to other places.
pub(crate) fn odd(lab: &mut Lab, rng: &mut Rng) -> String {
    let what = rng.below(6);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        match what {
            0 => {
                let _ = std::process::Command::new("mkfifo")
                    .arg(lab.path("pipe"))
                    .status();
            }
            1 => {
                lab.write("locked/file.txt", b"locked\n");
                let none = fs::Permissions::from_mode(0o000);
                let _ = fs::set_permissions(lab.path("locked"), none);
            }
            2 => drop(symlink("nowhere", lab.path("dangling"))),
            3 => drop(symlink("dir", lab.path("to-dir"))),
            4 => {
                // A link where a directory with tracked files was.
                lab.write("elsewhere/c.txt", b"charlie\n");
                let _ = fs::remove_dir_all(lab.path("dir"));
                drop(symlink("elsewhere", lab.path("dir")));
            }
            _ => lab.write("fresh/.git", b"gitdir: nowhere\n"),
        }
    }
    #[cfg(not(unix))]
    lab.write("fresh/.git", b"gitdir: nowhere\n");
    what.to_string()
}
