//! What a template reads of a commit beyond its id and parents, as git's
//! `pretty.c` reads it.
//!
//! git formats a commit from its buffer as a C string, re-encoded to UTF-8
//! (`repo_logmsg_reencode`), with the header parsed line by line until the
//! first empty line (`parse_commit_header`): the last `author` and
//! `committer` lines count, and the message starts after that empty line.
//! The cases where that is anything but the plain reading here are `None`:
//! the caller falls back.

/// An ident line as `split_ident_line` splits it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Ident<'a> {
    pub(super) name: &'a [u8],
    pub(super) email: &'a [u8],
    /// The digits of the timestamp as written.
    pub(super) time: &'a [u8],
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Text<'a> {
    pub(super) author: Ident<'a>,
    pub(super) committer: Ident<'a>,
    /// Everything after the empty line that ends the header.
    pub(super) message: &'a [u8],
}

/// Reads `raw`, a commit object, or `None` if git would read it otherwise:
/// a NUL (git's string ends there), an `encoding` other than UTF-8 (git
/// converts the whole buffer with the platform's iconv), an `author` or
/// `committer` line other than the first of each, no empty line after the
/// header, or an ident line `split_ident_line` does not split fully.
pub(super) fn parse(raw: &[u8]) -> Option<Text<'_>> {
    if raw.contains(&0) {
        return None;
    }
    let (mut author, mut committer, mut encoding) = (None, None, None);
    let mut rest = raw;
    loop {
        let end = rest.iter().position(|&b| b == b'\n')?;
        let (line, after) = (&rest[..end], &rest[end + 1..]);
        rest = after;
        if line.is_empty() {
            break;
        }
        if let Some(ident) = line.strip_prefix(b"author ") {
            author.replace(ident).is_none().then_some(())?;
        } else if let Some(ident) = line.strip_prefix(b"committer ") {
            committer.replace(ident).is_none().then_some(())?;
        } else if let Some(name) = line.strip_prefix(b"encoding ") {
            encoding.get_or_insert(name);
        }
    }
    encoding.is_none_or(utf8).then_some(())?;
    Some(Text {
        author: ident(author?)?,
        committer: ident(committer?)?,
        message: rest,
    })
}

/// Whether git takes the encoding `name` for UTF-8 (`same_encoding`): `utf`
/// in any case, maybe `-`, then `8`.
pub(super) fn utf8(name: &[u8]) -> bool {
    let Some(rest) = name
        .get(..3)
        .filter(|utf| utf.eq_ignore_ascii_case(b"utf"))
        .map(|_| &name[3..])
    else {
        return false;
    };
    rest.strip_prefix(b"-").unwrap_or(rest) == b"8"
}

/// Git's `skip_blank_lines` and `format_subject` trim trailing whitespace
/// from each line, preserve indentation, and stop at the next blank line.
pub(super) fn subject(out: &mut Vec<u8>, message: &[u8]) {
    let lines = message.split(|&b| b == b'\n').map(|line| {
        let end = line.iter().rposition(|&b| !space(b)).map_or(0, |i| i + 1);
        &line[..end]
    });
    for (i, line) in lines
        .skip_while(|l| l.is_empty())
        .take_while(|l| !l.is_empty())
        .enumerate()
    {
        if i > 0 {
            out.push(b' ');
        }
        out.extend_from_slice(line);
    }
}

