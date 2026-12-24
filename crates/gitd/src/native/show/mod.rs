//! `git show [--textconv] <rev>:<path> [--]`.
//!
//! 1. arguments: `form::Show`. The path after `<rev>:./` starts at the
//!    caller's directory, so it is put after what `rev-parse --show-prefix`
//!    prints, and what git reads for the path it reads for the whole one.
//! 2. repository: `show` of a blob prints its bytes, unless a driver of the
//!    path has a `textconv` (`diff.<driver>.textconv`; Git for Windows sets
//!    one for `astextplain`), so no attribute file may name such a driver for
//!    the path. What git reads to find a driver (the attribute files on the
//!    way) must not make it write to stderr (`attributes`). `show` loads
//!    the default notes ref too, so there is none, and the mailmap, so no file
//!    of it may be one git cannot open (`mailmap_files`), and the commit-graph (`commit_graph`) loads. `show` reads its argument as a
//!    revision first, so without a `--` no file may have the name of the
//!    argument (git would refuse the call as ambiguous). The path names a blob
//!    (`tree_path`) of a size that is held in memory.
//! 3. output: the bytes of the blob.

mod attributes;

use std::path::Path;

use gitd_proto::form::{Rev, RevParsePart, Show, TreePath};
use gix::object::Kind;

use super::revision::{absent, unambiguous};

/// The largest blob answered. A larger one is read from the object
/// database by git, which streams it.
const LIMIT: u64 = 16 << 20;

pub(super) fn answer(show: &Show, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    let mut target = show.target.clone();
    if show.relative {
        let prefix = super::rev_parse::answer(&[RevParsePart::ShowPrefix], repo, cwd)?;
        let prefix = String::from_utf8(prefix).ok()?;
        target.path.insert_str(0, prefix.strip_suffix('\n')?);
    }
    let TreePath { rev, path } = &target;
    let config = repo.config_snapshot();
    // `log.showSignature` is `log`'s, `core.attributesFile` and `attr.tree`
    // move the attribute files to places `attributes` does not look at, and
    // git warns on stderr of a notes ref that it cannot resolve
    // (`notes.displayRef`), which `show` reads even for a blob.
    let moved = ["core.attributesFile", "attr.tree", "notes.displayRef"];
    let signed = config.boolean("log.showSignature") == Some(true);
    if signed || moved.iter().any(|key| config.string(*key).is_some()) {
        return None;
    }
    // `show` loads the notes of the default ref, even for a blob (the ref
    // `core.notesRef` names, `GIT_NOTES_REF` is not an accepted variable):
    // git dies on one that is not a notes tree, and warns on stderr of one
    // that is broken or dangling. It looks the name up as any revision, so
    // `refs/tags/refs/notes/commits` is such a ref as well.
    if config.string("core.notesRef").is_some() {
        return None;
    }
    unambiguous(repo, "refs/notes/commits", None)?;
    // And it reads the mailmap, whatever the blob is, and says on stderr of
    // a file it cannot open.
    if super::mailmap_files::on(repo) {
        super::mailmap_files::opens(repo)?;
    }
    // Git registers shallow IDs as commits, which can affect blob lookup.
    if !absent(&repo.common_dir().join("shallow")) {
        return None;
    }
    let objects = super::objects::Objects::new(repo)?;
    super::commit_graph::load(repo).ok()?;
    // git dies on an argument that is also the name of a file. On Windows a
    // colon ends the name of a drive, if that is one letter, or of a file
    // with a stream of the name after it.
    let clear = match (&show.ambiguous, rev) {
        (None, _) => true,
        (Some(argument), _) if !cfg!(windows) => absent(&cwd.join(argument)),
        (_, Rev::Name(name)) => name.len() > 1 && absent(&cwd.join(name)),
        (_, Rev::Head | Rev::Id(_)) => true,
    };
    clear.then_some(())?;
    if show.textconv {
        attributes::quiet(repo, path, &textconv_drivers(config.plumbing()))?;
    }
    let id = super::tree_path::blob(objects, &target)?;
    let header = objects.stat(id)?;
    if header.kind() != Kind::Blob || header.size() > LIMIT {
        return None;
    }
    let blob = objects.find(id)?.detach();
    let hash = gix::objs::compute_hash(repo.object_hash(), Kind::Blob, &blob.data).ok()?;
    (hash == id).then_some(blob.data)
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
