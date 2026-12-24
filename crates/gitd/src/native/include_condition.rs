//! Whether the condition of an `includeIf` section holds for git, from the
//! values git compares (`include_condition_is_true` in `config.c`).
//!
//! gix compares others in places: the directory a linked worktree shares
//! instead of its own, the branch `HEAD` names instead of the one it leads
//! to, `HOME` and the configuration file as spelled instead of their real
//! paths. So its own matcher cannot say what git does.

use std::cell::OnceCell;
use std::path::{Path, PathBuf};

use gix::Repository;
use gix::bstr::{BStr, BString, ByteSlice as _, ByteVec as _};
use gix::config::path::interpolate::home_for_user;
use gix::glob::{wildmatch, wildmatch::Mode};

use super::revision::{self, Found};

/// What git compares the conditions of one repository with, each read when
/// a condition first asks for it. `None` inside is a value git may see
/// differently.
pub(super) struct Conditions<'repo> {
    repo: &'repo Repository,
    git_dir: OnceCell<Option<BString>>,
    home: OnceCell<Option<BString>>,
    head: OnceCell<Option<BString>>,
}

impl<'repo> Conditions<'repo> {
    pub(super) const fn new(repo: &'repo Repository) -> Self {
        Self {
            repo,
            git_dir: OnceCell::new(),
            home: OnceCell::new(),
            head: OnceCell::new(),
        }
    }

    /// Whether git includes on `condition`, written in `file`. `None` where
    /// this cannot tell, and for the kinds of condition `config` refuses.
    pub(super) fn hold(&self, condition: &BStr, file: Option<&Path>) -> Option<bool> {
        let (kind, pattern) = condition.split_once_str(":")?;
        match kind {
            b"gitdir" => self.git_dir_matches(pattern, file, Mode::empty()),
            b"gitdir/i" => self.git_dir_matches(pattern, file, Mode::IGNORE_CASE),
            b"onbranch" => self.branch_matches(pattern),
            _ => None,
        }
    }

    /// `include_by_path` for a git dir gix found by its real path. git also
    /// tries the path below the caller's `PWD`, which no request carries.
    fn git_dir_matches(&self, pattern: &[u8], file: Option<&Path>, case: Mode) -> Option<bool> {
        let own = || {
            let real = real_path(self.repo.git_dir())?;
            (real == self.repo.git_dir()).then(|| slashes(&real))?
        };
        let git_dir = self.git_dir.get_or_init(own).as_ref()?;
        let mut pattern = self.expand_home(pattern)?;
        // The directory of the file is compared as it is, not as a pattern.
        let mut literal = 0;
        if pattern.first() == Some(&b'.') && pattern.get(1).copied().is_some_and(separates) {
            let file = slashes(&real_path(file?)?)?;
            let dir = file.rfind_byte(b'/')?;
            pattern.replace_range(..1, &file[..dir]);
            literal = dir + 1;
        } else if !is_absolute(&pattern) {
            pattern.insert_str(0, "**/");
        }
        let pattern = with_trailing_stars(pattern);
        let (dir, pattern) = pattern.split_at(literal);
        let Some((start, rest)) = git_dir.split_at_checked(literal) else {
            return Some(false);
        };
        let below = start == dir || !case.is_empty() && start.eq_ignore_ascii_case(dir);
        let mode = Mode::NO_MATCH_SLASH_LITERAL | case;
        Some(below && wildmatch(pattern.into(), rest.into(), mode))
    }

    /// `include_by_branch`: an unborn branch counts, a detached `HEAD` not.
    fn branch_matches(&self, pattern: &[u8]) -> Option<bool> {
        let head = self.head.get_or_init(|| head_leads_to(self.repo));
        let Some(branch) = head.as_ref()?.strip_prefix(b"refs/heads/") else {
            return Some(false);
        };
        let pattern = with_trailing_stars(pattern.into());
        let mode = Mode::NO_MATCH_SLASH_LITERAL;
        Some(wildmatch(pattern.as_ref(), branch.into(), mode))
    }

