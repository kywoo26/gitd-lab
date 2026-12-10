//! `git status --porcelain=v2` and `git status -z`.
//!
//! 1. arguments: `form::Status`: the format, the branch lines, `-z`, the
//!    untracked mode.
//! 2. repository: a state in which git's lines are known (`supported`,
//!    `branch::branch`, `collect::changes`). Anything else is git's.
//! 3. output: the branch lines, a line per changed path, a line per
//!    untracked path (`v2`, `v1`).
//!
//! `git diff` compares the index with the work tree the same way, so its
//! module takes that half from here (`unstaged`, `worktree_supported`).

mod branch;
mod collect;
mod distance;
mod rules;
mod staged;
mod submodule;
mod untracked;
mod v1;
mod v2;
#[cfg(windows)]
mod windows_links;
mod worktree;

use std::path::Path;

use gitd_proto::form::{Format, Status, Untracked};
use gitd_proto::request::Request;

pub(super) fn answer(
    status: &Status,
    repo: &gix::Repository,
    request: &Request,
) -> Option<Vec<u8>> {
    let layout = v2::Layout {
        nul: status.nul,
        quote_high: repo
            .config_snapshot()
            .boolean("core.quotePath")
            .unwrap_or(true),
    };
    let cwd = Path::new(&request.cwd);
    let (head, changes) = listed(status, repo, cwd, refreshes(request)?)?;
    let mut out = Vec::new();
    if status.branch {
        let branch =
            gix::trace::coarse!("gitd.branch").into_scope(|| branch::branch(repo, head))?;
        v2::header(head, &branch, layout, &mut out);
    }
    let _span = gix::trace::coarse!("gitd.output");
    match status.format {
        Format::V1 => v1::body(&changes, &mut out),
        Format::V2 => v2::body(&changes, layout, &mut out),
    }
    Some(out)
}

/// HEAD and what `status`, asked in `cwd`, lists as changed in `repo`.
fn listed(
    status: &Status,
    repo: &gix::Repository,
    cwd: &Path,
    refresh: bool,
) -> Option<(gix::ObjectId, collect::Changes)> {
    let config = repo.config_snapshot();
    let untracked = gix::trace::coarse!("gitd.status_checks")
        .into_scope(|| supported(status, repo, &config, cwd))?;
    // git looks HEAD up in the commit graph, and says so if it cannot
    // load one.
    let (head, head_tree) = gix::trace::coarse!("gitd.head").into_scope(|| {
        super::commit_graph::load(repo).ok()?;
        let head = super::head(repo)?;
        Some((head, repo.find_commit(head).ok()?.tree_id().ok()?.detach()))
    })?;
    let copies = ["status.renames", "diff.renames"]
        .into_iter()
        .find_map(|key| config.string(key))
        .is_some_and(|value| value == "copy" || value == "copies");
    let changes = collect::changes(
        repo,
        head_tree,
        untracked,
        copies,
        refresh,
        status.format == Format::V2,
    )?;
    Some((head, changes))
}

/// What the `status` git runs inside the submodule `repo` lists, under
/// the conditions of that form asked at the top of its work tree.
fn inside(status: &Status, repo: &gix::Repository, refresh: bool) -> Option<collect::Changes> {
    Some(listed(status, repo, repo.workdir()?, refresh)?.1)
}

/// The index against the work tree for `git diff`, asked by `request`.
pub(super) fn unstaged(repo: &gix::Repository) -> Option<Vec<(gix::bstr::BString, u8)>> {
    collect::unstaged(repo)
}

/// What git keeps in its directory while one of these is under way.
const UNDER_WAY: [&str; 7] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
];
/// The values of a boolean setting the configuration rules let through.
const BOOLEAN: [&str; 9] = ["", "true", "false", "yes", "no", "on", "off", "1", "0"];

