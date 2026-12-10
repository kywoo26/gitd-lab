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

/// A filter attribute, a driver for it, or a driver nothing asks for.
pub(crate) fn driver(lab: &mut Lab, rng: &mut Rng) -> String {
    let what = rng.below(4);
    match what {
        0 | 1 => {
            let file = rng.pick(&[".gitattributes", "dir/.gitattributes"]);
            let mut content = fs::read(lab.path(file)).unwrap_or_default();
            content.extend_from_slice(b"*.txt filter=missing\n");
            lab.write(file, &content);
        }
        2 => drop(lab.git(&["config", "filter.missing.clean", "cat"])),
        _ => drop(lab.git(&["config", "filter.unused.clean", "cat"])),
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
