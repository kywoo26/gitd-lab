//! Whether git includes the file of an `includeIf` section, for the
//! conditions this can tell for certain (`include_condition_is_true` in
//! `config.c`).
//!
//! gix compares others in places: the directory a linked worktree shares
//! instead of its own, the branch `HEAD` names instead of the one it leads
//! to, `HOME` as spelled instead of its real path. So its own matcher cannot
//! say what git does.
//!
//! Told are `gitdir:` and `gitdir/i:` with an absolute path, a path below
//! `~/` or a name to find anywhere, and `onbranch:`. Not told, whatever the
//! value they are compared with:
//!
//! - a pattern with `[` or `\`, or a `HOME` with one, which gix may match in
//!   another way;
//! - `./`, `~user/` and `%(prefix)/`;
//! - `gitdir:` where gix has the git dir by a name that is not its real
//!   path, or git has another name for it (see `git_dir`);
//! - `onbranch:` on a branch that is itself a symbolic ref. Without a branch
//!   no pattern is looked at: git includes nothing.

use std::cell::OnceCell;
use std::io::{ErrorKind::NotADirectory, ErrorKind::NotFound, Result};
use std::path::{Path, PathBuf};

use gix::Repository;
use gix::bstr::{BStr, BString, ByteSlice as _, ByteVec as _};
use gix::glob::{wildmatch, wildmatch::Mode};

use super::revision::direct_branch;

/// What git compares the conditions of one repository with, each found when
/// a condition first asks for it. `None` inside is a value git may see
/// differently.
pub(super) struct Conditions<'a> {
    repo: &'a Repository,
    /// The text of `HEAD`.
    head: &'a str,
    /// The caller's directory, and its `PWD` if the request has one.
    cwd: &'a Path,
    pwd: Option<&'a str>,
    git_dir: OnceCell<Option<BString>>,
    home: OnceCell<Option<BString>>,
    branch: OnceCell<Option<&'a str>>,
}

impl<'a> Conditions<'a> {
    pub(super) const fn new(
        repo: &'a Repository,
        head: &'a str,
        cwd: &'a Path,
        pwd: Option<&'a str>,
    ) -> Self {
        Self {
            repo,
            head,
            cwd,
            pwd,
            git_dir: OnceCell::new(),
            home: OnceCell::new(),
            branch: OnceCell::new(),
        }
    }

    /// Whether git includes on `condition`, or `None` for one it may decide
    /// in another way than this.
    pub(super) fn hold(&self, condition: &BStr) -> Option<bool> {
        let (kind, pattern) = condition.split_once_str(":")?;
        match kind {
            b"gitdir" => matches(self.on_path(pattern)?, self.git_dir()?, Mode::empty()),
            b"gitdir/i" => matches(self.on_path(pattern)?, self.git_dir()?, Mode::IGNORE_CASE),
            // git asks for a branch, born or not.
            b"onbranch" if !self.head.starts_with("ref: ") => Some(false),
            b"onbranch" => matches(pattern.into(), self.branch()?.into(), Mode::empty()),
            _ => None,
        }
    }

    /// The git dir, if gix found it by its real path and git has no other
    /// name to try. To git it is `.git` in the top of the work tree and `.`
    /// in itself, and it also tries the absolute path it makes of that
    /// (`strbuf_add_absolute_path`): from `PWD`, seen from that top, if it
    /// leads or may lead there, and `…/.git/.` in the git dir.
    fn git_dir(&self) -> Option<&BStr> {
        let own = || {
            let git_dir = self.repo.git_dir();
            let named = |pwd| Some(self.repo.workdir()?.join(pwd).join(".git"));
            let elsewhere = |path: PathBuf| match identity(&path) {
                Ok(found) => identity(git_dir).is_ok_and(|own| own != found),
                Err(error) => matches!(error.kind(), NotFound | NotADirectory),
            };
            let one_name = real_path(git_dir)? == git_dir && self.cwd != git_dir;
            let one_name = one_name && self.pwd.and_then(named).is_none_or(elsewhere);
            one_name.then(|| slashes(git_dir))?
        };
        Some(self.git_dir.get_or_init(own).as_ref()?.as_ref())
    }

