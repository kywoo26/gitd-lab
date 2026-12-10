//! Whether looking up the `diff` attribute of a path can make git write to
//! stderr.
//!
//! With no `diff.<driver>.textconv` set the attributes cannot change what
//! `show --textconv` prints, but git reads the attribute files on the way to
//! find that out, and warns about what it cannot read: an attribute name that
//! is not valid, a pattern that is negated, a line that is too long, a
//! macro where none is allowed, a file it cannot open. The files git reads,
//! for a path in the work tree: `.gitattributes` in every directory from the
//! top down to the path's own (only the work tree's: the index is not
//! consulted), `$GIT_DIR/info/attributes`, the user's
//! (`$XDG_CONFIG_HOME/git/attributes`, or `~/.config/git/attributes`), and
//! the system's, next to the system configuration. Each must be missing or
//! a plain file whose every line is one git reads without a word.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// git ignores a file of 100 MiB and a line of 2048 bytes, with a warning.
const MAX_FILE: u64 = 1 << 20;
const MAX_LINE: usize = 2000;

/// `Some` if every attribute file git reads for `path` is as described.
pub(super) fn quiet(repo: &gix::Repository, path: &str) -> Option<()> {
    let mut dir = repo.workdir()?.to_path_buf();
    clean_file(&dir.join(".gitattributes"), true)?;
    let names: Vec<&str> = path.split('/').collect();
    for name in &names[..names.len().checked_sub(1)?] {
        dir.push(name);
        clean_file(&dir.join(".gitattributes"), false)?;
    }
    clean_file(&repo.common_dir().join("info").join("attributes"), true)?;
    clean_file(&user_file(|name| std::env::var_os(name))?, true)?;
    clean_file(
        &gix::path::env::system_config()?.with_file_name("gitattributes"),
        true,
    )
}

/// `$XDG_CONFIG_HOME/git/attributes` if the variable is not empty, else
/// `$HOME/.config/git/attributes`. Git for Windows takes the profile for a
/// missing `HOME`. `None` without either.
fn user_file(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |name: &str| var(name).filter(|value| !value.is_empty());
    if let Some(home) = set("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(home).join("git").join("attributes"));
    }
    let home = set("HOME").or_else(|| set("USERPROFILE").filter(|_| cfg!(windows)))?;
    Some(PathBuf::from(home).join(".config/git/attributes"))
}

/// A file that is not there is quiet. One that is must be a plain file, not
/// a link, and clean. `macros` is whether it may define macros: only the
/// top-level files may (`READ_ATTR_MACRO_OK`), and git complains of one
/// anywhere else.
fn clean_file(path: &Path, macros: bool) -> Option<()> {
    match path.symlink_metadata() {
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Some(())
        }
        Ok(meta) if meta.is_file() && meta.len() < MAX_FILE => {
            clean(&std::fs::read(path).ok()?, macros).then_some(())
        }
        _ => None,
    }
}

/// Whether every line is blank, a comment, or a pattern and attributes of
/// the plainest kinds. What git warns about, and what it reads in a way of
/// its own (a byte order mark, quoted or negated patterns, a carriage return
/// anywhere but at the end of a line), is not clean.
fn clean(text: &[u8], macros: bool) -> bool {
    let plain = |byte: &u8| *byte >= b' ' && *byte != 0x7f || matches!(byte, b'\t' | b'\n' | b'\r');
    if text.starts_with(b"\xef\xbb\xbf") || !text.iter().all(plain) {
        return false;
    }
    text.split(|&byte| byte == b'\n').all(|line| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        line.len() < MAX_LINE && !line.contains(&b'\r') && clean_line(line, macros)
    })
}

fn clean_line(line: &[u8], macros: bool) -> bool {
    let mut words = line
        .split(|&byte| byte == b' ' || byte == b'\t')
        .filter(|word| !word.is_empty());
    let Some(pattern) = words.next() else {
        return true;
    };
    if pattern.starts_with(b"#") {
        return true;
    }
    let pattern_ok = match pattern.strip_prefix(b"[attr]") {
        // A macro: `[attr]name`, then what it stands for.
        Some(name) if !name.is_empty() => macros && attribute_name(name),
        _ => !pattern.starts_with(b"\"") && !pattern.starts_with(b"!") && pattern != b"[attr]",
    };
    pattern_ok && words.all(attribute)
}

