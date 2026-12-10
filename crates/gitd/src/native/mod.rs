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
//! out. To add a command: a form in `gitd_proto::form`, a module here, and an
//! arm in `answer`.

mod cat_file;
mod commit_graph;
pub(crate) mod config;
mod config_files;
mod config_get;
mod diff;
mod environment;
mod for_each_ref;
mod gitdir;
mod log;
mod ls_files;
mod mailmap_files;
mod pack_index;
mod packed_refs;
mod quote;
mod rev_parse;
mod show;
mod status;
mod submodule_status;
mod tree_path;

use std::path::Path;
use std::sync::OnceLock;

use gitd_proto::env::{self, Env};
use gitd_proto::form::{self, Form};
use gitd_proto::request::Request;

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

pub(crate) fn answer(request: &Request) -> Answer {
    let reply = same_environment(request)
        .then(|| form::parse(&request.argv))
        .flatten()
        .and_then(|form| {
            let cwd = Path::new(&request.cwd);
            let repo = open(cwd, &form)?;
            if needs_work_tree(&form) && in_git_directory(cwd, repo.workdir()?) {
                return None;
            }
            // Commands that print and exit with 0 give their stdout.
            let stdout = match form {
                Form::RevParseHead => rev_parse::answer(&repo),
                Form::ForEachRef(form) => for_each_ref::answer(&form, &repo),
                Form::Log(log) => log::answer(&log, &repo),
                Form::CatFileSize(target) => cat_file::answer(&target, &repo),
                Form::LsFilesStage(files) => ls_files::answer(&files, &repo, cwd),
                Form::Show(target) => show::answer(&target, &repo, cwd),
                Form::Status(status) => {
                    pack_index::check(&repo)?;
                    status::answer(&status, &repo, request)
                }
                Form::DiffNameStatus => diff::answer(&repo, request),
                Form::SubmoduleStatus => submodule_status::answer(&repo, Path::new(&request.cwd)),
                Form::ConfigGet(key) => return config_get::answer(&key, &repo),
            };
            stdout.map(|stdout| Reply { stdout, code: 0 })
        });
    reply.map_or(Answer::Fallback, Answer::Native)
}

/// The daemon answers with its own environment, so the caller's has to be
/// the same, and one under which gix reads what git reads.
fn same_environment(request: &Request) -> bool {
    static OWN: OnceLock<Option<Env>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        let own = env::compared(std::env::vars_os());
        own.filter(environment::reproducible)
    });
    own.is_some() && request.env == *own
}

/// The repository `cwd` is in, if it is one whose refs and objects gix reads
/// as git does: found the way git finds it, trusted (git refuses a
/// repository of another owner unless `safe.directory` says otherwise), with
/// a work tree (`safe.bareRepository` may refuse a bare one), SHA-1 objects,
/// files refs (gix cannot read reftable), no alternates (git reports a
/// missing one on stderr), configuration git accepts (`config`), read
/// from the files git reads (`config_files`).
fn open(cwd: &Path, form: &Form) -> Option<gix::Repository> {
    let _span = gix::trace::coarse!("gitd.open");
    let repo = gix::discover(cwd).ok()?;
    let config = repo.config_snapshot();
    let files_refs = config
        .string("extensions.refStorage")
        .is_none_or(|format| format == "files");
    let alternates = repo.common_dir().join("objects/info/alternates");
    let supported = repo.git_dir_trust() == gix::sec::Trust::Full
        && !repo.is_bare()
        && repo.object_hash() == gix::hash::Kind::Sha1
        && files_refs
        && !alternates.exists()
        && found_as_git_finds_it(cwd, repo.workdir()?)
        && gitdir::supported(&repo)
        && packed_refs::supported(repo.common_dir())
        && config::supported(form, config.plumbing())
        && config_files::read_as_git(&repo);
    if !supported {
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr().lock(),"diag open {:?} workdir {:?} gitdir={} config={} cfgfiles={} packed={}",cwd,repo.workdir(),gitdir::supported(&repo),config::supported(form,config.plumbing()),config_files::read_as_git(&repo),packed_refs::supported(repo.common_dir()));
    }
    supported.then_some(repo)
}

/// Whether git runs the command only in a work tree (`NEED_WORK_TREE` in
/// `git.c`, or the command's own `setup_work_tree`).
const fn needs_work_tree(form: &Form) -> bool {
    matches!(form, Form::Status(_) | Form::DiffNameStatus)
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

/// The object id `HEAD` names, resolved as git resolves the revision
/// `HEAD`: symbolic refs followed, a tag not peeled, the object not read.
/// `None` if HEAD is unborn, or if git would warn that `HEAD` is ambiguous
/// because one of the other names it tries for `HEAD` exists.
fn head(repo: &gix::Repository) -> Option<gix::ObjectId> {
    const ALSO_HEAD: [&str; 5] = [
        "refs/HEAD",
        "refs/tags/HEAD",
        "refs/heads/HEAD",
        "refs/remotes/HEAD",
        "refs/remotes/HEAD/HEAD",
    ];
    for name in ALSO_HEAD {
        if repo.try_find_reference(name).ok()?.is_some() {
            return None;
        }
    }
    let mut head = repo.find_reference("HEAD").ok()?;
    head.follow_to_object().ok().map(gix::Id::detach)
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