    /// The branch `HEAD` names, if that is not a symbolic ref itself.
    fn branch(&self) -> Option<&'a str> {
        let direct = || direct_branch(self.repo, self.head);
        *self.branch.get_or_init(direct)
    }

    /// `prepare_include_condition_pattern` without the paths relative to
    /// the file, to another user's home or to git's installation.
    fn on_path(&self, pattern: &[u8]) -> Option<BString> {
        if let Some(rest) = pattern.strip_prefix(b"~/") {
            let mut path = self.home()?.to_owned();
            path.push_byte(b'/');
            path.push_str(rest);
            return Some(path);
        }
        let starts = |start: &&[u8]| pattern.starts_with(start);
        if [&b"~"[..], b"./", b"%(prefix)/"].iter().any(starts) {
            return None;
        }
        let drive = matches!(pattern, [letter, b':', ..] if letter.is_ascii_alphabetic());
        let absolute = pattern.starts_with(b"/") || cfg!(windows) && drive;
        let anywhere = if absolute { &b""[..] } else { b"**/" };
        Some([anywhere, pattern].concat().into())
    }

    /// The real path of the home directory, which `environment` has made
    /// sure is the same for git and gix.
    fn home(&self) -> Option<&BStr> {
        let real = || {
            let home = gix::path::env::home_dir()?;
            // What a real path starts with is one, so there is no need to ask.
            let spelled = slashes(&home)?;
            let below = self.git_dir()?.strip_prefix(spelled.as_slice());
            if below.is_some_and(|rest| rest.starts_with(b"/")) {
                return Some(spelled);
            }
            slashes(&real_path(&home)?)
        };
        Some(self.home.get_or_init(real).as_ref()?.as_ref())
    }
}

/// git's `wildmatch`. gix takes brackets and backslashes in another way when
/// it ignores case.
fn matches(mut pattern: BString, text: &BStr, case: Mode) -> Option<bool> {
    if pattern.find_byteset(br"[\").is_some() {
        return None;
    }
    if pattern.ends_with(b"/") {
        pattern.push_str("**");
    }
    let mode = Mode::NO_MATCH_SLASH_LITERAL | case;
    Some(wildmatch(pattern.as_ref(), text, mode))
}

/// `path` with its links and short names resolved, without the `\\?\` that
/// Windows puts before it.
fn real_path(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    if cfg!(windows) {
        let real = real.to_str()?;
        return Some(real.strip_prefix(r"\\?\").unwrap_or(real).into());
    }
    Some(real)
}

/// What git tells directories apart by: one may have several real paths.
#[cfg(unix)]
fn identity(path: &Path) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).map(|meta| (meta.dev(), meta.ino()))
}

/// No client sends a `PWD` here.
#[cfg(not(unix))]
fn identity(path: &Path) -> Result<PathBuf> {
    std::fs::canonicalize(path)
}

fn slashes(path: &Path) -> Option<BString> {
    let path = gix::path::into_bstr(path).ok()?;
    Some(gix::path::to_unix_separators_on_windows(path).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_certain_conditions_are_told() {
        let temp = tempfile::tempdir().unwrap();
        let root = real_path(temp.path()).unwrap().join("dir");
        let repo = gix::init(&root).unwrap();
        let unborn = Conditions::new(&repo, "ref: refs/heads/a/b", &root, None);
        let absolute = format!("gitdir:{}/", slashes(&root).unwrap());
        for (condition, holds) in [
            (&*absolute, Some(true)),
            ("gitdir:.git", Some(true)),
            ("gitdir:", Some(true)),
            ("gitdir:d*/.git", Some(true)),
            ("gitdir:DIR/", Some(false)),
            ("gitdir/i:DIR/", Some(true)),
            ("gitdir:/.git", Some(false)),
            ("gitdir:/*/.git", Some(false)),
            ("onbranch:a/", Some(true)),
            ("onbranch:*", Some(false)),
            ("onbranch:a/b", Some(true)),
            // gix may take the pattern in another way.
            ("gitdir:[d]ir/", None),
            (r"gitdir:d\ir/", None),
            ("onbranch:a/[b]", None),
            // Paths that depend on more than the repository and `HOME`.
            ("gitdir:./.git", None),
            ("gitdir:~", None),
            ("gitdir:~root/", None),
            ("gitdir:%(prefix)/", None),
            ("hasconfig:remote.*.url:x", None),
            ("onbranch", None),
        ] {
            assert_eq!(unborn.hold(condition.into()), holds, "{condition}");
        }
        let detached = Conditions::new(&repo, "0123456789", &root, None);
        assert_eq!(detached.hold("onbranch:**".into()), Some(false));
        for (cwd, pwd) in [(&*root, Some("../dir")), (repo.git_dir(), None)] {
            let named = Conditions::new(&repo, "ref: refs/heads/a/b", cwd, pwd);
            assert_eq!(named.hold("gitdir:.git".into()), None);
            assert_eq!(named.hold("onbranch:a/b".into()), Some(true));
        }
    }
}
