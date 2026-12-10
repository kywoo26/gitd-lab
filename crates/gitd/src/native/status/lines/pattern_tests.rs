use super::{common, quiet};

#[test]
fn pattern_shapes_in_ignores_and_attributes() {
    let accepted: &[&[u8]] = &[
        b"**/b",
        b"a/**/b",
        b"a/***/b",
        b"[!0-9][A-Z][a-z]",
        b"[a-a][ab-][-ab]",
        b"f\tg",
        &[b'*'; 16],
    ];
    let refused: &[&[u8]] = &[
        b"\x0c",
        b"\x0bname",
        b"name\x1f",
        b"name\x7f",
        b"a**/b",
        b"a/**x**/b",
        b"[z-a]",
        b"[A-z]",
        b"[0-z]",
        b"[.-/]",
        b"[a-\\]]",
        b"[a-c-e]",
        b"[[:alpha:]]",
        b"[a",
        b"[]a]",
        b"a\\*",
        b"a\\",
        &[b'*'; 17],
    ];
    for (patterns, allowed) in [(accepted, true), (refused, false)] {
        for pattern in patterns {
            assert_eq!(common(pattern), allowed, "{pattern:?}");
            // Quoting also exercises the tab and control bytes in a token.
            let attributes = [&b"\""[..], pattern, b"\" text"].concat();
            assert_eq!(quiet(&attributes, false), allowed, "{attributes:?}");
        }
    }
    assert!(common(b"!**/keep\n"));
    assert!(common(b"with\\ space\n"));
    assert!(common(b"\\#name\n"));
    assert!(quiet(b"\\!name text\n", false));
    assert!(!common(b"! \t \n"));
    assert!(!common(b"!\x0c\n"));
    assert!(!quiet(b"\x0c text eol=crlf\n", false));
    assert!(!quiet(b"file text x=*****************\n", false));
    assert!(quiet(b"file text x=a**/b[z-a]\n", false));
}
