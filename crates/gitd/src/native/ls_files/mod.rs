//! Stage and untracked listings from the worktree root.
//!
//! 1. arguments: `form::LsFiles`, literal paths from the top of the work
//!    tree, or the untracked listing in `others`.
//! 2. repository: the call runs at the top of the work tree (elsewhere git
//!    prints names relative to the directory), and the index is one git reads
//!    as a plain list (`index`: verified, with extensions that change
//!    nothing, not split or sparse), in order, with entries of the modes a
//!    work tree has. The legacy newline form leaves unmerged entries to git.
//! 3. output: per entry in the index, in its order, `<mode> <id> <stage>`, a
//!    tab, and the raw path with NUL or a quoted path with a newline.

mod cache_tree;
mod ewah;
mod extensions;
pub(super) mod index;
mod others;
pub(super) use others::answer as others;
mod untracked;

use std::path::Path;

use gitd_proto::form::LsFiles;

pub(super) fn answer(files: &LsFiles, repo: &gix::Repository, cwd: &Path) -> Option<Vec<u8>> {
    if repo.workdir()? != cwd {
        return None;
    }
    let config = repo.config_snapshot();
    // Reading the index consults the file system monitor.
    if config.string("core.fsmonitor").is_some() {
        return None;
    }
    let quote_high_bytes = match config.string("core.quotePath") {
        None => true,
        Some(_) => config.boolean("core.quotePath")?,
    };
    let index = index::read(repo)?;
    let mut previous: Option<(&[u8], u32)> = None;
    let mut out = Vec::new();
    for entry in index.entries() {
        let path: &[u8] = entry.path(&index).as_ref();
        let stage = entry.stage_raw();
        if previous.is_some_and(|before| before >= (path, stage)) {
            return None;
        }
        previous = Some((path, stage));
        let mode = entry.mode.bits();
        if ![0o100_644, 0o100_755, 0o120_000, 0o160_000].contains(&mode) {
            return None;
        }
        let below = |p: &str| p.len() > path.len() && inside(p.as_bytes(), path);
        if mode == 0o160_000 && files.paths.iter().any(|p| below(p)) {
            // git refuses a path inside a submodule.
            return None;
        }
        if !files.paths.iter().any(|p| inside(path, p.as_bytes())) {
            continue;
        }
        if stage != 0 && !files.nul {
            return None;
        }
        out.extend_from_slice(format!("{mode:06o} {} {stage}\t", entry.id).as_bytes());
        if files.nul {
            out.extend_from_slice(path);
            out.push(0);
        } else {
            quote_c_style(path, quote_high_bytes, &mut out);
            out.push(b'\n');
        }
    }
    Some(out)
}

/// Whether `name` is `dir` or a path below it.
fn inside(name: &[u8], dir: &[u8]) -> bool {
    name.strip_prefix(dir)
        .is_some_and(|rest| rest.is_empty() || rest[0] == b'/')
}

/// git's `quote_c_style`: a name with a control character, a double quote, a
/// backslash or, if `quote_high_bytes` (`core.quotePath`), a byte above 127,
/// is put in double quotes with those bytes escaped.
fn quote_c_style(name: &[u8], quote_high_bytes: bool, out: &mut Vec<u8>) {
    let escape = |byte: u8| -> Option<Vec<u8>> {
        let named = match byte {
            7 => b'a',
            8 => b'b',
            9 => b't',
            10 => b'n',
            11 => b'v',
            12 => b'f',
            13 => b'r',
            b'"' => b'"',
            b'\\' => b'\\',
            0..=31 | 127 => return Some(octal(byte)),
            128..=255 if quote_high_bytes => return Some(octal(byte)),
            _ => return None,
        };
        Some(vec![b'\\', named])
    };
    if name.iter().all(|&byte| escape(byte).is_none()) {
        out.extend_from_slice(name);
        return;
    }
    out.push(b'"');
    for &byte in name {
        match escape(byte) {
            Some(escaped) => out.extend_from_slice(&escaped),
            None => out.push(byte),
        }
    }
    out.push(b'"');
}

fn octal(byte: u8) -> Vec<u8> {
    format!("\\{byte:03o}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(name: &[u8], high: bool) -> Vec<u8> {
        let mut out = Vec::new();
        quote_c_style(name, high, &mut out);
        out
    }

    #[test]
    fn names_are_quoted_as_git_quotes_them() {
        let cases: &[(&[u8], bool, &[u8])] = &[
            (b"plain name-1.txt", true, b"plain name-1.txt"),
            ("한".as_bytes(), true, br#""\355\225\234""#),
            ("한".as_bytes(), false, "한".as_bytes()),
            (b"a\"b\\c", false, br#""a\"b\\c""#),
            (b"\x07\x08\t\n\x0b\x0c\r", false, br#""\a\b\t\n\v\f\r""#),
            (b"\x01\x1f\x7f", false, br#""\001\037\177""#),
            (b"a\x80", false, b"a\x80"),
            (b"a\x80\n", false, b"\"a\x80\\n\""),
        ];
        for &(name, high, expected) in cases {
            assert_eq!(quoted(name, high), expected, "{name:?} {high}");
        }
    }

    #[test]
    fn a_path_is_inside_itself_and_what_is_below_it() {
        assert!(inside(b"a", b"a"));
        assert!(inside(b"a/b", b"a"));
        assert!(!inside(b"ab", b"a"));
        assert!(!inside(b"a", b"a/b"));
        assert!(!inside(b"a.txt", b"a"));
    }
}
