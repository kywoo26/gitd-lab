//! `git log -n <N> --format=<template> [-z]`.
//!
//! 1. arguments: `form::Log`: the count, the template, how commits are
//!    joined.
//! 2. repository: history as git sees it is the history in the objects
//!    (no shallow file, grafts or replace refs) and no signature output.
//!    Any template needs UTF-8 output (`-c i18n.logOutputEncoding=UTF-8`,
//!    or an `i18n` encoding git takes for UTF-8, or none) and mailmap
//!    files git opens without error. `%aN`/`%aE` also need the mailmap of
//!    the work tree only (`mailmap`). A template that reads more than ids
//!    also needs commits git reads as written (`commit`) and the default
//!    decoration set (`decorations`).
//! 3. output: git's walk from HEAD (`walk`), each commit's template
//!    expanded (`expand`), each followed by, or separated by, the line
//!    ending.

mod commit;
mod decorations;
mod mailmap;
mod walk;

// `status` counts ahead and behind over the same reading of a commit.
pub(super) use walk::parse;

use std::{cell::OnceCell, collections::HashMap};

use gitd_proto::form::{Ending, Log, Part};
use gix::ObjectId;

use decorations::Decorations;
use mailmap::Mailmap;

pub(super) fn answer(log: &Log, repo: &gix::Repository) -> Option<Vec<u8>> {
    let replace_refs = repo.references().ok()?;
    let replaced = replace_refs
        .prefixed("refs/replace/")
        .ok()?
        .next()
        .is_some();
    let grafts = repo.common_dir().join("info").join("grafts");
    if replaced || repo.is_shallow().ok()? || grafts.exists() || set(repo, "log.showSignature") {
        return None;
    }
    let start = super::head(repo)?;
    let graph = super::commit_graph::load(repo).ok()?;
    let packs = OnceCell::new();
    let check_packs = || *packs.get_or_init(|| super::pack_index::check(repo));
    let readers = Readers::new(log, repo, check_packs)?;
    let max_count = usize::try_from(log.max_count).ok()?;
    let wants_parents = log.template.contains(&Part::Parents);
    let wants_text = log.template.iter().any(|part| {
        matches!(
            part,
            Part::AuthorName
                | Part::AuthorEmail
                | Part::AuthorTime
                | Part::CommitterTime
                | Part::Body
        )
    });
    let mut parents = HashMap::new();
    let mut raw = HashMap::new();
    let ids = walk::walk(start, max_count, |id| {
        let commit = if let Some((graph, commit)) = graph
            .as_ref()
            .and_then(|graph| Some((graph, graph.commit_by_id(*id)?)))
        {
            walk::Commit {
                date: commit.committer_timestamp(),
                parents: commit
                    .iter_parents()
                    .map(|pos| Some(graph.id_at(pos.ok()?).to_owned()))
                    .collect::<Option<_>>()?,
            }
        } else {
            check_packs()?;
            let mut object = repo.find_commit(*id).ok()?;
            let commit = walk::parse(&object.data)?;
            if wants_text {
                raw.insert(*id, object.take_data());
            }
            commit
        };
        if wants_parents {
            parents.insert(*id, commit.parents.clone());
        }
        Some(commit)
    })?;
    let line_ending = if log.nul { b'\0' } else { b'\n' };
    let mut out = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        if log.ending == Ending::Separator && index > 0 {
            out.push(line_ending);
        }
        let object = if wants_text && !raw.contains_key(id) {
            check_packs()?;
            Some(repo.find_commit(*id).ok()?)
        } else {
            None
        };
        let text = object
            .as_ref()
            .map(|object| object.data.as_slice())
            .or_else(|| raw.get(id).map(Vec::as_slice));
        expand(
            &mut out,
            &log.template,
            id,
            text,
            parents.get(id).map(Vec::as_slice),
            &readers,
        )?;
        if log.ending == Ending::Terminator {
            out.push(line_ending);
        }
    }
    Some(out)
}

/// Whether `key` has a value in any configuration file, with `=` or
/// without.
fn set(repo: &gix::Repository, key: &str) -> bool {
    repo.config_snapshot()
        .plumbing()
        .string_implicit(key)
        .is_some()
}

/// What the template needs beyond the commits.
#[derive(Default)]
struct Readers {
    mailmap: Option<Mailmap>,
    decorations: Option<Decorations>,
}

