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
mod local_ref;
mod loose_commit;
mod mailmap_files;
mod objects;
mod pack_index;
mod packed_refs;
mod quote;
mod revision;
mod revision_walk;
mod tree_path;

use std::path::Path;
use std::sync::OnceLock;

use gitd_proto::env::{self, Env};
use gitd_proto::form::{self, Call, Form};
use gitd_proto::request::Request;

use revision::head;

/// What the daemon says to a request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    Native(Reply),
    /// The caller runs the real git.
    Fallback,
}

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
    (($args:ident, $encoding:ident, $repo:ident, $cwd:ident, $request:ident)
     $($module:ident $name:literal => $parse:expr;
       $variant:ident $(($value:ident: $ty:ty))? => $answer:expr;
       $(| $more:ident ($more_value:ident: $more_ty:ty) => $more_answer:expr;)*)*) => {
        $(mod $module;)*

        fn dispatch(form: &Form, $repo: &gix::Repository, $cwd: &Path, $request: &Request)
            -> Option<Reply>
        {
            match form {
                $(Form::$variant $(($value))? => $answer.map(Reply::from),
                  $(Form::$more($more_value) => $more_answer.map(Reply::from),)*)*
            }
        }
    };
}
gitd_proto::gitd_commands!(declare_answers);

pub(crate) fn answer(request: &Request) -> Answer {
    request_form(request).map_or(Answer::Fallback, |form| answer_form(request, &form))
}

pub(crate) fn request_form(request: &Request) -> Option<Call> {
    same_environment(request)
        .then(|| form::parse(&request.argv))
        .flatten()
}

pub(crate) fn answer_form(request: &Request, call: &Call) -> Answer {
    let cwd = Path::new(&request.cwd);
    let form = &call.form;
    let reply = open(cwd, form, call.quote_path).and_then(|repo| {
        if needs_work_tree(form) && in_git_directory(cwd, repo.workdir()?) {
            return None;
        }
        dispatch(form, &repo, cwd, request)
    });
    reply.map_or(Answer::Fallback, Answer::Native)
}

/// The daemon answers with its own environment, so all variables that
/// could affect a local read must match and be ones gix can reproduce.
fn same_environment(request: &Request) -> bool {
    static OWN: OnceLock<Option<Env>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        let own = env::compared(std::env::vars_os());
        own.filter(environment::reproducible)
    });
    own.as_ref()
        .zip(request.env.as_ref())
        .is_some_and(|(daemon, caller)| environment::same_for_local_reads(caller, daemon))
}

/// The repository `cwd` is in, if it is one whose refs and objects gix reads
/// as git does: found the way git finds it, trusted (git refuses a
/// repository of another owner unless `safe.directory` says otherwise), with
/// a work tree (`safe.bareRepository` may refuse a bare one), SHA-1 objects,
/// files refs (gix cannot read reftable), no alternates (git reports a
/// missing one on stderr), configuration git accepts (`config`), read
/// from the files git reads (`config_files`).
fn open(cwd: &Path, form: &Form, quote_path: Option<bool>) -> Option<gix::Repository> {
    let _span = gix::trace::coarse!("gitd.open");
    // Keep discovery's trust defaults and every file value for validation.
    // Only this request's repository sees the additional CLI setting.
    let overrides = quote_path.map(|value| format!("core.quotePath={value}"));
    let search = gix::discover::upwards::Options::default();
    let repo: gix::Repository =
        gix::ThreadSafeRepository::discover_opts(cwd, search, |options, _| {
            options.cli_overrides(overrides)
        })
        .ok()?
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
    let supported = repo.git_dir_trust() == gix::sec::Trust::Full
        && !repo.is_bare()
        && !may_fetch
        && repo.object_hash() == gix::hash::Kind::Sha1
        && files_refs
        && !alternates.exists()
        && found_as_git_finds_it(cwd, repo.workdir()?)
        && gitdir::supported(&repo)
        && packed_refs::supported(repo.common_dir())
        && config::supported(form, config.plumbing())
        && config_files::read_as_git(&repo);
    supported.then_some(repo)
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
        assert!(!same_environment(&request));
        request.env = Some(Env::from([("TZ".into(), "Nowhere/Else".into())]));
        assert!(!same_environment(&request));
        request.env = own;
        let reproducible = request.env.as_ref().is_some_and(environment::reproducible);
        assert_eq!(same_environment(&request), reproducible);
    }
}
