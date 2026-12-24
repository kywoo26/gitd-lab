//! What git's conversions make of the files that were compared, as far as
//! the answer depends on it (`convert.c`, `convert_attrs`).

use std::collections::{BTreeMap, BTreeSet};

use gix::ObjectId;
use gix::attrs::StateRef;
use gix::bstr::{BString, ByteSlice as _};
use gix::filter::plumbing::eol::{self, AttributesDigest};
use gix::index::entry::Mode;

use crate::native::objects::Judged;

/// Whether every git from 2.44 on finds what was found of the `read`
/// files. `None` if one of them
///
/// - goes through a conversion other than that of line endings: `ident`,
///   `working-tree-encoding`, or a `filter` whose driver the configuration
///   has anything about. git passes a file through when its filter is not
///   configured; it runs the command of one that is.
/// - is in `unread`, the files taken for modified by their size alone, each
///   with the index's id, and has that id once its line endings are
///   converted. Such a file is modified to git before 2.98, which goes by
///   the size, and not since (`read-cache.c`, `ie_modified`).
pub(super) fn settled(
    judged: &Judged<'_>,
    index: &gix::index::State,
    read: &[(BString, Mode)],
    unread: &BTreeMap<BString, ObjectId>,
) -> Option<()> {
    if read.is_empty() {
        return Some(());
    }
    let repo = judged.repo();
    let config = repo.config_snapshot();
    let links = repo.filesystem_options().is_ok_and(|fs| fs.symlink);
    // Git converts regular files (including plain-file link checkouts)
    // using attr.tree, which this worktree/index stack cannot see.
    let regular = |mode: Mode| mode != Mode::SYMLINK || !links;
    if config.string("attr.tree").is_some() && read.iter().any(|(_, mode)| regular(*mode)) {
        return None;
    }
    let drivers: BTreeSet<BString> = config
        .plumbing()
        .sections_by_name("filter")
        .into_iter()
        .flatten()
        .filter_map(|section| section.header().subsection_name().map(BString::from))
        .collect();
    // `input` is no boolean.
    let auto = config.boolean("core.autocrlf");
    let auto = auto.unwrap_or_else(|| config.string("core.autocrlf").is_some());
    let source = gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping;
    let mut stack = repo.attributes_only(index, source).ok()?;
    let names = ["filter", "ident", "working-tree-encoding"];
    let mut others = stack.selected_attribute_matches(names);
    let mut endings = stack.selected_attribute_matches(["text", "crlf", "eol"]);
    for (path, mode) in read {
        let platform = stack.at_entry(path.as_bstr(), Some(*mode)).ok()?;
        platform.matching_attributes(&mut others);
        let none = others
            .iter_selected()
            .all(|found| match found.assignment.state {
                StateRef::Unset | StateRef::Unspecified => true,
                StateRef::Value(driver) if found.assignment.name.as_str() == "filter" => {
                    !drivers.contains(driver.as_bstr())
                }
                _ => false,
            });
        none.then_some(())?;
        let Some(id) = unread.get(path).filter(|_| regular(*mode)) else {
            continue;
        };
        platform.matching_attributes(&mut endings);
        let mut states = endings.iter_selected().map(|found| found.assignment.state);
        let digest = line_endings(states.next()?, states.next()?, states.next()?, auto);
        if digest != AttributesDigest::Binary && stored(judged, path, *id, digest)? == *id {
            return None;
        }
    }
    Some(())
}

/// How git converts line endings on the way in: not at all (`Binary`), all
/// of them (`TextInput`), or if the file and what the index has for it look
/// like text (`TextAutoInput`). `crlf` counts where `text` has no value git
/// knows, `eol` where neither has, and at last `auto`, whether
/// `core.autocrlf` is on.
fn line_endings(
    text: StateRef<'_>,
    crlf: StateRef<'_>,
    eol: StateRef<'_>,
    auto: bool,
) -> AttributesDigest {
    let given = |state: StateRef<'_>| match state {
        StateRef::Set => Some(AttributesDigest::TextInput),
        StateRef::Unset => Some(AttributesDigest::Binary),
        StateRef::Value(value) if value.as_bstr() == "input" => Some(AttributesDigest::TextInput),
        StateRef::Value(value) if value.as_bstr() == "auto" => {
            Some(AttributesDigest::TextAutoInput)
        }
        StateRef::Value(_) | StateRef::Unspecified => None,
    };
    let ending = |word: &str| matches!(eol, StateRef::Value(value) if value.as_bstr() == word);
    match given(text).or_else(|| given(crlf)) {
        Some(digest) => digest,
        None if ending("lf") || ending("crlf") => AttributesDigest::TextInput,
        None if auto => AttributesDigest::TextAutoInput,
        None => AttributesDigest::Binary,
    }
}

/// The id the file at `path` has once its line endings are converted, where
/// the index has `id` for it. `None` if it or that blob cannot be read.
fn stored(
    judged: &Judged<'_>,
    path: &BString,
    id: ObjectId,
    digest: AttributesDigest,
) -> Option<ObjectId> {
    let file = judged.repo().workdir()?;
    let file = std::fs::read(file.join(gix::path::from_bstr(path.as_bstr()).ok()?)).ok()?;
    let mut converted = Vec::new();
    let mut unreadable = false;
    let mut indexed = |blob: &mut Vec<u8>| {
        let found = judged.judge().and_then(|objects| objects.bytes(id));
        unreadable = found.is_none();
        *blob = found.unwrap_or_default();
        Ok(Some(()))
    };
    let options = eol::convert_to_git::Options::default();
    let changed = eol::convert_to_git(&file, digest, &mut converted, &mut indexed, options).ok()?;
    if unreadable {
        return None;
    }
    let content = if changed { &converted } else { &file };
    gix::objs::compute_hash(id.kind(), gix::objs::Kind::Blob, content).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_converted_as_the_attributes_and_the_setting_say() {
        use AttributesDigest::{Binary, TextAutoInput, TextInput};
        let state = |word: &'static str| match word {
            "" => StateRef::Unspecified,
            "+" => StateRef::Set,
            "-" => StateRef::Unset,
            value => StateRef::from_bytes(value.as_bytes()),
        };
        // `text`, `crlf` and `eol`; then without and with `core.autocrlf`.
        let cases = [
            (["", "", ""], Binary, TextAutoInput),
            (["+", "", ""], TextInput, TextInput),
            (["-", "+", "crlf"], Binary, Binary),
            (["auto", "-", "lf"], TextAutoInput, TextAutoInput),
            (["input", "", ""], TextInput, TextInput),
            (["", "+", ""], TextInput, TextInput),
            (["", "-", "lf"], Binary, Binary),
            (["", "input", ""], TextInput, TextInput),
            (["", "auto", ""], TextAutoInput, TextAutoInput),
            (["", "", "lf"], TextInput, TextInput),
            (["", "", "crlf"], TextInput, TextInput),
            // Values git does not know say nothing.
            (["other", "-", ""], Binary, Binary),
            (["other", "", "crlf"], TextInput, TextInput),
            (["other", "other", "other"], Binary, TextAutoInput),
            (["", "", "+"], Binary, TextAutoInput),
        ];
        for (words, off, on) in cases {
            let [text, crlf, eol] = words.map(state);
            assert_eq!(line_endings(text, crlf, eol, false), off, "{words:?}");
            assert_eq!(line_endings(text, crlf, eol, true), on, "{words:?}");
        }
    }
}
