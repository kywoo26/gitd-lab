//! The mailmap, read and applied as git's `mailmap.c` does it.
//!
//! Emails and names are keys without regard to ASCII case (`strcasecmp`);
//! a later line for the same key replaces what an earlier one set.

use std::collections::HashMap;

/// What one line maps to.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Info {
    name: Option<Vec<u8>>,
    email: Option<Vec<u8>>,
}

/// Everything mapped from one email.
#[derive(Debug, Default)]
struct Entry {
    /// For any name.
    simple: Info,
    /// For a name, by its key.
    by_name: HashMap<Vec<u8>, Info>,
}

#[derive(Debug, Default)]
pub(super) struct Mailmap {
    by_email: HashMap<Vec<u8>, Entry>,
}

fn key(bytes: &[u8]) -> Vec<u8> {
    bytes.to_ascii_lowercase()
}

/// git's `isspace`.
fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

impl Mailmap {
    /// Reads the lines of `text`, a mailmap file, or `None` where git
    /// reads it otherwise: a NUL (git's string ends there) or a line of
    /// 1023 bytes or more, which `fgets` reads in pieces.
    pub(super) fn parse(text: &[u8]) -> Option<Self> {
        let mut map = Self::default();
        if text.contains(&0) {
            return None;
        }
        for line in text.split_inclusive(|&b| b == b'\n') {
            if line.len() >= 1023 {
                return None;
            }
            map.read_line(line);
        }
        Some(map)
    }

    /// `read_mailmap_line`: `#` comments a line only as its first byte.
    fn read_line(&mut self, line: &[u8]) {
        if line.first() == Some(&b'#') {
            return;
        }
        let Some(new) = name_and_email(line, false) else {
            return;
        };
        let old = new.rest.and_then(|rest| name_and_email(rest, true));
        let (old_name, old_email) = old.map_or((None, None), |old| (old.name, Some(old.email)));
        self.add(new.name, new.email, old_name, old_email);
    }

    /// `add_mapping`.
    fn add(
        &mut self,
        new_name: Option<&[u8]>,
        new_email: &[u8],
        old_name: Option<&[u8]>,
        old_email: Option<&[u8]>,
    ) {
        let (old_email, new_email) = match old_email {
            Some(old_email) => (old_email, Some(new_email)),
            None => (new_email, None),
        };
        let entry = self.by_email.entry(key(old_email)).or_default();
        match old_name {
            None => {
                if let Some(name) = new_name {
                    entry.simple.name = Some(name.to_vec());
                }
                if let Some(email) = new_email {
                    entry.simple.email = Some(email.to_vec());
                }
            }
            Some(old_name) => {
                let info = Info {
                    name: new_name.map(<[u8]>::to_vec),
                    email: new_email.map(<[u8]>::to_vec),
                };
                entry.by_name.insert(key(old_name), info);
            }
        }
    }

    /// `map_user`: the email and name to show for an ident's.
    pub(super) fn map<'a>(&'a self, email: &'a [u8], name: &'a [u8]) -> (&'a [u8], &'a [u8]) {
        let Some(entry) = self.by_email.get(&key(email)) else {
            return (email, name);
        };
        let info = if entry.by_name.is_empty() {
            &entry.simple
        } else {
            entry.by_name.get(&key(name)).unwrap_or(&entry.simple)
        };
        (
            info.email.as_deref().unwrap_or(email),
            info.name.as_deref().unwrap_or(name),
        )
    }
}

/// A name and an email as a line gives them, and what follows.
struct Pair<'a> {
    name: Option<&'a [u8]>,
    email: &'a [u8],
    rest: Option<&'a [u8]>,
}

