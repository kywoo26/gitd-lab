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

mod log;
mod rev_parse;

use std::path::Path;
use std::sync::OnceLock;

use gitd_proto::env::{self, Env};
use gitd_proto::form::{self, Form};
use gitd_proto::request::Request;

/// What the daemon says to a request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The command's whole stdout. It wrote nothing to stderr and exited
    /// with 0.
    Native(Vec<u8>),
    /// The caller runs the real git.
    Fallback,
}

pub(crate) fn answer(request: &Request) -> Answer {
    let stdout = same_environment(request)
        .then(|| form::parse(&request.argv))
        .flatten()
        .and_then(|form| {
            let repo = open(Path::new(&request.cwd))?;
            match form {
                Form::RevParseHead => rev_parse::answer(&repo),
                Form::Log(log) => log::answer(&log, &repo),
            }
        });
    stdout.map_or(Answer::Fallback, Answer::Native)
}

/// The daemon answers with its own environment, so the caller's has to be
/// the same, and one whose effect gix reproduces.
fn same_environment(request: &Request) -> bool {
    static OWN: OnceLock<Option<Env>> = OnceLock::new();
    let own = OWN.get_or_init(|| {
        let own = env::compared(std::env::vars_os());
        own.filter(|own| own.keys().all(|name| reproduced(name)))
    });
    own.is_some() && request.env == *own
}

/// Whether gix gives git's answer with the compared variable `name` set.
/// Home, locale and time zone variables only have to match. Of the `GIT_*`
/// ones, those that move the repository, add configuration gix does not
/// read (`GIT_CONFIG_PARAMETERS`), or make git trace to stderr are not here.
fn reproduced(name: &str) -> bool {
    const GIT: [&str; 14] = [
        // Configuration files, which gix finds as git does.
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        // Only for commands that write, prompt, page or lock.
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "GIT_COMMITTER_DATE",
        "GIT_EDITOR",
        "GIT_PAGER",
        "GIT_ASKPASS",
        "GIT_TERMINAL_PROMPT",
        "GIT_OPTIONAL_LOCKS",
    ];
    !name.starts_with("GIT_") || GIT.contains(&name)
}

/// The repository `cwd` is in, if it is one whose refs and objects gix reads
/// as git does: found the way git finds it, trusted (git refuses a
/// repository of another owner unless `safe.directory` says otherwise), with
/// a work tree (`safe.bareRepository` may refuse a bare one), SHA-1 objects,
/// files refs (gix cannot read reftable), and no trace2 configuration (it
/// can make git write to stdout or stderr).
fn open(cwd: &Path) -> Option<gix::Repository> {
    let repo = gix::discover(cwd).ok()?;
    let config = repo.config_snapshot();
    let files_refs = config
        .string("extensions.refStorage")
        .is_none_or(|format| format == "files");
    let traced = config.plumbing().sections_by_name("trace2").is_some();
    let supported = repo.git_dir_trust() == gix::sec::Trust::Full
        && !repo.is_bare()
        && repo.object_hash() == gix::hash::Kind::Sha1
        && files_refs
        && !traced;
    supported.then_some(repo)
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
    fn git_variables_are_reproduced_only_when_listed() {
        for name in ["HOME", "TZ", "LC_ALL", "GIT_CONFIG_GLOBAL", "GIT_PAGER"] {
            assert!(reproduced(name), "{name}");
        }
        for name in [
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
            "GIT_TRACE",
            "GIT_TRACE2",
            "GIT_REPLACE_REF_BASE",
            "GIT_NO_REPLACE_OBJECTS",
            "GIT_SHALLOW_FILE",
        ] {
            assert!(!reproduced(name), "{name}");
        }
    }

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
        let reproducible = request
            .env
            .as_ref()
            .is_some_and(|own| own.keys().all(|n| reproduced(n)));
        assert_eq!(same_environment(&request), reproducible);
    }
}
