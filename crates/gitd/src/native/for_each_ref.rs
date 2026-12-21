//! Format a snapshot of files refs. Resolve and validate before emitting any
//! rows, since git may warn about a bad ref before applying the patterns.

use std::{collections::BTreeMap, io::ErrorKind, path::Path};

use gitd_proto::form::{Atom, ForEachRef};
use gix::{
    ObjectId, Repository,
    bstr::ByteSlice,
    glob::{wildmatch, wildmatch::Mode},
    objs::Kind,
    odb::Header as _,
    refs::TargetRef,
};

mod names;
mod objects;
mod upstream;

pub(super) use upstream::check_remotes;

type Refs<'repo> = BTreeMap<String, gix::Reference<'repo>>;

pub(super) fn answer(form: &ForEachRef, repo: &Repository) -> Option<Vec<u8>> {
    check_repository(form, repo)?;
    let platform = repo.references().ok()?;
    let mut refs = Refs::new();
    for reference in platform.all().ok()? {
        let reference = reference.ok()?;
        let name = reference.name().as_bstr().to_str().ok()?;
        if name.starts_with("refs/replace/")
            || !valid_name(name)
            || refs.insert(name.to_owned(), reference).is_some()
        {
            return None;
        }
    }
    let direct: BTreeMap<_, _> = refs
        .keys()
        .map(|name| Some((name.as_str(), resolve(&refs, name)?)))
        .collect::<Option<_>>()?;
    let has_upstream = form.atoms.iter().copied().any(Atom::is_upstream);
    let upstream_short = form.atoms.contains(&Atom::UpstreamShort);
    let tracking = form.atoms.contains(&Atom::Track);
    let shortens = upstream_short
        || form.atoms.contains(&Atom::RefShort)
        || form.atoms.contains(&Atom::SymShort);
    if shortens || has_upstream {
        names::check_includes(repo, &refs)?;
    }
    if has_upstream {
        upstream::check_remotes(repo)?;
    }
    if form.atoms.contains(&Atom::PeeledObjectName) {
        super::commit_graph::load(repo).ok()?;
        super::pack_index::check(repo)?;
    }
    let head = if form.atoms.contains(&Atom::Head) {
        names::head(repo, &refs)?
    } else {
        ""
    };
    let strict = shortens && warn_ambiguous_refs(repo)?;
    let history = super::history::History::new(repo);
    let mut out = Vec::new();
    for (&name, &(id, peeled_hint)) in &direct {
        if !form.patterns.is_empty() && !form.patterns.iter().any(|p| matches(p, name)) {
            continue;
        }
        let mapping = if has_upstream {
            upstream::mapping(repo, &refs, name)?
        } else {
            upstream::Mapping::Unconfigured
        };
        let (mut short, mut track, mut remote_name, mut remote_ref) = ("", String::new(), "", "");
        if let upstream::Mapping::Configured {
            remote,
            merge,
            dest,
        } = &mapping
        {
            (remote_name, remote_ref) = (remote, merge);
            if upstream_short {
                short = names::short(repo, &refs, dest, strict)?;
            }
            if tracking {
                let theirs = direct.get(dest.as_str()).map(|&(id, _)| id);
                track = upstream::tracking(repo, &refs, &history, id, dest, theirs)?;
            }
        }
        for atom in &form.atoms {
            let value = match atom {
                Atom::Nul => "\0",
                Atom::Head if head == name => "*",
                Atom::Head => " ",
                Atom::RefName => name,
                Atom::RefShort => names::short(repo, &refs, name, strict)?,
                Atom::SymRef | Atom::SymShort => match refs[name].target() {
                    TargetRef::Object(_) => "",
                    TargetRef::Symbolic(target) => {
                        let target = target.as_bstr().to_str().ok()?;
                        // The iterator may supply an immediate or resolved target
                        // depending on the Git version. Delegate chained symrefs.
                        refs.get(target)?.target().try_id()?;
                        if *atom == Atom::SymShort {
                            names::short(repo, &refs, target, strict)?
                        } else {
                            target
                        }
                    }
                },
                Atom::ObjectName => &id.to_string(),
                Atom::PeeledObjectName => &objects::peeled(repo, id, peeled_hint)?,
                Atom::UpstreamShort => short,
                Atom::Track => &track,
                Atom::RemoteName => remote_name,
                Atom::RemoteRef => remote_ref,
            };
            out.extend_from_slice(value.as_bytes());
        }
        out.push(b'\n');
    }
    Some(out)
}