/// The untracked mode to use, or `None` under conditions that change what
/// git prints in ways this module does not follow:
///
/// - without `-z`, a directory below the top of the work tree: paths are
///   then relative to it;
/// - `status.showStash`: a line with the number of stashes;
/// - a merge, rebase, cherry-pick, revert or bisect under way: git reads
///   its state, and names the upstream of a detached HEAD from it;
/// - `diff.orderFile`, which git reads, and dies if it cannot;
/// - what `worktree_supported` lists.
fn supported(
    status: &Status,
    repo: &gix::Repository,
    config: &gix::config::Snapshot<'_>,
    cwd: &Path,
) -> Option<Untracked> {
    let at_top = repo.workdir().is_some_and(|workdir| workdir == cwd);
    let under_way = |name: &&str| repo.git_dir().join(name).symlink_metadata().is_ok();
    let refused = (!status.nul && !at_top)
        || config.string("diff.orderFile").is_some()
        || config.boolean("status.showStash").unwrap_or(false)
        || UNDER_WAY.iter().any(under_way);
    if refused || !worktree_supported(config) {
        return None;
    }
    status.untracked.or_else(|| {
        let configured = config.string("status.showUntrackedFiles");
        match configured.as_ref().map(|mode| mode.as_slice()) {
            None | Some(b"normal") => Some(Untracked::Normal),
            Some(b"no") => Some(Untracked::No),
            Some(b"all") => Some(Untracked::All),
            Some(_) => None,
        }
    })
}

/// Whether git and gix look at the same files of the work tree. Not with:
///
/// - sparse checkout: git looks at files the index says to skip;
/// - an ignore or attributes file given by a relative path, which git
///   takes from the caller's directory and gix from the daemon's;
/// - `core.fsmonitor` naming a hook, which git would run.
pub(super) fn worktree_supported(config: &gix::config::Snapshot<'_>) -> bool {
    let relative = |key: &str| {
        config.string(key).is_some_and(|path| {
            let home = path.starts_with(b"~/");
            !home && !gix::path::from_bstr(path).is_ok_and(|path| path.is_absolute())
        })
    };
    let hook = config
        .string("core.fsmonitor")
        .is_some_and(|value| !BOOLEAN.iter().any(|word| value == *word));
    let sparse = config.boolean("core.sparseCheckout").unwrap_or(false);
    !(hook || sparse || relative("core.excludesFile") || relative("core.attributesFile"))
}

/// Whether the caller's git would write the index it refreshed
/// (`builtin/commit.c`, `cmd_status`). `--no-optional-locks` sets
/// `GIT_OPTIONAL_LOCKS` to 0 whatever it was. Without it git reads the
/// variable as a boolean, true when unset, and dies of a value that is
/// none: `None` for any but the plain spellings of one.
fn refreshes(request: &Request) -> Option<bool> {
    if request.argv.iter().any(|arg| arg == "--no-optional-locks") {
        return Some(false);
    }
    let value = request.env.as_ref()?.get("GIT_OPTIONAL_LOCKS");
    match value.map(String::as_str) {
        None | Some("1" | "true" | "yes" | "on") => Some(true),
        Some("0" | "false" | "no" | "off") => Some(false),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_is_refreshed_unless_optional_locks_are_off() {
        let cases: &[(&[&str], Option<&str>, Option<bool>)] = &[
            (&["status"], None, Some(true)),
            (&["status"], Some("1"), Some(true)),
            (&["status"], Some("true"), Some(true)),
            (&["status"], Some("on"), Some(true)),
            (&["status"], Some("0"), Some(false)),
            (&["status"], Some("false"), Some(false)),
            (&["status"], Some("no"), Some(false)),
            // git reads these too, or dies of them.
            (&["status"], Some(""), None),
            (&["status"], Some("junk"), None),
            (&["status"], Some("2"), None),
            (&["status"], Some("TRUE"), None),
            // The switch replaces whatever the variable says.
            (&["--no-optional-locks", "status"], None, Some(false)),
            (&["--no-optional-locks", "status"], Some("1"), Some(false)),
            (
                &["--no-optional-locks", "status"],
                Some("junk"),
                Some(false),
            ),
        ];
        for &(argv, value, expected) in cases {
            let value = value.map(|value| ("GIT_OPTIONAL_LOCKS".to_owned(), value.to_owned()));
            let request = Request {
                cwd: String::new(),
                argv: argv.iter().map(|&arg| arg.to_owned()).collect(),
                env: Some(value.into_iter().collect()),
            };
            assert_eq!(refreshes(&request), expected, "{argv:?} {:?}", request.env);
        }
    }
}
