//! The shared files backend accepts only packed records that Git and gix
//! interpret alike. In particular, gix strips CRLF and can sort a file whose
//! header makes Git assume it is already sorted.

use std::{io::ErrorKind, path::Path};

use gix::bstr::ByteSlice;

pub(super) fn supported(dir: &Path) -> bool {
    match std::fs::read(dir.join("packed-refs")) {
        Ok(bytes) => valid(&bytes).is_some(),
        Err(err) => err.kind() == ErrorKind::NotFound,
    }
}

fn valid(bytes: &[u8]) -> Option<()> {
    if bytes.is_empty() {
        return Some(());
    }
    let mut lines = bytes.strip_suffix(b"\n")?.split(|&b| b == b'\n').peekable();
    if lines.peek()?.starts_with(b"#") {
        let traits = lines.next()?.strip_prefix(b"# pack-refs with: ")?;
        if traits
            .split(|&b| b == b' ')
            .any(|t| ![&b""[..], b"peeled", b"fully-peeled", b"sorted"].contains(&t))
        {
            return None;
        }
    }
    let mut previous = &b""[..];
    let mut can_peel = false;
    for line in lines {
        if let Some(id) = line.strip_prefix(b"^") {
            (can_peel && hex_id(id)).then_some(())?;
            can_peel = false;
            continue;
        }
        let (id, name) = line.split_at_checked(40)?;
        let name = name.strip_prefix(b" ")?;
        if !hex_id(id)
            || name <= previous
            || !name.starts_with(b"refs/")
            || gix::validate::reference::name(name.as_bstr()).is_err()
        {
            return None;
        }
        previous = name;
        can_peel = true;
    }
    Some(())
}

fn hex_id(id: &[u8]) -> bool {
    id.len() == 40 && id.iter().all(u8::is_ascii_hexdigit) && id.iter().any(|&b| b != b'0')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unambiguous_packed_records_pass() {
        let id = "1234567890abcdef1234567890abcdef12345678";
        let a = format!("{id} refs/heads/a\n");
        let b = format!("{id} refs/tags/b\n");
        let peel = format!("^{id}\n");
        let header = "# pack-refs with: peeled fully-peeled sorted \n";
        for (input, expected) in [
            (String::new(), true),
            (format!("{header}{a}{b}{peel}"), true),
            (format!("{a}{b}"), true),
            (format!("{header}{a}{b}{peel}").replace('\n', "\r\n"), false),
            (format!("{header}{a}{b}^{id}\r\n"), false),
            (format!("# unknown\n{a}"), false),
            (format!("{header}{a}\n{b}"), false),
            (format!("{header}{b}{a}"), false),
            (format!("{b}{a}"), false),
            (format!("{a}{a}"), false),
            (format!("{peel}{a}"), false),
            (format!("{a}{peel}{peel}"), false),
            (format!("{b}^{id} \n"), false),
            (format!("{b}^abcd\n"), false),
            (a.trim_end().to_owned(), false),
        ] {
            assert_eq!(valid(input.as_bytes()).is_some(), expected, "{input:?}");
        }
    }
}