/// git's `isspace`.
fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// `split_ident_line`: the name from the start of the line to the last
/// non-space before the first `<`, the email up to the next `>`, and the
/// digits after the last `>` and spaces. git leaves out the date if no
/// time zone follows; that is `None` here.
fn ident(line: &[u8]) -> Option<Ident<'_>> {
    let open = line.iter().position(|&b| b == b'<')?;
    let name_end = line[..open]
        .iter()
        .rposition(|&b| !space(b))
        .map_or(0, |at| at + 1);
    let email_len = line[open + 1..].iter().position(|&b| b == b'>')?;
    let last = line.iter().rposition(|&b| b == b'>')?;
    let after = &line[last + 1..];
    let date = after
        .iter()
        .position(|&b| !space(b))
        .map(|at| &after[at..])?;
    let digits = date.iter().take_while(|b| b.is_ascii_digit()).count();
    let zone = &date[digits..];
    let zone = zone.iter().position(|&b| !space(b)).map(|at| &zone[at..])?;
    let zone_digits = zone
        .get(1..)?
        .iter()
        .take_while(|b| b.is_ascii_digit())
        .count();
    let has_zone = matches!(zone[0], b'+' | b'-') && zone_digits > 0;
    (digits > 0 && has_zone).then_some(Ident {
        name: &line[..name_end],
        email: &line[open + 1..open + 1 + email_len],
        time: &date[..digits],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n\
                        parent 1111111111111111111111111111111111111111\n";

    fn commit(headers: &str, message: &str) -> Vec<u8> {
        format!("{HEAD}{headers}\n{message}").into_bytes()
    }

    const IDENTS: &str = "author A U Thor <a@example.com> 1 +0000\n\
                          committer C O Mitter <c@example.com> 22 -0100\n";

    #[test]
    fn subject_folds_the_first_nonempty_paragraph_as_bytes() {
        let mut out = b"prefix".to_vec();
        subject(&mut out, b" \t\r\n\xff  \n  next\r\n \nbody");
        assert_eq!(out, b"prefix\xff   next");
        subject(&mut out, b" \n\t\r\n");
        assert_eq!(out, b"prefix\xff   next");
    }

    #[test]
    fn idents_and_message_as_git_reads_them() {
        let raw = commit(IDENTS, "subject\n\nbody\n");
        let text = parse(&raw).unwrap();
        assert_eq!(
            text.author,
            Ident {
                name: b"A U Thor",
                email: b"a@example.com",
                time: b"1"
            }
        );
        assert_eq!(text.committer.time, b"22");
        assert_eq!(text.message, b"subject\n\nbody\n");
        for (message, expected) in [("", ""), ("x", "x"), ("\n\n", "\n\n")] {
            let raw = commit(IDENTS, message);
            assert_eq!(parse(&raw).unwrap().message, expected.as_bytes());
        }
        let signed = format!("{IDENTS}gpgsig -----BEGIN\n author x\n -----END\n");
        assert_eq!(parse(&commit(&signed, "m\n")).unwrap().message, b"m\n");
        for encoding in ["UTF-8", "utf8", "Utf-8", "uTf8"] {
            let headers = format!("{IDENTS}encoding {encoding}\n");
            assert!(parse(&commit(&headers, "m")).is_some(), "{encoding}");
        }
        // Only the first `encoding` counts.
        let twice = format!("{IDENTS}encoding UTF-8\nencoding latin1\n");
        assert!(parse(&commit(&twice, "m")).is_some());
    }

    #[test]
    fn idents_split_as_git_splits_them() {
        let cases: &[(&str, &str, &str, &str)] = &[
            ("A <a> 1 +0000", "A", "a", "1"),
            ("A  \t<a> 1 +0000", "A", "a", "1"),
            (" A <a> 1 +0000", " A", "a", "1"),
            ("<a> 1 +0000", "", "a", "1"),
            ("A <> 1 +0000", "A", "", "1"),
            ("A <a> 0001 +0000", "A", "a", "0001"),
            ("A <a>  1  +0000", "A", "a", "1"),
            ("A <a>1+0000", "A", "a", "1"),
            ("A <a <b> 1 +0000", "A", "a <b", "1"),
            ("A <a> x> 1 +0000", "A", "a", "1"),
            ("A <a> 1 -7", "A", "a", "1"),
        ];
        for &(line, name, email, time) in cases {
            let ident = ident(line.as_bytes()).unwrap();
            assert_eq!(ident.name, name.as_bytes(), "{line}");
            assert_eq!(ident.email, email.as_bytes(), "{line}");
            assert_eq!(ident.time, time.as_bytes(), "{line}");
        }
        for line in [
            "A a> 1 +0000",
            "A <a 1 +0000",
            "A <a>",
            "A <a> ",
            "A <a> x +0000",
            "A <a> 1",
            "A <a> 1 0000",
            "A <a> 1 +",
            "A <a> 1 +x",
        ] {
            assert_eq!(ident(line.as_bytes()), None, "{line}");
        }
    }

    #[test]
    fn what_git_reads_otherwise_is_left_to_git() {
        let nul = commit(IDENTS, "a\0b\n");
        assert_eq!(parse(&nul), None);
        for headers in [
            format!("{IDENTS}encoding ISO-8859-1\n"),
            format!("{IDENTS}encoding utf-16\n"),
            format!("{IDENTS}encoding utf\n"),
            format!("{IDENTS}author B <b> 2 +0000\n"),
            format!("{IDENTS}committer B <b> 2 +0000\n"),
            "author A <a> 1 +0000\n".to_owned(),
            "author A <a> 1 +0000\ncommitter C <c>\n".to_owned(),
        ] {
            assert_eq!(parse(&commit(&headers, "m\n")), None, "{headers}");
        }
        let no_empty_line = format!("{HEAD}{IDENTS}");
        assert_eq!(parse(no_empty_line.as_bytes()), None);
        let unterminated = format!("{HEAD}{}", IDENTS.trim_end());
        assert_eq!(parse(unterminated.as_bytes()), None);
    }
}
