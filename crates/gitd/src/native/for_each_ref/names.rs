//! Git's `ref_rev_parse_rules` and `refs_shorten_unambiguous_ref` in refs.c.
use gix::{Repository, bstr::ByteSlice, refs::TargetRef};

use super::Refs;

const RULES: &[(&str, &str)] = &[
    ("", ""),
    ("refs/", ""),
    ("refs/tags/", ""),
    ("refs/heads/", ""),
    ("refs/remotes/", ""),
    ("refs/remotes/", "/HEAD"),
];

pub(super) fn check_includes(repo: &Repository, refs: &Refs<'_>) -> Option<()> {
    let config = repo.config_snapshot();
    for section in config.plumbing().sections() {
        if super::super::config_files::includes_more_than_one(&section) {
            return None;
        }
        let header = section.header();
        if header.name() == "includeIf"
            && header
                .subsection_name()
                .is_some_and(|c| c.starts_with(b"onbranch:"))
        {
            // Git tests the resolved branch, gix tests the immediate HEAD target.
            head(repo, refs)?;
        }
    }
    Some(())
}

pub(super) fn short<'a>(
    repo: &Repository,
    refs: &Refs<'_>,
    name: &'a str,
    strict: bool,
) -> Option<&'a str> {
    for (i, &(prefix, suffix)) in RULES.iter().enumerate().skip(1).rev() {
        let Some(short) = name
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            continue;
        };
        let competing = if strict { RULES } else { &RULES[..i] };
        let mut ambiguous = false;
        for (j, &(before, after)) in competing.iter().enumerate() {
            if i == j {
                continue;
            }
            let candidate = format!("{before}{short}{after}");
            // Git maps worktree-qualified root names before looking them up.
            if j == 0 && (short.starts_with("main-worktree/") || short.starts_with("worktrees/")) {
                return None;
            }
            if refs.contains_key(&candidate) {
                ambiguous = true;
                break;
            }
            if loose_alias(repo, &candidate) {
                return None;
            }
        }
        if !ambiguous {
            return Some(short);
        }
    }
    Some(name)
}

// A loose root ref or a case-insensitive filesystem alias can resolve
// outside the exact names in the iterator. Root names can use either dir.
pub(super) fn loose_alias(repo: &Repository, name: &str) -> bool {
    let dir = if super::private_ref(name) {
        repo.git_dir()
    } else {
        repo.common_dir()
    };
    let other = (!name.starts_with("refs/") && repo.git_dir() != dir).then_some(repo.git_dir());
    std::iter::once(dir)
        .chain(other)
        .any(|base| match base.join(name).symlink_metadata() {
            Ok(m) => !m.is_dir(),
            Err(e) => !matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ),
        })
}

pub(super) fn head<'a>(repo: &Repository, refs: &'a Refs<'_>) -> Option<&'a str> {
    let reference = repo.find_reference("HEAD").ok()?;
    let TargetRef::Symbolic(target) = reference.target() else {
        return Some("");
    };
    let target = target.as_bstr().to_str().ok()?;
    let Some((name, reference)) = refs.get_key_value(target) else {
        // A missing branch is unborn. Delegate alternate filesystem spellings.
        return (!loose_alias(repo, target)).then_some("");
    };
    reference.target().try_id()?;
    Some(name)
}
