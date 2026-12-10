//! Paths as git prints them on a line (`quote.c`, `quote_c_style`).

/// Appends `path` to `out`. A path with a control character, a double
/// quote or a backslash is put in double quotes with those bytes escaped;
/// so is one with a byte above 0x7f when `quote_high` (`core.quotePath`,
/// on by default). Any other path is appended as it is.
pub(super) fn c_style(path: &[u8], quote_high: bool, out: &mut Vec<u8>) {
    let must_quote = |byte: u8| {
        byte < 0x20 || byte == 0x7f || byte == b'"' || byte == b'\\' || (quote_high && byte >= 0x80)
    };
    if !path.iter().copied().any(must_quote) {
        out.extend_from_slice(path);
        return;
    }
    out.push(b'"');
    for &byte in path {
        if !must_quote(byte) {
            out.push(byte);
            continue;
        }
        out.push(b'\\');
        match letter(byte) {
            Some(letter) => out.push(letter),
            None => out.extend([byte >> 6, (byte >> 3) & 7, byte & 7].map(|digit| b'0' + digit)),
        }
    }
    out.push(b'"');
}

/// What git writes after the backslash for `byte`, where that is not its
/// value in octal.
fn letter(byte: u8) -> Option<u8> {
    match byte {
        0x07 => Some(b'a'),
        0x08 => Some(b'b'),
        b'\t' => Some(b't'),
        b'\n' => Some(b'n'),
        0x0b => Some(b'v'),
        0x0c => Some(b'f'),
        b'\r' => Some(b'r'),
        b'"' | b'\\' => Some(byte),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quoted(path: &[u8], quote_high: bool) -> Vec<u8> {
        let mut out = Vec::new();
        c_style(path, quote_high, &mut out);
        out
    }

    #[test]
    fn paths_are_quoted_as_git_quotes_them() {
        let cases: &[(&[u8], &[u8], &[u8])] = &[
            (b"plain.txt", b"plain.txt", b"plain.txt"),
            (b"with space", b"with space", b"with space"),
            (b"a'b*c?[d]", b"a'b*c?[d]", b"a'b*c?[d]"),
            (b"q\"uote", b"\"q\\\"uote\"", b"\"q\\\"uote\""),
            (b"back\\slash", b"\"back\\\\slash\"", b"\"back\\\\slash\""),
            (b"tab\there", b"\"tab\\there\"", b"\"tab\\there\""),
            (b"nl\nx", b"\"nl\\nx\"", b"\"nl\\nx\""),
            (
                b"\x07\x08\x0b\x0c\r",
                b"\"\\a\\b\\v\\f\\r\"",
                b"\"\\a\\b\\v\\f\\r\"",
            ),
            (
                b"\x01\x1f\x7f",
                b"\"\\001\\037\\177\"",
                b"\"\\001\\037\\177\"",
            ),
            ("한".as_bytes(), b"\"\\355\\225\\234\"", "한".as_bytes()),
            (
                "한\t".as_bytes(),
                b"\"\\355\\225\\234\\t\"",
                "\"한\\t\"".as_bytes(),
            ),
            (b"\xff", b"\"\\377\"", b"\xff"),
            (b"", b"", b""),
        ];
        for (path, high, low) in cases {
            assert_eq!(&quoted(path, true), high, "{path:?} quotePath=true");
            assert_eq!(&quoted(path, false), low, "{path:?} quotePath=false");
        }
    }
}
