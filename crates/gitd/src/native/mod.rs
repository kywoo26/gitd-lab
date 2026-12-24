//! Answering requests in-process with gix, or handing them back.
//!
//! Every command module takes the same three steps:
//!
//! 1. arguments: the form `gitd_proto::form` parsed, the same table clients
//!    consult before they connect;
//! 2. repository: conditions under which gix reads what git would read;
//! 3. output: the whole stdout, built in memory.
//!
//! Any doubt in any step is a fallback, and it is decided before a byte goes
//! out. Command registration lives in `gitd-proto/src/form/commands.rs`.

mod commit_graph;
pub(crate) mod config;
mod config_files;
mod environment;
mod gitdir;
mod history;
mod include_condition;
mod loose_commit;
mod mailmap_files;
mod objects;
mod pack_index;
mod packed_refs;
mod quote;
mod reason;
mod revision;
mod revision_walk;
mod tree_path;

use std::path::Path;
use std::sync::OnceLock;

use gitd_proto::env::{self, Env};
use gitd_proto::form::{self, Form};
use gitd_proto::request::Request;

use crate::git;

use include_condition::Conditions;
use packed_refs::PackedRefs;
pub(crate) use reason::Reason;

/// The command's whole stdout and its exit code. It wrote nothing to
/// stderr.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) stdout: Vec<u8>,
    pub(crate) code: i32,
}

impl From<Vec<u8>> for Reply {
    fn from(stdout: Vec<u8>) -> Self {
        Self { stdout, code: 0 }
    }
}

macro_rules! declare_answers {
    (($args:ident, $repo:ident, $cwd:ident, $request:ident)
     $($module:ident $name:literal => $parse:expr;
       $variant:ident $(($value:ident: $ty:ty))? => $answer:expr;
       $(| $more:ident ($more_value:ident: $more_ty:ty) => $more_answer:expr;)*)*) => {
        $(mod $module;)*

        fn dispatch(form: &Form, $repo: &gix::Repository, $cwd: &Path, $request: &Request)
            -> Result<Reply, Reason>
        {
            match form {
                $(Form::$variant $(($value))? =>
                    $answer.map(Reply::from).ok_or(Reason::Command($name)),
                  $(Form::$more($more_value) =>
                    $more_answer.map(Reply::from).ok_or(Reason::Command($name)),)*)*
            }
        }
    };
}
gitd_proto::gitd_commands!(declare_answers);

/// The answer to a request, or why the caller has to run the real git.
/// Everything that serves or explains a request decides it here. git is
/// only looked for once a request could be answered.
pub(crate) fn answer(request: &Request, supports_native: &git::Check) -> Result<Reply, Reason> {
    same_environment(request)?;
    let call = form::parse(&request.argv).map_err(Reason::Arguments)?;
    supports_native.get_or_init(git::prepare_native).clone()?;
    let cwd = Path::new(&request.cwd);
    let form = &call.form;
    let pwd = request.env.as_ref().and_then(|env| env.get(env::PWD));
    let (repo, packed) = open(cwd, form, &call.settings, pwd.map(String::as_str))?;
    let in_work_tree = |dir| !in_git_directory(cwd, dir);
    if needs_work_tree(form) && !repo.workdir().is_some_and(in_work_tree) {
        return Err(Reason::Repository("inside-git-dir"));
    }
    let reply = dispatch(form, &repo, cwd, request)?;
    let settled = packed.unchanged().then_some(reply);
    settled.ok_or(Reason::Repository("packed-refs"))
}

/// The daemon answers with its own environment, so all variables that
/// could affect a local read must match and be ones gix can reproduce.
fn same_environment(request: &Request) -> Result<(), Reason> {
    static OWN: OnceLock<Result<Env, Reason>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        let own = env::compared(std::env::vars_os()).ok_or(Reason::Environment(Vec::new()))?;
        none(environment::not_reproducible(&own), Reason::Environment)?;
        Ok(own)
    });
    let daemon = own.as_ref().map_err(Clone::clone)?;
    let caller = request.env.as_ref();
    let caller = caller.ok_or(Reason::Environment(Vec::new()))?;
    none(environment::different(caller, daemon), Reason::Environment)
}

fn none(names: Vec<String>, reason: fn(Vec<String>) -> Reason) -> Result<(), Reason> {
    if names.is_empty() {
        Ok(())
    } else {
        Err(reason(names))
    }
}

