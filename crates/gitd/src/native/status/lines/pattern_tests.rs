use super::{common, quiet};

#[test]
fn pattern_shapes_in_ignores_and_attributes() {
    let common = |bytes: &[u8]| common(bytes, false);
    let quiet = |bytes: &[u8], macros| quiet(bytes, macros, false);
    let accepted: &[&[u8]] = &[
        b"**/b",
        b"x/**",
        b"a/**/b",
        b"a/***/b",
        b"src/**.lock",
        b"**b",
        b"a**b",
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
        b"a/b**",
        b"b**",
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
    assert!(common(b"x/**   \n"));
    assert!(common(b"a/b**\\ \n"));
    assert!(!common(b"a/b**   \n"));
    assert!(quiet(b"\"a/b** \" text\n", false));
    assert!(common(b"with\\ space\n"));
    assert!(common(b"\\#name\n"));
    assert!(quiet(b"\\!name text\n", false));
    assert!(!common(b"! \t \n"));
    assert!(!common(b"!\x0c\n"));
    assert!(!quiet(b"\x0c text eol=crlf\n", false));
    assert!(!quiet(b"file text x=*****************\n", false));
    assert!(quiet(b"file text x=a**/b[z-a]\n", false));
}

#[test]
fn uppercase_class_literals_need_a_lowercase_partner_when_folding() {
    for (pattern, paired) in [
        (&b"[A]"[..], false),
        (b"[!A]", false),
        (b"[aB]", false),
        (b"[Aa-z]", false),
        (b"[A-Z]", true),
        (b"[Bb]in/", true),
        (b"[Dd]ebug/", true),
    ] {
        let attrs = [pattern, b" text"].concat();
        for ignore_case in [false, true] {
            let allowed = !ignore_case || paired;
            assert_eq!(common(pattern, ignore_case), allowed, "{pattern:?}");
            assert_eq!(quiet(&attrs, false, ignore_case), allowed, "{attrs:?}");
        }
    }
}
