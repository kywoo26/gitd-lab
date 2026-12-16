//! Parity for Git's pack-index loading, through the client and daemon.

#![expect(clippy::string_slice, reason = "Fixture object IDs are ASCII hex")]
#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

mod common;

use std::fs;
use std::path::Path;

use common::{Expect, Harness};
use gitd_proto::form::{self, Form};
use testkit::Fixture;

use Expect::{Fallback, Native};

fn git(h: &Harness, args: &[&str]) {
    let output = h.git(args);
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

const BODY_LOG: &[&str] = &["log", "-1", "--format=%B"];
const GRAPH_LOG: &[&str] = &["log", "-2", "--format=%H %P"];

/// Exercise each caller of the pack loader with a usable commit graph.
fn all_forms(h: &Harness, objects: Expect) {
    for (form, args) in form::examples() {
        let route = match form {
            Form::ConfigGet(_)
            | Form::RevParseHead
            | Form::RevParse(_)
            | Form::SymbolicRef
            | Form::DiffNameStatus
            | Form::LsFilesStage(_)
            | Form::LsFilesOthers
            | Form::SubmoduleStatus => Native,
            Form::Log(log) if log.hash_only() => Native,
            Form::Log(_)
            | Form::MergeBase(_)
            | Form::RevList(_)
            | Form::ForEachRef(_)
            | Form::Status(_)
            | Form::CatFile(_)
            | Form::Show(_)
            | Form::DiffNames(_)
            | Form::LsTree => objects,
        };
        h.assert(args, route);
    }
    h.assert(BODY_LOG, objects);
    h.assert(GRAPH_LOG, Native);
}

/// Cover both a single path lookup and tree enumeration with and without
/// MIDX, plus commit loading and traversal with or without a commit graph.
fn pack_reads(h: &Harness, objects: Expect, graph: bool) {
    h.assert(&["cat-file", "-s", "HEAD:tracked.txt"], objects);
    h.assert(
        &["ls-tree", "-r", "--name-only", "-z", "HEAD", "--"],
        objects,
    );
    h.assert(BODY_LOG, objects);
    h.assert(GRAPH_LOG, if graph { Native } else { objects });
}

fn corruptions(h: &mut Harness, path: &Path, midx: bool) {
    let original = fs::read(path).unwrap();
    let saved = path.with_extension("saved");
    // Git writes these files read-only, including on Windows.
    fs::rename(path, &saved).unwrap();
    let patched = |offset, bytes: &[u8]| {
        let mut contents = original.clone();
        contents[offset..offset + bytes.len()].copy_from_slice(bytes);
        contents
    };
    let fanout = if midx {
        let entry = original[12..]
            .as_chunks::<12>()
            .0
            .iter()
            .find(|entry| &entry[..4] == b"OIDF")
            .unwrap();
        usize::try_from(u64::from_be_bytes(entry[4..].try_into().unwrap())).unwrap()
    } else {
        8
    };
    for (name, bytes) in [
        ("empty", vec![]),
        ("short header", original[..4].to_vec()),
        ("truncated", original[..original.len() - 1].to_vec()),
        ("signature", patched(0, b"XXXX")),
        (
            "version",
            if midx {
                patched(4, &[3])
            } else {
                patched(4, &3_u32.to_be_bytes())
            },
        ),
        ("fanout", patched(fanout, &u32::MAX.to_be_bytes())),
    ] {
        fs::write(path, bytes).unwrap();
        h.name = format!("{} {name}", path.display());
        let result = h.git(BODY_LOG);
        assert!(!result.stderr.is_empty(), "{}", h.name);
        h.assert_route(BODY_LOG, Fallback, Some(result));
        h.assert(GRAPH_LOG, Native);
    }
    h.name = format!(
        "{} trailer checksum is not verified at open",
        path.display()
    );
    fs::write(
        path,
        patched(original.len() - 1, &[original[original.len() - 1] ^ 1]),
    )
    .unwrap();
    pack_reads(h, Native, true);
    fs::remove_file(path).unwrap();
    fs::create_dir(path).unwrap();
    h.name = format!("{} is a directory", path.display());
    pack_reads(h, Fallback, true);
    fs::remove_dir(path).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::write(path, original).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(path).is_err() {
            h.name = format!("{} is unreadable", path.display());
            pack_reads(h, Fallback, true);
        }
        fs::remove_file(path).unwrap();
    }
    fs::rename(saved, path).unwrap();
}

