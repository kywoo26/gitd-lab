//! Porcelain v1 and v2 status.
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

mod attributes;
mod branch;
pub(super) mod collect;
mod content;
mod lines;
pub(super) mod rules;
pub(super) mod staged;
mod submodule;
pub(super) mod untracked;
mod v1;
mod v2;
#[cfg(windows)]
mod windows_links;
mod worktree;

use std::path::Path;

use gitd_proto::form::{Format, IgnoreSubmodules, Rev, Status, Untracked};
use gitd_proto::request::Request;

use super::objects::Objects;
use super::revision::resolve;

pub(super) fn answer(
    status: &Status,
    repo: &gix::Repository,
    request: &Request,
) -> Option<Vec<u8>> {
    super::pack_index::check(repo)?;
    let config = repo.config_snapshot();
    let cwd = Path::new(&request.cwd);
    let prefix = prefix(repo, &config, cwd)?;
    let layout = v2::Layout {
        nul: status.nul,
        quote_high: config.boolean("core.quotePath").unwrap_or(true),
        prefix: &prefix,
    };
    let objects = Objects::new(repo)?;
    let (head, changes) = listed(status, objects, refreshes(request)?)?;
    let mut out = Vec::new();
    if status.branch {
        let branch =
            gix::trace::coarse!("gitd.branch").into_scope(|| branch::branch(objects, head))?;
        v2::header(head, &branch, layout, &mut out);
    }
    let _span = gix::trace::coarse!("gitd.output");
    match status.format {
        Format::V1 => v1::body(&changes, layout.nul, layout.quote_high, &mut out),
        Format::V2 => v2::body(&changes, layout, &mut out),
    }
    Some(out)
}

/// HEAD and what `status` lists as changed in `repo`.
fn listed(
    status: &Status,
    objects: Objects<'_>,
    refresh: bool,
) -> Option<(gix::ObjectId, collect::Changes)> {
    let repo = objects.repo();
    let config = repo.config_snapshot();
    let untracked = gix::trace::coarse!("gitd.status_checks")
        .into_scope(|| supported(status, repo, &config))?;
    // git looks HEAD up in the commit graph, and says so if it cannot
    // load one.
    let (head, head_tree) = gix::trace::coarse!("gitd.head").into_scope(|| {
        super::commit_graph::load(repo).ok()?;
        let head = resolve(repo, &Rev::Head)?;
        Some((head, objects.commit(head)?.tree_id().ok()?.detach()))
    })?;
    let copies = ["status.renames", "diff.renames"]
        .into_iter()
        .find_map(|key| config.string(key))
        .is_some_and(|value| value == "copy" || value == "copies");
    let look = submodule::Look {
        // An explicit "none" resets even -uno's ignore-untracked flag.
        untracked: untracked != Untracked::No
            || status.ignore_submodules == Some(IgnoreSubmodules::None),
        ignore_dirty: status.ignore_submodules == Some(IgnoreSubmodules::Dirty),
        refresh: Some(refresh),
    };
    let changes = collect::changes(objects, head_tree, untracked, copies, look)?;
    Some((head, changes))
}

/// What the `status` git runs inside the submodule `repo` lists, under
/// the conditions of that form asked at the top of its work tree.
fn inside(status: &Status, repo: &gix::Repository, refresh: bool) -> Option<collect::Changes> {
    Some(listed(status, Objects::new(repo)?, refresh)?.1)
}

/// The index against the work tree for `git diff`, asked by `request`.
pub(super) fn unstaged(
    repo: &gix::Repository,
    request: &Request,
) -> Option<Vec<(gix::bstr::BString, u8)>> {
    collect::unstaged(repo, refreshes(request))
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

/// The directory paths are written from where they are not written from
/// the top of the work tree: `cwd` from the top, with a `/` after every
/// name, unless `status.relativePaths` is off (`wt-status.c`, `s->prefix`).
/// `None` if `cwd` is not in the work tree by its names.
fn prefix(
    repo: &gix::Repository,
    config: &gix::config::Snapshot<'_>,
    cwd: &Path,
) -> Option<Vec<u8>> {
    let below = cwd.strip_prefix(repo.workdir()?).ok()?;
    let mut prefix = Vec::new();
    if config.boolean("status.relativePaths").unwrap_or(true) {
        for name in below {
            prefix.extend_from_slice(gix::path::os_str_into_bstr(name).ok()?);
            prefix.push(b'/');
        }
    }
    Some(prefix)
}

/// The untracked mode to use, or `None` under conditions that change what
/// git prints in ways this module does not follow:
///
/// - `status.showStash`: a line with the number of stashes;
/// - a merge, rebase, cherry-pick, revert or bisect under way: git reads
///   its state, and names the upstream of a detached HEAD from it;
/// - `diff.orderFile`, which git reads, and dies if it cannot;
/// - what `worktree_supported` lists.
fn supported(
    status: &Status,
    repo: &gix::Repository,
    config: &gix::config::Snapshot<'_>,
) -> Option<Untracked> {
    let under_way = |name: &&str| repo.git_dir().join(name).symlink_metadata().is_ok();
    let refused = config.string("diff.orderFile").is_some()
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
///   takes from the caller's directory and gix from the daemon's, or by an
///   empty one, which git takes for no file and not for the default one;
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

/// Whether git reads the index without a file system monitor.
pub(super) fn unmonitored(config: &gix::config::Snapshot<'_>) -> bool {
    config.string("core.fsmonitor").is_none() || config.boolean("core.fsmonitor") == Some(false)
}

/// Whether the caller's git would write the index it refreshed
/// (`builtin/commit.c`, `cmd_status`). `--no-optional-locks` sets
/// `GIT_OPTIONAL_LOCKS` to 0 whatever it was. Without it git reads the
/// variable as a boolean, true when unset, and dies of a value that is
/// none (`parse.c`, `git_parse_maybe_bool`): the words in any case,
/// nothing for false, or a number, of which only plain digits are read
/// here. `None` for anything else.
pub(super) fn refreshes(request: &Request) -> Option<bool> {
    if request.argv.iter().any(|arg| arg == "--no-optional-locks") {
        return Some(false);
    }
    let Some(value) = request.env.as_ref()?.get("GIT_OPTIONAL_LOCKS") else {
        return Some(true);
    };
    let digits = value.strip_prefix(['-', '+']).unwrap_or(value);
    // A zero in front makes the number octal to git.
    let top = if digits.starts_with('0') { b'7' } else { b'9' };
    let number = !digits.is_empty()
        && digits.len() <= 9
        && digits.bytes().all(|d| (b'0'..=top).contains(&d));
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "" | "false" | "no" | "off" => Some(false),
        _ if number => Some(digits.bytes().any(|digit| digit != b'0')),
        _ => None,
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
            (&["status"], Some("TRUE"), Some(true)),
            (&["status"], Some("2"), Some(true)),
            (&["status"], Some("-1"), Some(true)),
            (&["status"], Some("010"), Some(true)),
            (&["status"], Some(""), Some(false)),
            (&["status"], Some("FALSE"), Some(false)),
            (&["status"], Some("No"), Some(false)),
            (&["status"], Some("OFF"), Some(false)),
            (&["status"], Some("00"), Some(false)),
            (&["status"], Some("-0"), Some(false)),
            // git dies of these, or reads them in ways not followed here.
            (&["status"], Some("junk"), None),
            (&["status"], Some(" 1"), None),
            (&["status"], Some("1k"), None),
            (&["status"], Some("0x10"), None),
            (&["status"], Some("08"), None),
            (&["status"], Some("-"), None),
            (&["status"], Some("9999999999"), None),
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