/// The repository `cwd` is in, if it is one whose refs and objects gix reads
/// as git does: found the way git finds it, trusted (git refuses a
/// repository of another owner unless `safe.directory` says otherwise), with
/// a work tree (`safe.bareRepository` may refuse a bare one), SHA-1 objects,
/// files refs (gix cannot read reftable), no alternates (git reports a
/// missing one on stderr), configuration git accepts (`config`), read
/// from the files git reads (`config_files`). An answer from it stands only
/// if the packed refs are `unchanged` after it. `settings` are the caller's
/// `-c`, the last configuration git reads; a submodule is opened with them
/// too (`config::from_command_line`). `pwd` is the request's; git enters a
/// submodule by another name, so there it is `None`.
fn open(
    cwd: &Path,
    form: &Form,
    settings: &[String],
    pwd: Option<&str>,
) -> Result<(gix::Repository, PackedRefs), Reason> {
    let _span = gix::trace::coarse!("gitd.open");
    // Keep discovery's trust defaults and every file value for validation.
    // Only this request's repository sees the additional CLI settings.
    let search = gix::discover::upwards::Options::default();
    let repo: gix::Repository =
        gix::ThreadSafeRepository::discover_opts(cwd, search, |options, _| {
            options.cli_overrides(settings.iter().map(String::as_str))
        })
        .map_err(|_| Reason::Repository("not-opened"))?
        .into();
    let config = repo.config_snapshot();
    let files_refs = config
        .string("extensions.refStorage")
        .is_none_or(|format| format == "files");
    let alternates = repo.common_dir().join("objects/info/alternates");
    // extensions.partialClone is checked with the other extensions. Git can
    // also register a promisor remote from either of these two remote keys.
    let may_fetch = !matches!(form, Form::ConfigGet(_))
        && config
            .plumbing()
            .sections_by_name("remote")
            .is_some_and(|mut remotes| {
                remotes.any(|remote| {
                    remote.contains_value_name("promisor")
                        || remote.contains_value_name("partialclonefilter")
                })
            });
    // Each condition is only looked at once those before it hold.
    let require = |holds: bool, condition| {
        let reason = Reason::Repository(condition);
        if holds { Ok(()) } else { Err(reason) }
    };
    let trusted = repo.git_dir_trust() == gix::sec::Trust::Full;
    require(trusted, "untrusted")?;
    require(!repo.is_bare(), "bare")?;
    require(!may_fetch, "promisor-remote")?;
    let sha1 = repo.object_hash() == gix::hash::Kind::Sha1;
    require(sha1, "object-format")?;
    require(files_refs, "ref-storage")?;
    require(!alternates.exists(), "alternates")?;
    let workdir = repo.workdir().ok_or(Reason::Repository("bare"))?;
    require(found_as_git_finds_it(cwd, workdir), "discovery")?;
    let head = gitdir::supported_head(&repo).ok_or(Reason::Repository("git-dir"))?;
    let packed = PackedRefs::supported(&repo);
    let packed = packed.ok_or(Reason::Repository("packed-refs"))?;
    none(config::refused(form, config.plumbing()), Reason::Config)?;
    if !config_files::read_as_git(&repo, &Conditions::new(&repo, &head, cwd, pwd)) {
        return Err(Reason::ConfigFiles);
    }
    Ok((repo, packed))
}

/// Whether git runs the command only in a work tree (`NEED_WORK_TREE` in
/// `git.c` or the command's own work-tree check).
const fn needs_work_tree(form: &Form) -> bool {
    matches!(
        form,
        Form::Status(_) | Form::DiffNameStatus | Form::DiffNames(_) | Form::SubmoduleStatus
    )
}

/// Whether `cwd` is in a directory git takes for a repository itself
/// before it looks further up (`setup.c`, `is_git_directory`): inside
/// `.git` there is no work tree to git, and a command that needs one dies,
/// while gix finds the work tree above. A directory with a file `HEAD`
/// and with directories `objects` and `refs`, or a `commondir` that says
/// where those are, counts, which is less than git asks of one.
fn in_git_directory(cwd: &Path, workdir: &Path) -> bool {
    let repository = |dir: &Path| {
        let is = |name: &str, dir_wanted: bool| {
            let found = dir.join(name).metadata();
            found.is_ok_and(|found| found.is_dir() == dir_wanted)
        };
        is("HEAD", false) && (is("objects", true) && is("refs", true) || is("commondir", false))
    };
    let below = cwd.ancestors().take_while(|dir| *dir != workdir);
    below.into_iter().any(repository)
}

/// git stops at the first `.git` on the way up from `cwd` and dies there if
/// it cannot use it; gix passes over one it cannot use. So no directory
/// between `cwd` and the work tree gix found may have a `.git` of its own.
/// A work tree that is not among the ancestors of `cwd`, as gix may report
/// it, is not one to guess about.
fn found_as_git_finds_it(cwd: &Path, workdir: &Path) -> bool {
    for dir in cwd.ancestors() {
        if dir == workdir {
            return true;
        }
        if dir.join(".git").symlink_metadata().is_ok() {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_without_env_or_with_another_env_falls_back() {
        let own = env::compared(std::env::vars_os());
        let mut request = Request {
            cwd: String::new(),
            argv: Vec::new(),
            env: None,
        };
        assert!(same_environment(&request).is_err());
        request.env = Some(Env::from([("TZ".into(), "Nowhere/Else".into())]));
        assert!(same_environment(&request).is_err());
        request.env = own;
        let reproducible =
            (request.env.as_ref()).is_some_and(|env| environment::not_reproducible(env).is_empty());
        assert_eq!(same_environment(&request).is_ok(), reproducible);
    }
}