#[test]
fn pack_indexes_match_git_at_load_time() {
    let mut h = Harness::new(Fixture::AheadBehind);
    git(&h, &["gc"]);
    let pack_dir = h.repo.path().join(".git/objects/pack");
    let idx = fs::read_dir(&pack_dir)
        .unwrap()
        .find_map(|entry| {
            let path = entry.unwrap().path();
            path.extension()
                .is_some_and(|ext| ext == "idx")
                .then_some(path)
        })
        .unwrap();
    h.name = "after gc without MIDX".into();
    all_forms(&h, Native);
    corruptions(&mut h, &idx, false);

    git(&h, &["multi-pack-index", "write"]);
    let midx = pack_dir.join("multi-pack-index");
    h.name = "single pack with MIDX".into();
    // Check each command's output with a working MIDX as well as without one.
    all_forms(&h, Native);
    corruptions(&mut h, &midx, true);

    let pack = idx.with_extension("pack");
    let saved = idx.with_extension("saved");
    fs::rename(&pack, &saved).unwrap();
    h.name = "pack missing from MIDX".into();
    all_forms(&h, Fallback);
    fs::rename(saved, pack).unwrap();

    git(&h, &["config", "core.commitGraph", "false"]);
    fs::rename(&midx, midx.with_extension("saved")).unwrap();
    fs::write(&midx, b"bad").unwrap();
    h.name = "corrupt MIDX without a usable commit graph".into();
    pack_reads(&h, Fallback, false);
    git(&h, &["config", "core.multiPackIndex", "false"]);
    h.name = "corrupt MIDX with core.multiPackIndex=false".into();
    pack_reads(&h, Native, false);
    fs::remove_file(midx).unwrap();
    git(&h, &["config", "core.multiPackIndex", "true"]);
    git(&h, &["commit", "-qm", "loose commit", "--allow-empty"]);
    git(&h, &["repack", "-d", "--write-midx"]);
    assert!(
        fs::read_dir(&pack_dir)
            .unwrap()
            .filter(|entry| entry
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|ext| ext == "idx"))
            .count()
            >= 2
    );
    h.name = "multiple packs after repack -d --write-midx".into();
    pack_reads(&h, Native, false);
    let midx = pack_dir.join("multi-pack-index");
    fs::rename(&midx, midx.with_extension("repacked")).unwrap();
    h.name = "multiple packs without MIDX".into();
    pack_reads(&h, Native, false);
}

#[test]
fn diff_reads_pack_indexes_when_attributes_come_from_the_index() {
    let h = Harness::new(Fixture::Clean);
    git(&h, &["config", "core.autocrlf", "false"]);
    let attrs = h.repo.path().join(".gitattributes");
    fs::write(&attrs, "tracked.txt text eol=lf\n").unwrap();
    git(&h, &["add", ".gitattributes"]);
    git(&h, &["commit", "-qm", "attributes"]);
    git(&h, &["gc"]);
    fs::remove_file(attrs).unwrap();
    fs::write(h.repo.path().join("tracked.txt"), "different\n").unwrap();
    let argv = &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"];
    h.assert(argv, Native);
    fs::write(
        h.repo.path().join(".git/objects/pack/multi-pack-index"),
        b"bad",
    )
    .unwrap();
    h.assert(argv, Fallback);
}

#[test]
fn worktree_diff_and_status_open_pack_indexes_when_needed() {
    const DIFF: &[&str] = &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"];
    let forms: &[(&[&str], Expect, Expect)] = &[
        (DIFF, Native, Fallback),
        (&["status", "--porcelain=v2"], Fallback, Fallback),
        (&["status", "--porcelain=v2", "-b"], Fallback, Fallback),
        (&["status", "--porcelain=v2", "-z"], Fallback, Fallback),
        (&["status", "-z"], Fallback, Fallback),
    ];
    for damaged_midx in [true, false] {
        let mut h = Harness::new(Fixture::Clean);
        git(&h, &["config", "core.autocrlf", "false"]);
        git(&h, &["gc"]);
        git(&h, &["update-index", "--really-refresh"]);
        let pack = h.repo.path().join(".git/objects/pack");
        let damaged = if damaged_midx {
            pack.join("multi-pack-index")
        } else {
            let idx = fs::read_dir(pack)
                .unwrap()
                .find_map(|entry| {
                    let path = entry.unwrap().path();
                    path.extension()
                        .is_some_and(|ext| ext == "idx")
                        .then_some(path)
                })
                .unwrap();
            fs::rename(&idx, idx.with_extension("saved")).unwrap();
            idx
        };
        fs::write(&damaged, b"bad").unwrap();
        for (name, content) in [
            ("clean", None),
            ("same size", Some("modified\n")),
            ("changed size", Some("more content\n")),
        ] {
            h.name = format!("{} {name}", damaged.display());
            if let Some(content) = content {
                fs::write(h.repo.path().join("tracked.txt"), content).unwrap();
            }
            for &(argv, clean, modified) in forms {
                h.assert(argv, if content.is_some() { modified } else { clean });
            }
        }
        git(&h, &["config", "diff.autoRefreshIndex", "false"]);
        h.assert(DIFF, Native);
    }
}

