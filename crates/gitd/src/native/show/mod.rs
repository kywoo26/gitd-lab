//! `git show [--textconv] <rev>:<path>`.
//!
//! 1. arguments: `form::TreePath`, with optional `--textconv` and, if the caller
//!    sets it, `-c i18n.logOutputEncoding=UTF-8`, which `show` does not use
//!    for a blob.
//! 2. repository: `show` of a blob prints its bytes, unless a driver of the
//!    path has a `textconv` (`diff.<driver>.textconv`; Git for Windows sets
//!    one for `astextplain`), so no attribute file may name such a driver for
//!    the path. What git reads to find a driver (the attribute files on the
//!    way) must not make it write to stderr (`attributes`). `show` loads
//!    the default notes ref too, so there is none, and the mailmap, so no file
//!    of it may be one git cannot open (`mailmap_files`), and the commit-graph (`commit_graph`) loads. `show` reads its argument as a
//!    revision first, so no file may have the name of the argument (git
//!    would refuse the call as ambiguous). The path names a blob
//!    (`tree_path`) of a size that is held in memory.
//! 3. output: the bytes of the blob.

mod attributes;

use std::io::ErrorKind;
use std::path::Path;

use gitd_proto::form::Show;
use gix::bstr::ByteSlice as _;
use gix::object::Kind;

/// The largest blob answered. A larger one is read from the object
/// database by git, which streams it.
const LIMIT: u64 = 16 << 20;

pub(super) fn answer(show: &Show, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let target = &show.target;
    let config = repo.config_snapshot();
    // `log.showSignature` is `log`'s, `core.attributesFile` and `attr.tree`
    // move the attribute files to places `attributes` does not look at, and
    // git warns on stderr of a notes ref that it cannot resolve
    // (`notes.displayRef`), which `show` reads even for a blob.
    let moved = [
        "log.showSignature",
        "core.attributesFile",
        "attr.tree",
        "notes.displayRef",
    ];
    if moved.iter().any(|key| config.string(*key).is_some()) {
        return None;
    }
    // `show` loads the notes of the default ref, even for a blob (the ref
    // `core.notesRef` names, `GIT_NOTES_REF` is not an accepted variable):
    // git dies on one that is not a notes tree, and warns on stderr of one
    // that is broken or dangling. Any such ref is a ref git reads.
    if config.string("core.notesRef").is_some()
        || !matches!(repo.try_find_reference("refs/notes/commits"), Ok(None))
    {
        return None;
    }
    // And it reads the mailmap, whatever the blob is, and says on stderr of
    // a file it cannot open.
    if super::mailmap_files::on(repo) {
        super::mailmap_files::opens(repo)?;
    }
    // Parsing HEAD can warn about grafts or die on a malformed shallow file,
    // even when showing a blob.
    if repo.common_dir().join("info/grafts").try_exists().ok()? {
        return None;
    }
    quiet_shallow(repo)?;
    // Parsing HEAD also opens the commit-graph and reports read errors.
    super::commit_graph::load(repo).ok()?;
    // git dies on an argument that is also the name of a file. On Windows a
    // name with a colon is not one (a path with a slash after it is not even
    // a valid name, which git reads as a missing file).
    if !cfg!(windows) {
        match cwd.join(target.name()).symlink_metadata() {
            Err(error)
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            _ => return None,
        }
    }
    if show.textconv {
        attributes::quiet(repo, &target.path, &textconv_drivers(config.plumbing()))?;
    }
    let id = super::tree_path::blob(repo, target)?;
    let header = repo.find_header(id).ok()?;
    if header.kind() != Kind::Blob || header.size() > LIMIT {
        return None;
    }
    let blob = repo.find_object(id).ok()?.detach();
    let hash = gix::objs::compute_hash(repo.object_hash(), Kind::Blob, &blob.data).ok()?;
    (hash == id).then_some(blob.data)
}

fn quiet_shallow(repo: &gix::Repository) -> Option<()> {
    // Use Git's path. gix allows a separate path via its own configuration.
    let path = repo.common_dir().join("shallow");
    match path.symlink_metadata() {
        Err(err) if err.kind() == ErrorKind::NotFound => Some(()),
        Ok(meta) if meta.is_file() => std::fs::read(path).ok()?.lines()
            .all(|line| line.len() == 40 && line.iter().all(u8::is_ascii_hexdigit))
            .then_some(()),
        _ => None,
    }
}

/// The diff drivers with a `textconv`. With `show --textconv` git runs it
/// for a path whose `diff` attribute names one, and prints what it writes.
fn textconv_drivers(config: &gix::config::File) -> Vec<String> {
    config
        .sections()
        .filter(|section| {
            section.header().name().eq_ignore_ascii_case(b"diff")
                && section
                    .body()
                    .value_names()
                    .any(|key| key.eq_ignore_ascii_case("textconv"))
        })
        .filter_map(|section| section.header().subsection_name().map(ToString::to_string))
        .collect()
}