fn warn_ambiguous_refs(repo: &Repository) -> Option<bool> {
    Some(
        repo.config_snapshot()
            .try_boolean("core.warnAmbiguousRefs")
            .ok()?
            .unwrap_or(true),
    )
}

fn check_repository(form: &ForEachRef, repo: &Repository) -> Option<()> {
    let dir = repo.common_dir();
    if cfg!(target_os = "macos") && form.patterns.iter().any(|pattern| !pattern.is_ascii())
        || repo.is_shallow().ok()?
        || ["info/grafts", "objects/info/http-alternates"]
            .iter()
            .any(|p| dir.join(p).exists())
    {
        return None;
    }
    // gix applies precomposeUnicode even where Git ignores it.
    if !cfg!(target_os = "macos")
        && repo.config_snapshot().boolean("core.precomposeUnicode") == Some(true)
    {
        return None;
    }
    let linked = (repo.git_dir() != dir).then_some(repo.git_dir());
    for base in std::iter::once(dir).chain(linked) {
        let refs = base.join("refs");
        if refs.symlink_metadata().is_ok_and(|m| m.is_symlink()) {
            return None;
        }
        check_loose_refs(&refs, "refs", base != dir)?;
    }
    Some(())
}

fn private_ref(name: &str) -> bool {
    ["refs/bisect/", "refs/rewritten/", "refs/worktree/"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn check_kind(repo: &Repository, id: ObjectId, kind: Kind) -> Option<()> {
    (repo.objects.try_header(&id).ok()??.kind() == kind).then_some(())
}

fn matches(pattern: &str, name: &str) -> bool {
    name.strip_prefix(pattern)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || pattern.ends_with('/'))
        || wildmatch(
            pattern.as_bytes().as_bstr(),
            name.as_bytes().as_bstr(),
            Mode::NO_MATCH_SLASH_LITERAL,
        )
}

fn valid_name(name: &str) -> bool {
    (!cfg!(target_os = "macos") || name.is_ascii())
        && name.starts_with("refs/")
        && !name.ends_with('/')
        && gix::validate::reference::name(name.as_bytes().as_bstr()).is_ok()
}

// gix's iterator skips invalid names and symlinks. Git can warn or follow them.
#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Git ignores only the literal .lock suffix"
)]
fn check_loose_refs(dir: &Path, prefix: &str, linked: bool) -> Option<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if prefix == "refs" && err.kind() == ErrorKind::NotFound => return Some(()),
        Err(_) => return None,
    };
    for entry in entries {
        let entry = entry.ok()?;
        let name = entry.file_name();
        let name = name.to_str()?;
        if name.starts_with('.') || name.ends_with(".lock") {
            continue;
        }
        let name = format!("{prefix}/{name}");
        let kind = entry.file_type().ok()?;
        if !valid_name(&name) {
            return None;
        }
        if kind.is_dir() {
            check_loose_refs(&entry.path(), &name, linked)?;
        } else if kind.is_file() {
            // gix overlays every linked loose ref on the common ones. Git
            // consults the linked directory only for worktree-private refs.
            if linked && !private_ref(&name) {
                return None;
            }
            // gix accepts trailing garbage after a hex id and reads only the
            // first line of a symref. Limit loose refs to Git's own spellings.
            let raw = std::fs::read(entry.path()).ok()?;
            let raw = raw.strip_suffix(b"\n").unwrap_or(&raw);
            if let Some(target) = raw.strip_prefix(b"ref: ") {
                valid_name(target.as_bstr().to_str().ok()?).then_some(())?;
            } else {
                (raw.len() == 40 && raw.iter().all(u8::is_ascii_hexdigit)).then_some(())?;
            }
        } else {
            return None;
        }
    }
    Some(())
}

fn resolve<'a>(refs: &'a Refs<'_>, mut name: &'a str) -> Option<(ObjectId, Option<ObjectId>)> {
    // Git's SYMREF_MAXDEPTH includes the terminal direct ref.
    for _ in 0..5 {
        let reference = refs.get(name)?;
        match reference.target() {
            TargetRef::Object(id) => {
                return (!id.is_null()).then_some((id.to_owned(), reference.inner().peeled));
            }
            TargetRef::Symbolic(target) => name = target.as_bstr().to_str().ok()?,
        }
    }
    None
}