/// An entry as new as the index is compared by content, whether or not git
/// refreshes the index. For a link git reads the target the index records
/// from the object database (`read-cache.c`, `ce_compare_link`), and for a
/// file whose line endings it converts by guessing it reads the indexed
/// blob (`convert.c`, `has_crlf_in_index`). A file it does not convert is
/// hashed without a look at the object database.
#[cfg(unix)]
#[test]
fn diff_opens_pack_indexes_to_compare_content() {
    const DIFF: &[&str] = &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"];
    // The entry, `core.autocrlf`, the attributes, and whether git reads
    // the blob.
    let kinds = [
        ("link", "false", "", true),
        ("file", "input", "", true),
        ("file", "true", "", true),
        ("file", "false", "racy text=auto\n", true),
        ("file", "false", "", false),
    ];
    for (kind, autocrlf, attributes, git_reads) in kinds {
        for damaged_midx in [true, false] {
            for refresh in ["true", "false"] {
                let mut h = Harness::new(Fixture::Clean);
                git(&h, &["config", "core.autocrlf", autocrlf]);
                let info = h.repo.path().join(".git/info");
                fs::create_dir_all(&info).unwrap();
                fs::write(info.join("attributes"), attributes).unwrap();
                let path = h.repo.path().join("racy");
                let make = |path: &Path| {
                    if kind == "link" {
                        std::os::unix::fs::symlink("tracked.txt", path).unwrap();
                    } else {
                        fs::write(path, "content\n").unwrap();
                    }
                };
                make(&path);
                git(&h, &["add", "racy"]);
                git(&h, &["commit", "-qm", "racy"]);
                git(&h, &["gc"]);
                git(&h, &["multi-pack-index", "write"]);
                git(&h, &["config", "diff.autoRefreshIndex", refresh]);
                // The entry is made again until the index that records it
                // is written within the same second.
                let seconds = |path: &Path| {
                    let modified = fs::symlink_metadata(path).unwrap().modified().unwrap();
                    modified
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                };
                let index = h.repo.path().join(".git/index");
                loop {
                    fs::remove_file(&path).unwrap();
                    make(&path);
                    git(&h, &["update-index", "--really-refresh"]);
                    if seconds(&index) <= seconds(&path) {
                        break;
                    }
                }
                let what = format!(
                    "{kind} as new as the index, autocrlf {autocrlf}, {attributes:?}, refresh {refresh}"
                );
                h.name.clone_from(&what);
                h.assert(DIFF, Native);
                let pack = h.repo.path().join(".git/objects/pack");
                let damaged = if damaged_midx {
                    pack.join("multi-pack-index")
                } else {
                    fs::remove_file(pack.join("multi-pack-index")).unwrap();
                    fs::read_dir(&pack)
                        .unwrap()
                        .find_map(|entry| {
                            let path = entry.unwrap().path();
                            path.extension()
                                .is_some_and(|ext| ext == "idx")
                                .then_some(path)
                        })
                        .unwrap()
                };
                fs::rename(&damaged, damaged.with_extension("saved")).unwrap();
                fs::write(&damaged, b"bad").unwrap();
                h.name = format!("{what}, {} damaged", damaged.display());
                let said = !h.git(DIFF).stderr.is_empty();
                assert_eq!(said, git_reads, "{}: whether git reads the blob", h.name);
                h.assert(DIFF, if git_reads { Fallback } else { Native });
            }
        }
    }
}

