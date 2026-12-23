//! The `# branch.*` lines of `status -b` (`wt-status.c`,
//! `wt_porcelain_v2_print_tracking`): where HEAD is, the branch it builds
//! on, and how far the two are apart.

use gix::bstr::{BStr, BString, ByteSlice as _};

use crate::native::objects::Objects;

/// What the lines say.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Branch {
    /// The branch without `refs/heads/`; `None` when HEAD is detached.
    pub(super) name: Option<BString>,
    pub(super) upstream: Option<Upstream>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Upstream {
    /// As git shortens it: `origin/main`.
    pub(super) name: BString,
    /// Commits only HEAD has and commits only the upstream has; `None` when
    /// the upstream ref is gone.
    pub(super) ahead_behind: Option<(usize, usize)>,
}

/// Names are bytes to git and need not be UTF-8, so they are put together
/// as bytes: formatting one as text would replace what is not.
fn joined(parts: &[&[u8]]) -> BString {
    parts.concat().into()
}

/// The branch lines for a HEAD at the commit `head`, or `None` if this is
/// a case for git:
///
/// - a remote is configured in a way git complains about or dies of: it
///   reads them all to find the upstream (`for_each_ref::check_remotes`);
/// - HEAD is detached and some branch has an upstream: git names the
///   upstream of the branch HEAD was detached from, which the reflog says;
/// - HEAD is not a branch in `refs/heads/`;
/// - the upstream is not `branch.<name>.remote` and `.merge`, once each,
///   with a remote that fetches `refs/heads/*` to `refs/remotes/<remote>/*`
///   and nothing else (or the remote `.`);
/// - the short name of the upstream is one git would find ambiguous;
/// - the distance is not plain to count (`ahead_behind`), or history is
///   not what the objects say (shallow).
pub(super) fn branch(objects: Objects<'_>, head: gix::ObjectId) -> Option<Branch> {
    let repo = objects.repo();
    crate::native::for_each_ref::check_remotes(repo)?;
    let config = repo.config_snapshot();
    let config = config.plumbing();
    let head_ref = repo.head().ok()?;
    if head_ref.is_detached() {
        let merge = |name: String| name.eq_ignore_ascii_case("merge");
        let tracking = config
            .sections_by_name("branch")
            .is_some_and(|mut all| all.any(|section| section.value_names().any(merge)));
        return (!tracking).then_some(Branch {
            name: None,
            upstream: None,
        });
    }
    // The ref at the end of the chain of symbolic refs, as for git.
    let reference = head_ref.try_into_referent()?;
    let name = reference.name().as_bstr().strip_prefix(b"refs/heads/")?;
    let name = BString::from(name);
    let values = |section: &str, subsection: &BStr, key: &str| {
        config
            .strings_by(section, Some(subsection), key)
            .unwrap_or_default()
    };
    let remote = values("branch", name.as_ref(), "remote");
    let merge = values("branch", name.as_ref(), "merge");
    let (remote, merge) = match (remote.as_slice(), merge.as_slice()) {
        ([], []) => {
            let name = Some(name);
            let upstream = None;
            return Some(Branch { name, upstream });
        }
        ([remote], [merge]) => (remote.as_bstr(), merge.as_bstr()),
        _ => return None,
    };
    let merged = merge.strip_prefix(b"refs/heads/")?.as_bstr();
    let (full, short, shadows): (BString, BString, &[&str]) = if remote == "." {
        let shadows = &["", "refs/", "refs/tags/"];
        (merge.to_owned(), merged.to_owned(), shadows)
    } else {
        let fetch = values("remote", remote, "fetch");
        let [fetch] = fetch.as_slice() else {
            return None;
        };
        let fetch = fetch.strip_prefix(b"+").unwrap_or(fetch);
        let expected = joined(&[b"refs/heads/*:refs/remotes/", remote, b"/*"]);
        let plain = fetch == expected.as_slice()
            && !values("remote", remote, "url").is_empty()
            && merged != "HEAD"
            && !merged.ends_with(b"/HEAD");
        plain.then_some(())?;
        let short = joined(&[remote, b"/", merged]);
        let shadows = &["", "refs/", "refs/tags/", "refs/heads/"];
        (joined(&[b"refs/remotes/", &short]), short, shadows)
    };
    // git shortens the name unless a ref of one of these names exists.
    for prefix in shadows {
        let shadow = joined(&[prefix.as_bytes(), &short]);
        let in_git_dir = |dir: &std::path::Path| {
            let path = gix::path::from_bstr(shadow.as_bstr()).ok()?;
            Some(dir.join(path).symlink_metadata().is_ok())
        };
        let exists = in_git_dir(repo.git_dir())?
            || in_git_dir(repo.common_dir())?
            || (!prefix.is_empty() && repo.try_find_reference(shadow.as_bstr()).ok()?.is_some());
        (!exists).then_some(())?;
    }
    let ahead_behind = match repo.try_find_reference(full.as_bstr()).ok()? {
        None => None,
        Some(upstream) => {
            (upstream.name().as_bstr() == full).then_some(())?;
            let gix::refs::TargetRef::Object(theirs) = upstream.target() else {
                return None;
            };
            Some(crate::native::history::between(
                objects,
                head,
                theirs.to_owned(),
                None,
            )?)
        }
    };
    Some(Branch {
        name: Some(name),
        upstream: Some(Upstream {
            name: short,
            ahead_behind,
        }),
    })
}
