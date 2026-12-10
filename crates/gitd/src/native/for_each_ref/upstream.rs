//! Resolve configured tracking branches and compare commit reachability.

use std::collections::{BTreeMap, HashSet};

use gix::{ObjectId, Repository, bstr::ByteSlice};

use super::valid_name;

pub(super) fn check_remotes(repo: &Repository) -> Option<()> {
    let config = repo.config_snapshot();
    if config
        .string("transfer.credentialsInUrl")
        .is_some_and(|value| value != "allow")
    {
        return None;
    }
    for section in config.plumbing().sections() {
        let header = section.header();
        let Some(name) = header.subsection_name() else {
            continue;
        };
        let kind = header.name().to_string().to_ascii_lowercase();
        if ["branch", "remote"].contains(&kind.as_str())
            && (name.is_empty() || name.starts_with(b"/"))
        {
            return None;
        }
        if kind == "remote" {
            for fetch in section.body().values("fetch") {
                fetch_mapping(fetch.to_str().ok()?)?;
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

pub(super) fn fields(
    repo: &Repository,
    ids: &BTreeMap<&str, ObjectId>,
    name: &str,
    id: ObjectId,
) -> Option<[String; 4]> {
    let empty = || Some(Default::default());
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
            if ambiguous(repo, ids, merge, merge) {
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
    let short = shorten(repo, ids, &dest)?;
    let theirs = ids.get(dest.as_str()).copied();
    if theirs.is_none() && repo.git_dir().join(&dest).is_file() {
        return None;
    }
    if theirs.is_some_and(|other| other != id) {
        for tip in [Some(id), theirs].into_iter().flatten() {
            if ambiguous(repo, ids, &tip.to_string(), "") {
                return None;
            }
        }
    }
    let track = track(repo, id, theirs)?;
    Some([short, track, remote.to_owned(), merge.to_owned()])
}

fn ambiguous(repo: &Repository, ids: &BTreeMap<&str, ObjectId>, name: &str, dest: &str) -> bool {
    for prefix in ["", "refs/", "refs/tags/", "refs/heads/", "refs/remotes/"] {
        let candidate = format!("{prefix}{name}");
        if candidate == dest {
            continue;
        }
        if ids.contains_key(candidate.as_str()) || repo.git_dir().join(candidate).is_file() {
            return true;
        }
    }
    let head = format!("refs/remotes/{name}/HEAD");
    head != dest && ids.contains_key(head.as_str())
}

fn shorten(repo: &Repository, ids: &BTreeMap<&str, ObjectId>, dest: &str) -> Option<String> {
    // The most compact Git spelling, or leave collisions to Git.
    let short = dest
        .strip_prefix("refs/remotes/")
        .and_then(|name| name.strip_suffix("/HEAD"))
        .or_else(|| {
            ["refs/remotes/", "refs/heads/", "refs/tags/", "refs/"]
                .iter()
                .find_map(|p| dest.strip_prefix(p))
        })?;
    if ambiguous(repo, ids, short, dest) {
        return None;
    }
    Some(short.to_owned())
}

fn track(repo: &Repository, ours: ObjectId, theirs: Option<ObjectId>) -> Option<String> {
    if let Some(theirs) = theirs {
        // Git can diagnose an unreadable graph while looking up either tip.
        if repo
            .config_snapshot()
            .boolean("core.commitGraph")
            .unwrap_or(true)
            && ["objects/info/commit-graph", "objects/info/commit-graphs"]
                .iter()
                .any(|path| repo.common_dir().join(path).exists())
        {
            return None;
        }
        let ours_commit = repo.find_commit(ours).ok()?;
        let theirs_commit = repo.find_commit(theirs).ok()?;
        ours_commit.decode().ok()?;
        theirs_commit.decode().ok()?;
        if ours == theirs {
            return Some(String::new());
        }
    }
    let Some(theirs) = theirs else {
        return Some("[gone]".into());
    };
    let (ours, theirs) = (ancestors(repo, ours)?, ancestors(repo, theirs)?);
    Some(
        match (
            ours.difference(&theirs).count(),
            theirs.difference(&ours).count(),
        ) {
            (0, 0) => String::new(),
            (a, 0) => format!("[ahead {a}]"),
            (0, b) => format!("[behind {b}]"),
            (a, b) => format!("[ahead {a}, behind {b}]"),
        },
    )
}

// Bound the work of walking object history and leave large histories to Git.
fn ancestors(repo: &Repository, tip: ObjectId) -> Option<HashSet<ObjectId>> {
    let mut seen = HashSet::new();
    let mut work = vec![tip];
    while let Some(id) = work.pop() {
        if seen.insert(id) {
            if seen.len() > 4096 {
                return None;
            }
            let commit = repo.find_commit(id).ok()?;
            work.extend(commit.decode().ok()?.parents());
        }
    }
    Some(seen)
}