#[test]
fn submodule_pack_indexes_match_git() {
    const FORMS: &[&[&str]] = &[
        &["status", "--porcelain=v2", "-b"],
        &[
            "--no-optional-locks",
            "status",
            "--untracked-files=all",
            "--branch",
            "--porcelain=2",
            "-z",
        ],
        &["status", "-z"],
        &["status", "-z", "-uall"],
        &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"],
    ];
    let states = [
        ("clean", Fixture::SubmoduleClean, false),
        ("modified", Fixture::SubmoduleModified, false),
        ("new commit", Fixture::SubmoduleClean, true),
    ];
    for (state, fixture, new_commit) in states {
        for damaged_midx in [true, false] {
            let label = format!(
                "{state}, damaged {}",
                if damaged_midx { "MIDX" } else { "idx" }
            );
            let mut h = Harness::new(fixture);
            if new_commit {
                let commit = [
                    "-C",
                    "module",
                    "commit",
                    "-q",
                    "--no-gpg-sign",
                    "--allow-empty",
                    "-m",
                    "more",
                ];
                git(&h, &commit);
            }
            git(&h, &["-C", "module", "gc"]);
            if damaged_midx {
                git(&h, &["-C", "module", "multi-pack-index", "write"]);
            }
            h.name = format!("submodule {label}, healthy");
            for &argv in FORMS {
                h.assert(argv, Native);
            }
            let pack = h.repo.path().join(".git/modules/module/objects/pack");
            let damaged = if damaged_midx {
                pack.join("multi-pack-index")
            } else {
                fs::read_dir(&pack)
                    .unwrap()
                    .find_map(|entry| {
                        let path = entry.unwrap().path();
                        path.extension()
                            .is_some_and(|ext| ext == "idx")
                            .then_some(path)
                    })
                    .unwrap()
            };
            fs::rename(&damaged, damaged.with_extension("saved")).unwrap();
            fs::write(&damaged, b"bad").unwrap();
            h.name = format!("submodule {label}");
            for &argv in FORMS {
                let git_reads = !(new_commit && argv[0] == "diff");
                let result = h.git(argv);
                assert_eq!(!result.stderr.is_empty(), git_reads, "{} {argv:?}", h.name);
                if !damaged_midx && git_reads {
                    assert!(!result.status.success(), "{} {argv:?}", h.name);
                }
                h.assert(argv, Fallback);
            }
            if damaged_midx {
                git(
                    &h,
                    &["-C", "module", "config", "core.multiPackIndex", "false"],
                );
                h.name = format!("submodule {label}, core.multiPackIndex=false");
                for &argv in FORMS {
                    h.assert(argv, Native);
                }
            }
        }
    }
}

#[test]
fn racy_link_blob_in_a_pack_with_another_trailer() {
    let h = Harness::new(Fixture::Clean);
    let root = h.repo.path();
    let link = root.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink("does-not-exist", &link).unwrap();
    #[cfg(windows)]
    match std::os::windows::fs::symlink_file("does-not-exist", &link) {
        Err(err) if err.raw_os_error() == Some(1314) => return,
        result => result.unwrap(),
    }
    git(&h, &["config", "core.symlinks", "true"]);
    git(&h, &["add", "link"]);
    git(&h, &["commit", "-qm", "dangling link"]);
    let oid = h.git(&["rev-parse", "HEAD:link"]);
    assert!(oid.status.success());
    let list = root.join(".git/pack-input");
    fs::write(&list, &oid.stdout).unwrap();
    let packed = h
        .command("git")
        .args([
            "pack-objects",
            "--index-version=2",
            ".git/objects/pack/pack",
        ])
        .stdin(fs::File::open(list).unwrap())
        .output()
        .unwrap();
    assert!(packed.status.success(), "{packed:?}");
    let hash = std::str::from_utf8(&packed.stdout).unwrap().trim();
    let oid = std::str::from_utf8(&oid.stdout).unwrap().trim();
    let objects = root.join(".git/objects");
    let loose = objects.join(&oid[..2]).join(&oid[2..]);
    // prune-packed removes the read-only loose object on Windows too.
    git(&h, &["prune-packed"]);
    assert!(!loose.exists());
    let idx = objects.join(format!("pack/pack-{hash}.idx"));
    let mut bytes = fs::read(&idx).unwrap();
    let offset = bytes.len() - 40;
    bytes[offset] ^= 1;
    fs::rename(&idx, idx.with_extension("saved")).unwrap();
    fs::write(idx, bytes).unwrap();
    let cat = ["cat-file", "-s", "HEAD:link"];
    let oracle = h.git(&cat);
    assert!(!oracle.status.success() && !oracle.stderr.is_empty());
    h.assert_route(&cat, Fallback, Some(oracle));
    // A Git status with locks can rewrite a racy index even after emitting
    // diagnostics. Give the oracle and the client the same initial index.
    let index = root.join(".git/index");
    let original = fs::read(&index).unwrap();
    let stamp = fs::symlink_metadata(&link).unwrap().modified().unwrap();
    let restore = || {
        fs::write(&index, &original).unwrap();
        fs::File::options()
            .write(true)
            .open(&index)
            .unwrap()
            .set_modified(stamp)
            .unwrap();
    };
    for args in [
        &["--no-optional-locks", "status", "--porcelain=v2"][..],
        &["status", "--porcelain=v2", "-b"],
        &["status", "-z", "-uall"],
        &["status", "-z"],
        &["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"],
    ] {
        restore();
        let oracle = h.git(args);
        restore();
        h.assert_route(args, Fallback, Some(oracle));
    }
}