/// `parse_name_and_email`: the name before the first `<`, without the
/// space around it; the email up to the next `>`; and what follows, if
/// anything. `None` if there is no `<` with a `>` after it, or the email is
/// empty and may not be.
fn name_and_email(text: &[u8], allow_empty_email: bool) -> Option<Pair<'_>> {
    let left = text.iter().position(|&b| b == b'<')?;
    let len = text[left + 1..].iter().position(|&b| b == b'>')?;
    if len == 0 && !allow_empty_email {
        return None;
    }
    let before = &text[..left];
    let start = before.iter().position(|&b| !space(b));
    let end = before.iter().rposition(|&b| !space(b));
    let rest = &text[left + 2 + len..];
    Some(Pair {
        name: start.zip(end).map(|(start, end)| &before[start..=end]),
        email: &text[left + 1..left + 1 + len],
        rest: (!rest.is_empty()).then_some(rest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapped(text: &str, email: &str, name: &str) -> (String, String) {
        let map = Mailmap::parse(text.as_bytes()).unwrap();
        let (email, name) = map.map(email.as_bytes(), name.as_bytes());
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        (text(email), text(name))
    }

    fn same(email: &str, name: &str) -> (String, String) {
        (email.to_owned(), name.to_owned())
    }

    #[test]
    fn the_four_forms() {
        let text = "\
            Proper Name <commit@a>\n\
            <proper@b> <commit@b>\n\
            Proper B <proper@c> <commit@c>\n\
            Proper D <proper@d> Commit Name <commit@d>\n";
        assert_eq!(
            mapped(text, "commit@a", "X"),
            same("commit@a", "Proper Name")
        );
        assert_eq!(mapped(text, "commit@b", "X"), same("proper@b", "X"));
        assert_eq!(mapped(text, "commit@c", "X"), same("proper@c", "Proper B"));
        assert_eq!(
            mapped(text, "commit@d", "Commit Name"),
            same("proper@d", "Proper D")
        );
        // The name has to match; else the email's other entries apply.
        assert_eq!(mapped(text, "commit@d", "Other"), same("commit@d", "Other"));
        assert_eq!(mapped(text, "nobody@x", "X"), same("nobody@x", "X"));
    }

    #[test]
    fn keys_ignore_ascii_case_and_later_lines_win() {
        let text = "A <a@x>\nB <A@X>\nC <c@y> name <OLD@Y>\nD <d@y> NAME <old@y>\n";
        assert_eq!(mapped(text, "a@X", "n"), same("a@X", "B"));
        assert_eq!(mapped(text, "old@y", "Name"), same("d@y", "D"));
        assert_eq!(mapped(text, "Ä@x", "n"), same("Ä@x", "n"));
        let text = "Ä <ä@x>\n";
        assert_eq!(mapped(text, "Ä@x", "n"), same("Ä@x", "n"));
        assert_eq!(mapped(text, "ä@x", "n"), same("ä@x", "Ä"));
    }

    #[test]
    fn lines_are_read_as_git_reads_them() {
        let cases: &[(&str, &str, &str, (&str, &str))] = &[
            ("  Spaced  Name \t <e>\n", "e", "n", ("e", "Spaced  Name")),
            ("# A <e>\n", "e", "n", ("e", "n")),
            (" # A <e>\n", "e", "n", ("e", "# A")),
            ("A <e> # comment\n", "e", "n", ("e", "A")),
            ("A <e>\r\n", "e", "n", ("e", "A")),
            ("A < e >\n", " e ", "n", (" e ", "A")),
            ("A <>\n", "", "n", ("", "n")),
            ("A <p> <>\n", "", "n", ("p", "A")),
            ("<e>\n", "e", "n", ("e", "n")),
            ("A <e\n", "e", "n", ("e", "n")),
            ("A <p> B <c\n", "p", "n", ("p", "A")),
            ("A <p> B <c>", "c", "B", ("p", "A")),
            ("A <p> B <c> C <d>\n", "c", "B", ("p", "A")),
            ("A<p>\n", "p", "n", ("p", "A")),
        ];
        for &(text, email, name, (to_email, to_name)) in cases {
            assert_eq!(
                mapped(text, email, name),
                same(to_email, to_name),
                "{text:?}"
            );
        }
    }

    #[test]
    fn what_git_reads_otherwise_is_left_to_git() {
        assert!(Mailmap::parse(b"A <a>\0\n").is_none());
        let long = format!("{} <a>\n", "x".repeat(1020));
        assert!(Mailmap::parse(long.as_bytes()).is_none());
        let short = format!("{} <a>\n", "x".repeat(1010));
        assert!(Mailmap::parse(short.as_bytes()).is_some());
    }
}