impl Readers {
    fn new(
        log: &Log,
        repo: &gix::Repository,
        check_packs: impl FnOnce() -> Option<()>,
    ) -> Option<Self> {
        let mut readers = Self::default();
        // git formats in UTF-8 and converts the whole output, ids too, to
        // the log output encoding.
        if !log.utf8_output && !output_in_utf8(repo)? {
            return None;
        }
        // `%aN`/`%aE` read the mailmap to map with it. `log` also reads it
        // whenever `log.mailmap` is on, as it is by default, and then only
        // a file it cannot open shows, on stderr.
        let uses = |wanted: &[Part]| log.template.iter().any(|part| wanted.contains(part));
        let mailmap_on = repo
            .config_snapshot()
            .boolean("log.mailmap")
            .unwrap_or(true);
        if uses(&[Part::AuthorName, Part::AuthorEmail]) {
            readers.mailmap = Some(read_mailmap(repo)?);
        } else if mailmap_on {
            mailmap_opens(repo)?;
        }
        if log.hash_only() {
            return Some(readers);
        }
        if uses(&[Part::Decorations]) {
            let filters = [
                "log.decorate",
                "log.excludeDecoration",
                "log.initialDecorationSet",
            ];
            if filters.iter().any(|key| set(repo, key)) {
                return None;
            }
            check_packs()?;
            readers.decorations = Some(decorations::load(repo)?);
        }
        Some(readers)
    }
}

/// Whether the output encoding git picks (`get_log_output_encoding`: the
/// last `i18n.logOutputEncoding`, else the last `i18n.commitEncoding`, else
/// UTF-8) is UTF-8 to `same_encoding`. `i18n.commitEncoding` names the
/// encoding of new commits; how a commit is written is its own `encoding`
/// header (`commit`). `None` for a key set without a value.
fn output_in_utf8(repo: &gix::Repository) -> Option<bool> {
    let config = repo.config_snapshot();
    for key in ["i18n.logOutputEncoding", "i18n.commitEncoding"] {
        if set(repo, key) {
            return Some(commit::utf8(&config.string(key)?));
        }
    }
    Some(true)
}

/// Whether git opens every mailmap file without an error: `.mailmap` (not
/// followed if a symbolic link) and `mailmap.file` (followed) each missing
/// or a regular file. `mailmap.blob` is left to git.
fn mailmap_opens(repo: &gix::Repository) -> Option<()> {
    if set(repo, "mailmap.blob") {
        return None;
    }
    let top = repo.workdir()?;
    match top.join(".mailmap").symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(meta) if meta.is_file() => {}
        _ => return None,
    }
    if set(repo, "mailmap.file") {
        let value = repo.config_snapshot().string("mailmap.file")?;
        let value = gix::path::from_bstring(value).ok()?;
        // git runs in the top of the work tree and expands `~/`.
        let path = match value.strip_prefix("~") {
            Ok(rest) => std::path::PathBuf::from(std::env::var_os("HOME")?).join(rest),
            Err(_) => top.join(value),
        };
        super::config_files::readable_or_missing(&path).then_some(())?;
    }
    Some(())
}

/// The mailmap git reads in a work tree: `.mailmap` at its top, opened
/// without following a symbolic link. `mailmap.file` and `mailmap.blob`
/// are left to git, and so is anything but a regular file.
fn read_mailmap(repo: &gix::Repository) -> Option<Mailmap> {
    if set(repo, "mailmap.file") || set(repo, "mailmap.blob") {
        return None;
    }
    let path = repo.workdir()?.join(".mailmap");
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(Mailmap::default()),
        Ok(meta) if meta.is_file() => Mailmap::parse(&std::fs::read(path).ok()?),
        _ => None,
    }
}

/// Appends commit `id` written by `template`.
fn expand(
    out: &mut Vec<u8>,
    template: &[Part],
    id: &ObjectId,
    raw: Option<&[u8]>,
    parents: Option<&[ObjectId]>,
    readers: &Readers,
) -> Option<()> {
    let text = match raw {
        Some(raw) => Some(commit::parse(raw)?),
        None => None,
    };
    for part in template {
        match part {
            Part::Literal(text) => out.extend_from_slice(text.as_bytes()),
            Part::Hash => out.extend_from_slice(id.to_string().as_bytes()),
            Part::Parents => {
                let hex: Vec<String> = parents?.iter().map(ToString::to_string).collect();
                out.extend_from_slice(hex.join(" ").as_bytes());
            }
            Part::AuthorName | Part::AuthorEmail => {
                let author = &text.as_ref()?.author;
                let (email, name) = readers.mailmap.as_ref()?.map(author.email, author.name);
                out.extend_from_slice(if *part == Part::AuthorName {
                    name
                } else {
                    email
                });
            }
            Part::AuthorTime => out.extend_from_slice(text.as_ref()?.author.time),
            Part::CommitterTime => out.extend_from_slice(text.as_ref()?.committer.time),
            Part::Decorations => readers.decorations.as_ref()?.write(out, id),
            Part::Body => out.extend_from_slice(text.as_ref()?.message),
        }
    }
    Some(())
}
