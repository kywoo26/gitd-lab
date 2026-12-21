//! Resolve configured tracking branches and compare commit reachability.

use std::collections::HashSet;

use gix::{ObjectId, Repository, bstr::ByteSlice};

use super::super::history::History;
use super::{Refs, names::loose_alias, valid_name};

pub(in crate::native) fn check_remotes(repo: &Repository) -> Option<()> {
    let config = repo.config_snapshot();
    if config
        .string("transfer.credentialsInUrl")
        .is_some_and(|value| value != "allow")
    {
        return None;
    }
    let mut remote_commands = HashSet::new();
    for section in config.plumbing().sections() {
        let header = section.header();
        let Some(name) = header.subsection_name() else {
            continue;
        };
        let kind = header.name().to_string().to_ascii_lowercase();
        let mapping_keys: &[&str] = match kind.as_str() {
            "branch" => &["remote", "merge"],
            "remote" => &["fetch", "push"],
            _ => continue,
        };
        let body = section.body();
        // Git sees a C string ending at NUL. Git 2.44 also normalizes
        // unquoted tabs and carriage returns differently from gix.
        let uncertain = |bytes: &[u8]| bytes.iter().any(|b| matches!(b, 0 | b'\t' | b'\r'));
        if name.is_empty()
            || name.starts_with(b"/")
            || uncertain(name)
            || mapping_keys
                .iter()
                .any(|key| body.values(key).iter().any(|value| uncertain(value)))
        {
            return None;
        }
        if kind == "remote" {
            for (key, operation) in [
                ("fetch", gix::refspec::parse::Operation::Fetch),
                ("push", gix::refspec::parse::Operation::Push),
            ] {
                for spec in body.values(key) {
                    if spec == "+" {
                        return None;
                    }
                    gix::refspec::parse(spec.as_bstr(), operation).ok()?;
                }
            }
            for key in ["receivepack", "uploadpack"] {
                for _ in body.values(key) {
                    remote_commands
                        .insert((name.to_owned(), key))
                        .then_some(())?;
                }
            }
        }
    }
    Some(())
}

// A positive fetch mapping with full names, optionally with a trailing star.
fn fetch_mapping(spec: &str) -> Option<(&str, &str)> {
    let (src, dst) = spec.strip_prefix('+').unwrap_or(spec).split_once(':')?;
    let star = src.ends_with('*');
    let valid = |name: &str| {
        if let Some(prefix) = name.strip_suffix('*') {
            valid_name(&format!("{prefix}x"))
        } else {
            valid_name(name)
        }
    };
    (star == dst.ends_with('*') && valid(src) && valid(dst)).then_some((src, dst))
}

pub(super) enum Mapping {
    Unconfigured,
    // The destination ref may be gone even though the mapping is configured.
    Configured {
        remote: String,
        merge: String,
        dest: String,
    },
}

pub(super) fn mapping(repo: &Repository, refs: &Refs<'_>, name: &str) -> Option<Mapping> {
    let empty = || Some(Mapping::Unconfigured);
    let Some(branch) = name.strip_prefix("refs/heads/") else {
        return empty();
    };
    if branch == "HEAD" {
        return None;
    }
    let config = repo.config_snapshot();
    let file = config.plumbing();
    let (Some(remote), Some(merges)) = (
        file.string_by("branch", branch, "remote"),
        file.strings_by("branch", branch, "merge"),
    ) else {
        return empty();
    };
    let [merge] = merges.as_slice() else {
        return None;
    };
    let (remote, merge) = (remote.to_str().ok()?, merge.to_str().ok()?);
    if !valid_name(merge) {
        return None;
    }
    if remote.contains(['/', '\\'])
        || ["remotes", "branches"]
            .iter()
            .any(|dir| repo.common_dir().join(dir).join(remote).exists())
    {
        return None;
    }
    let fetch = file.strings_by("remote", remote, "fetch");
    let dest = match (remote, fetch.as_deref()) {
        (".", None) => {
            // Git can DWIM a local upstream. Require its complete spelling to
            // be unambiguous even if the ref has gone away.
            if ambiguous(repo, refs, merge, merge) {
                return None;
            }
            merge.to_owned()
        }
        (".", _) => return None,
        (_, None) => return empty(),
        (_, Some([spec])) => {
            let (src, dst) = fetch_mapping(spec.to_str().ok()?)?;
            if let Some(prefix) = src.strip_suffix('*') {
                let Some(suffix) = merge.strip_prefix(prefix) else {
                    return empty();
                };
                format!("{}{suffix}", dst.strip_suffix('*')?)
            } else if merge == src {
                dst.to_owned()
            } else {
                return empty();
            }
        }
        _ => return None,
    };
    if !valid_name(&dest) {
        return None;
    }
    Some(Mapping::Configured {
        remote: remote.to_owned(),
        merge: merge.to_owned(),
        dest,
    })
}

pub(super) fn tracking(
    repo: &Repository,
    refs: &Refs<'_>,
    history: &History<'_>,
    id: ObjectId,
    dest: &str,
    theirs: Option<ObjectId>,
) -> Option<String> {
    if theirs.is_none() && loose_alias(repo, dest) {
        return None;
    }
    if theirs.is_some_and(|other| other != id) {
        for tip in [Some(id), theirs].into_iter().flatten() {
            if ambiguous(repo, refs, &tip.to_string(), "") {
                return None;
            }
        }
    }
    track(history, id, theirs)
}

fn ambiguous(repo: &Repository, refs: &Refs<'_>, name: &str, dest: &str) -> bool {
    for prefix in ["", "refs/", "refs/tags/", "refs/heads/", "refs/remotes/"] {
        let candidate = format!("{prefix}{name}");
        if candidate == dest {
            continue;
        }
        if refs.contains_key(candidate.as_str()) || loose_alias(repo, &candidate) {
            return true;
        }
    }
    let head = format!("refs/remotes/{name}/HEAD");
    head != dest && (refs.contains_key(head.as_str()) || loose_alias(repo, &head))
}

fn track(history: &History<'_>, ours: ObjectId, theirs: Option<ObjectId>) -> Option<String> {
    let Some(theirs) = theirs else {
        return Some("[gone]".into());
    };
    Some(match history.counts(ours, theirs)? {
        (0, 0) => String::new(),
        (a, 0) => format!("[ahead {a}]"),
        (0, b) => format!("[behind {b}]"),
        (a, b) => format!("[ahead {a}, behind {b}]"),
    })
}
