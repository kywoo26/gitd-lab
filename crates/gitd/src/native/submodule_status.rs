//! `git submodule status` with no options. Read gitlinks in index order,
//! check the worktree mapping and checkout, then render the complete output.

mod describe;

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use gix::index::entry::{Flags, Mode};
use gix::{ObjectId, Repository};

use super::config::{Value, from_command_line, valid};
use super::revision::resolve;
use gitd_proto::form::{Form, Rev};

pub(super) fn answer(repo: &Repository, cwd: &Path) -> Option<Vec<u8>> {
    let config = repo.config_snapshot();
    if config
        .string("core.fsmonitor")
        .is_some_and(|value| value != "false")
    {
        return None;
    }
    let mut out = Vec::new();
    if metadata(&repo.index_path()).ok()?.is_none() {
        return Some(out);
    }
    let index = repo.open_index().ok()?;
    index.verify_entries().ok()?;
    if index.is_sparse() || index.link().is_some() {
        return None;
    }
    let mut links = index
        .entries()
        .iter()
        .filter(|e| e.mode == Mode::COMMIT)
        .peekable();
    if links.peek().is_none() {
        return Some(out);
    }

    let root = repo.workdir()?;
    if ["submodule.active", "core.sparseCheckout", "diff.external"]
        .into_iter()
        .any(|key| config.string(key).is_some())
        || index
            .entry_range(b".gitmodules".as_slice().into())
            .is_some_and(|range| index.entries()[range].iter().any(|e| e.stage_raw() != 0))
    {
        return None;
    }
    let modules = mappings(root)?;
    let settings = from_command_line(repo);
    let prefix: Vec<_> = cwd
        .strip_prefix(root)
        .ok()?
        .iter()
        .map(|c| safe_component(c.to_str()?))
        .collect::<Option<_>>()?;
    let mut previous = None;
    for entry in links {
        let path = std::str::from_utf8(entry.path(&index)).ok()?;
        let name = modules.get(path)?;
        if previous == Some(path) {
            continue;
        }
        previous = Some(path);
        let checkout = checkout_path(root, path)?;
        let display = display_path(path, &prefix);
        if entry.stage_raw() != 0 {
            writeln!(out, "U{} {display}", ObjectId::null(repo.object_hash())).ok()?;
            continue;
        }

        let child = if metadata(&checkout.join(".git")).ok()?.is_some() {
            Some(
                super::open(&checkout, &Form::RevParseRev(Rev::Head), &settings, None)
                    .ok()
                    .filter(|(r, _)| r.workdir() == Some(checkout.as_path()))?,
            )
        } else {
            None
        };
        let active = config
            .try_boolean(format!("submodule.{name}.active").as_str())
            .ok()?
            .unwrap_or_else(|| {
                config
                    .string(format!("submodule.{name}.url").as_str())
                    .is_some()
            });
        let Some((child, packed)) = child.filter(|_| active) else {
            writeln!(out, "-{} {display}", entry.id).ok()?;
            continue;
        };
        if entry
            .flags
            .intersects(Flags::ASSUME_VALID | Flags::SKIP_WORKTREE | Flags::INTENT_TO_ADD)
        {
            return None;
        }
        let id = resolve(&child, &Rev::Head)?;
        let state = if id == entry.id { ' ' } else { '+' };
        let label = describe::label(&child, id)?;
        packed.unchanged().then_some(())?;
        writeln!(out, "{state}{id} {display} ({label})").ok()?;
    }
    Some(out)
}

fn checkout_path(root: &Path, path: &str) -> Option<std::path::PathBuf> {
    let mut checkout = root.to_owned();
    for component in path.split('/') {
        checkout.push(safe_component(component)?);
        if metadata(&checkout).ok()?.is_some_and(|m| !m.is_dir()) {
            return None;
        }
    }
    Some(checkout)
}

fn display_path(path: &str, prefix: &[&str]) -> String {
    let common = path
        .split('/')
        .zip(prefix)
        .take_while(|(a, b)| a == *b)
        .count();
    let tail = path.split('/').skip(common).collect::<Vec<_>>().join("/");
    let mut display = "../".repeat(prefix.len() - common);
    display.push_str(&tail);
    if display.is_empty() {
        display.push_str("./");
    }
    display
}

fn metadata(path: &Path) -> std::io::Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(meta) if !meta.file_type().is_symlink() => Ok(Some(meta)),
        Ok(_) => Err(ErrorKind::InvalidData.into()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

fn safe_component(value: &str) -> Option<&str> {
    (!value.is_empty()
        && !value.starts_with(['.', '-'])
        && !value.ends_with('.')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then_some(value)
}

/// Worktree .gitmodules only. Git may read the index or HEAD when it is
/// absent and may warn about invalid names and values.
pub(super) fn mappings(root: &Path) -> Option<BTreeMap<String, String>> {
    let path = root.join(".gitmodules");
    if !metadata(&path).ok()??.is_file() {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    if raw.contains('\0') {
        return None;
    }
    let file = gix::config::File::try_from(raw.as_str()).ok()?;
    let mut names = BTreeMap::new();
    for section in file.sections() {
        let header = section.header();
        if !header.name().eq_ignore_ascii_case(b"submodule") {
            continue;
        }
        let Some(name) = header.subsection_name() else {
            continue;
        };
        let name = std::str::from_utf8(name).ok()?;
        if !name.split('/').all(|part| safe_component(part).is_some()) {
            return None;
        }
        let body = section.body();
        for key in body.value_names().map(|key| key.to_ascii_lowercase()) {
            let kind = match key.as_str() {
                "path" | "url" | "branch" => Value::Text,
                "shallow" => Value::Bool,
                "ignore" => Value::OneOf(&["none", "untracked", "dirty", "all"]),
                "update" => Value::OneOf(&["checkout", "none", "rebase", "merge"]),
                "fetchrecursesubmodules" => Value::BoolOr(&["on-demand"]),
                _ => continue,
            };
            for value in body.values(&key) {
                if !valid(kind, std::str::from_utf8(&value).ok()?)
                    || matches!(key.as_str(), "path" | "url") && value.starts_with(b"-")
                {
                    return None;
                }
                if key == "path" {
                    let path = value.to_string();
                    if names
                        .insert(name, path.clone())
                        .is_some_and(|old| old != path)
                    {
                        return None;
                    }
                }
            }
        }
    }
    let mut paths = BTreeMap::new();
    for (name, path) in names {
        if paths.insert(path, name.to_owned()).is_some() {
            return None;
        }
    }
    Some(paths)
}