    /// `interpolate_path` with the real home directory. git keeps the text
    /// if there is no home, and puts its own installation, which is not
    /// known here, for `%(prefix)`.
    fn expand_home(&self, pattern: &[u8]) -> Option<BString> {
        if pattern.starts_with(b"%(prefix)/") {
            return None;
        }
        let Some(rest) = pattern.strip_prefix(b"~") else {
            return Some(pattern.into());
        };
        let (user, rest) = rest.split_at(rest.find_byte(b'/').unwrap_or(rest.len()));
        let mut expanded = if !user.is_empty() {
            match user.to_str().ok().and_then(home_for_user) {
                Some(home) => gix::path::into_bstr(home).ok()?.into_owned(),
                None => return Some(pattern.into()),
            }
        } else if let Some(home) = home() {
            let real = || slashes(&real_path(&home)?);
            self.home.get_or_init(real).clone()?
        } else {
            return Some(pattern.into());
        };
        expanded.push_str(rest);
        Some(expanded)
    }
}

/// Git for Windows sets `HOME` itself if it is missing, to the directory
/// `environment` has compared with the one gix takes.
fn home() -> Option<PathBuf> {
    if cfg!(windows) {
        gix::path::env::home_dir()
    } else {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// `refs_resolve_ref_unsafe`: the last name on the way from `HEAD`, whether
/// or not it is a ref. Past git's `SYMREF_MAXDEPTH` it is no name.
fn head_leads_to(repo: &Repository) -> Option<BString> {
    let mut name = BString::from("HEAD");
    for _ in 0..5 {
        match revision::read(repo, name.as_ref())? {
            Found::Symbolic(next) => name = next,
            Found::Object(_) | Found::Nothing => return Some(name),
        }
    }
    Some(BString::default())
}

/// `add_trailing_starstar_for_dir`
fn with_trailing_stars(mut pattern: BString) -> BString {
    if pattern.last().copied().is_some_and(separates) {
        pattern.push_str("**");
    }
    pattern
}

/// `is_dir_sep`
fn separates(byte: u8) -> bool {
    byte == b'/' || cfg!(windows) && byte == b'\\'
}

/// `is_absolute_path`
fn is_absolute(path: &[u8]) -> bool {
    let drive = matches!(path, [letter, b':', ..] if letter.is_ascii_alphabetic());
    path.first().copied().is_some_and(separates) || cfg!(windows) && drive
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

fn slashes(path: &Path) -> Option<BString> {
    let path = gix::path::into_bstr(path).ok()?;
    Some(gix::path::to_unix_separators_on_windows(path).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository in a directory whose name is a pattern that does not
    /// match itself, with a file next to the git dir.
    #[test]
    fn conditions_on_the_git_dir() {
        let temp = tempfile::tempdir().unwrap();
        let root = real_path(temp.path()).unwrap().join("a[1]");
        let repo = gix::init(&root).unwrap();
        let file = root.join("file");
        std::fs::write(&file, "").unwrap();
        let conditions = Conditions::new(&repo);
        for (condition, holds) in [
            ("gitdir:./.git", Some(true)),
            ("gitdir:./", Some(true)),
            ("gitdir:./.GIT", Some(false)),
            ("gitdir/i:./.GIT", Some(true)),
            ("gitdir:./.git/", Some(false)),
            ("gitdir:./.git/longer/than/the/git/dir", Some(false)),
            ("gitdir:.git", Some(true)),
            ("gitdir:a?1]/", Some(true)),
            ("gitdir:/.git", Some(false)),
            ("gitdir:~no such user/.git", Some(false)),
            // What git puts for these, or decides by them, is not known here.
            ("gitdir:%(prefix)/", None),
            ("hasconfig:remote.*.url:x", None),
            ("onbranch", None),
        ] {
            let held = conditions.hold(condition.into(), Some(&file));
            assert_eq!(held, holds, "{condition}");
        }
        assert_eq!(conditions.hold("gitdir:./".into(), None), None);
    }

    #[test]
    fn separators_and_absolute_paths() {
        for (path, absolute) in [("/x", true), ("x/", false), ("", false), ("~/x", false)] {
            assert_eq!(is_absolute(path.as_bytes()), absolute, "{path}");
        }
        for path in ["C:/x", "c:x", r"\x"] {
            assert_eq!(is_absolute(path.as_bytes()), cfg!(windows), "{path}");
        }
        assert_eq!(with_trailing_stars("a/".into()), "a/**");
        assert_eq!(with_trailing_stars("a".into()), "a");
        assert_eq!(with_trailing_stars("".into()), "");
    }
}