fn attribute_name(name: &[u8]) -> bool {
    let name_char = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._".contains(byte);
    !name.is_empty()
        && !name.starts_with(b"-")
        && !name.starts_with(b"builtin_")
        && name.iter().all(name_char)
}

/// `name`, `-name`, `!name` or `name=value`, with a name git takes.
fn attribute(word: &[u8]) -> bool {
    let (sign, rest) = match word.split_first() {
        Some((b'-' | b'!', rest)) => (true, rest),
        _ => (false, word),
    };
    let (name, value) = match rest.iter().position(|&byte| byte == b'=') {
        Some(at) => (&rest[..at], Some(&rest[at + 1..])),
        None => (rest, None),
    };
    attribute_name(name) && !(sign && value.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_attribute_files_are_clean() {
        let files = [
            "",
            "\n\n",
            "# comment\n* text=auto\n*.png binary\n*.sh text eol=lf\n",
            "*.txt -text diff=cpp\r\n*.bin -diff -merge !crlf\r\n",
            "\t  *.rs   rust  \n",
            "docs/**/*.md linguist-documentation\n[ab]*.c foo=bar baz=\n",
            "한글.txt text\n",
            "*.x text",
            "pattern-only\n",
        ];
        let macros =
            "[attr]rust text eol=lf whitespace=tab-in-indent,tabwidth=4\n*.rs rust diff=rust\n";
        assert!(clean(macros.as_bytes(), true));
        for file in files {
            assert!(clean(file.as_bytes(), false), "{file:?}");
        }
    }

    #[test]
    fn what_git_warns_about_or_reads_its_own_way_is_not() {
        let long = format!("*.x {}\n", "a".repeat(MAX_LINE));
        let files = [
            "*.txt a$b\n",
            "*.txt =a\n",
            "*.txt -\n",
            "*.txt --a\n",
            "*.txt -a=b\n",
            "*.txt builtin_x\n",
            "!*.txt text\n",
            "\"*.txt\" text\n",
            "*.txt text\r\r\n",
            "*.txt te\rxt\n",
            "\u{feff}* text\n",
            "*.txt \u{0}\n",
            "*.txt te\u{1}xt\n",
            long.as_str(),
        ];
        for file in files {
            assert!(!clean(file.as_bytes(), true), "{file:?}");
        }
        // A macro is for the top-level files.
        assert!(!clean(b"[attr]mine text\n", false));
        for macro_line in [
            "[attr]-mine text\n",
            "[attr]a$b text\n",
            "[attr]builtin_x text\n",
            "[attr] x\n",
            "[attr]\n",
        ] {
            assert!(!clean(macro_line.as_bytes(), true), "{macro_line:?}");
        }
    }

    #[test]
    fn the_user_file_is_where_git_looks() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|(_, value)| OsString::from(value))
            }
        };
        let xdg = Some(PathBuf::from("/x/git/attributes"));
        assert_eq!(
            user_file(vars(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")])),
            xdg
        );
        let home = Some(PathBuf::from("/h/.config/git/attributes"));
        assert_eq!(
            user_file(vars(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")])),
            home
        );
        assert_eq!(user_file(vars(&[("HOME", "/h")])), home);
        assert_eq!(user_file(vars(&[])), None);
        assert_eq!(user_file(vars(&[("HOME", "")])), None);
    }
}

#[cfg(test)]
mod debug_windows {
    #[test]
    fn debug_system_attributes() {
        let config = gix::path::env::system_config();
        let file = config.map(|c| c.with_file_name("gitattributes"));
        let text = file.as_ref().map(|f| {
            (
                f.symlink_metadata().map(|m| m.len()).ok(),
                std::fs::read_to_string(f).ok(),
            )
        });
        let user = super::user_file(|n| std::env::var_os(n));
        let user_state = user
            .as_ref()
            .map(|f| f.symlink_metadata().map(|m| m.len()).ok());
        assert_eq!(
            format!("DEBUG {config:?} {file:?} {text:?} user={user:?} {user_state:?}"),
            ""
        );
    }
}
