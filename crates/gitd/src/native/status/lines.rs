//! The bytes of ignore and attribute files, as far as git and gix are
//! known to read them alike and git without a diagnostic (`attr.c`,
//! `parse_attr_line`; `dir.c`, `add_patterns_from_buffer`).
//!
//! The two read the common shape of such a file the same way, wherever it
//! is read from. They part ways over the uncommon ones, each in its own
//! detail: a byte order mark git skips in a file and keeps in a blob of
//! the index, a carriage return that ends no line, a line near the length
//! git refuses. Those are not followed one by one: a file that is not of
//! the common shape is git's to read.

/// A line this long is not a common one. git refuses an attributes line
/// of twice this length (`attr.h`).
const MAX_LINE: usize = 1024;
const MAX_STARS: usize = 16;

/// Whether the ignore file has common lines and patterns.
pub(super) fn common(bytes: &[u8], ignore_case: bool) -> bool {
    common_lines(bytes, |line| {
        if line.is_empty() || line.starts_with(b"#") {
            return true;
        }
        let pattern = line.strip_prefix(b"!").unwrap_or(line);
        let end = pattern
            .iter()
            .rposition(|&byte| byte != b' ')
            .map_or(0, |last| last + 1);
        let unpadded = &pattern[..end];
        // A trailing space escaped by a backslash is part of the pattern.
        let pattern = if unpadded.ends_with(b"\\") {
            pattern
        } else {
            unpadded
        };
        common_pattern(pattern, ignore_case)
    })
}

/// Rule files share the limits on line endings, bytes and length.
fn common_lines(bytes: &[u8], check: impl Fn(&[u8]) -> bool) -> bool {
    // Use the same detector as gix-ignore and gix-attributes. Even an
    // ordinary ASCII path can start with a signature they remove.
    if unicode_bom::Bom::from(bytes) != unicode_bom::Bom::Null {
        return false;
    }
    let mut lines: Vec<&[u8]> = bytes.split(|&byte| byte == b'\n').collect();
    // What follows the last line feed has no end of its own.
    let last = lines.pop().unwrap_or_default();
    let returned = lines.iter().filter(|line| line.ends_with(b"\r")).count();
    let one_ending = returned == 0 || returned == lines.len();
    let plain = |line: &[u8]| {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        line.len() <= MAX_LINE
            && !line
                .iter()
                .any(|&byte| byte.is_ascii_control() && byte != b'\t')
            && (line.is_empty() || !line.iter().all(u8::is_ascii_whitespace))
            && line
                .iter()
                .filter(|&&byte| byte == b'*')
                .nth(MAX_STARS)
                .is_none()
            && check(line)
    };
    one_ending && lines.into_iter().all(plain) && plain(last) && !last.ends_with(b"\r")
}

/// Accept only the glob shapes both matchers are known to handle alike.
fn common_pattern(mut pattern: &[u8], ignore_case: bool) -> bool {
    if pattern.iter().all(u8::is_ascii_whitespace) {
        return false;
    }
    let mut component_start = true;
    while let [first, rest @ ..] = pattern {
        pattern = match first {
            b'\\' => match rest {
                [b' ' | b'#' | b'!', tail @ ..] => tail,
                _ => return false,
            },
            b'[' => match rest.iter().position(|&byte| byte == b']') {
                Some(end) if common_class(&rest[..end], ignore_case) => &rest[end + 1..],
                _ => return false,
            },
            b'*' => {
                let end = rest.iter().take_while(|&&byte| byte == b'*').count();
                let tail = &rest[end..];
                if end != 0 && !component_start && (tail.is_empty() || tail.starts_with(b"/")) {
                    return false;
                }
                tail
            }
            _ => rest,
        };
        component_start = *first == b'/';
    }
    true
}

/// Allow literal class members and simple ASCII ranges. Nested brackets,
/// escaped members and chained ranges are left to git.
fn common_class(class: &[u8], ignore_case: bool) -> bool {
    let mut members = match class {
        [b'!' | b'^', rest @ ..] => rest,
        _ => class,
    };
    if members.is_empty() || members.iter().any(|byte| matches!(byte, b'[' | b'\\')) {
        return false;
    }
    // Git folds the input byte but leaves class literals unchanged.
    let (mut uppercase, mut lowercase) = (0u32, 0u32);
    while let [first, rest @ ..] = members {
        members = if let [b'-', last, tail @ ..] = rest {
            let same_kind = (first.is_ascii_digit() && last.is_ascii_digit())
                || (first.is_ascii_lowercase() && last.is_ascii_lowercase())
                || (first.is_ascii_uppercase() && last.is_ascii_uppercase());
            if !same_kind || first > last || matches!(tail, [b'-', _, ..]) {
                return false;
            }
            tail
        } else {
            match first {
                b'A'..=b'Z' if ignore_case => uppercase |= 1 << (first - b'A'),
                b'a'..=b'z' if ignore_case => lowercase |= 1 << (first - b'a'),
                _ => {}
            }
            rest
        };
    }
    uppercase & !lowercase == 0
}

/// Whether git reads these attribute lines without a diagnostic and as
/// gix does: they are of the common shape, and none names an attribute
/// outside `[-._0-9A-Za-z]` or in git's own `builtin_` namespace, has a
/// pattern that starts with `!`, or defines a macro where it may not
/// (`macros`). A quoted pattern must have a non-whitespace byte and no
/// escapes. gix drops a whitespace-only pattern after unquoting it.
pub(super) fn quiet(lines: &[u8], macros: bool, ignore_case: bool) -> bool {
    common_lines(lines, |line| line_quiet(line, macros, ignore_case))
}

fn blank(byte: u8) -> bool {
    b" \t\r\n".contains(&byte)
}

/// An attribute or macro name git accepts.
fn named(name: &[u8]) -> bool {
    let plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._".contains(byte);
    !name.is_empty() && name[0] != b'-' && name.iter().all(plain) && !name.starts_with(b"builtin_")
}

fn line_quiet(line: &[u8], macros: bool, ignore_case: bool) -> bool {
    let start = line.iter().position(|&byte| !blank(byte));
    let Some(line) = start.map(|start| &line[start..]) else {
        return true;
    };
    if line[0] == b'#' {
        return true;
    }
    let (pattern, attributes) = if line[0] == b'"' {
        // `"name" attributes`, with nothing to undo in the name.
        let Some(end) = line[1..].iter().position(|&byte| byte == b'"') else {
            return false;
        };
        let (name, rest) = (&line[1..=end], &line[end + 2..]);
        let plain = !name.contains(&b'\\') && !name.starts_with(b"[attr]");
        if !plain || !rest.first().is_none_or(|&byte| blank(byte)) {
            return false;
        }
        (name, rest)
    } else {
        let end = line
            .iter()
            .position(|&byte| blank(byte))
            .unwrap_or(line.len());
        line.split_at(end)
    };
    let pattern_quiet = match pattern.strip_prefix(b"[attr]") {
        Some(name) if !name.is_empty() && line[0] != b'"' => macros && named(name),
        _ => !pattern.starts_with(b"!") && common_pattern(pattern, ignore_case),
    };
    let attribute = |word: &[u8]| {
        let name = word.split(|&byte| byte == b'=').next().unwrap_or(word);
        named(
            name.strip_prefix(b"-")
                .or(name.strip_prefix(b"!"))
                .unwrap_or(name),
        )
    };
    let mut words = attributes
        .split(|&byte| blank(byte))
        .filter(|word| !word.is_empty());
    pattern_quiet && words.all(attribute)
}

#[cfg(test)]
mod tests {
    fn common(lines: &[u8]) -> bool {
        super::common(lines, false)
    }

    fn lines_quiet(lines: &[u8], macros: bool) -> bool {
        super::quiet(lines, macros, false)
    }

    #[test]
    fn the_common_shape_of_a_rule_file() {
        let long = |len: usize| [&[b'x'; 1][..]].repeat(len).concat();
        let shaped: &[&[u8]] = &[
            b"",
            b"\n",
            b"*.log\n/build/\n",
            b"*.log\n/build/",
            b"*.log\r\n/build/\r\n",
            b"*.log\r\n/build/",
            b"\r\n\r\n",
            b"# \xed\x95\x9c\xea\xb8\x80\n",
            &[&long(1024)[..], b"\n"].concat(),
            &[&long(1024)[..], b"\r\n"].concat(),
        ];
        for bytes in shaped {
            assert!(common(bytes), "{:?}", String::from_utf8_lossy(bytes));
        }
        let odd: &[&[u8]] = &[
            b"\xef\xbb\xbf*.log\n",
            b"+/v8visible\r\n",
            b"\xfe\xffvisible\n",
            b"\xff\xfevisible\n",
            b"\xf7\x64\x4cvisible\n",
            b"\t\r\n",
            b" \t",
            b"*.log\n \n",
            b"*.log\0\n",
            b"*.log\r",
            b"*.log\n/build/\r",
            b"*.log\r/build/\n",
            b"a\rb\r\n",
            b"*.log\r\n/build/\n",
            b"*.log\n/build/\r\n",
            &[&long(1025)[..], b"\n"].concat(),
            &long(1025),
            &[b"ok\n", &long(2048)[..]].concat(),
        ];
        for bytes in odd {
            assert!(!common(bytes), "{:?}", String::from_utf8_lossy(bytes));
        }
    }

    #[test]
    fn lines_git_reads_without_a_word() {
        let silent: &[&str] = &[
            "",
            "\n\n",
            "# comment\n  # indented\n",
            "*.txt text eol=lf -diff !merge\n",
            "\\!bang text\n",
            "[attr] text\n",
            "*.bin filter=lfs diff=lfs merge=lfs -text",
            "pattern-only\n",
            "*.x a.b_c-d=1=2\n",
            "\"f\" -text\n",
            "\"quoted name\" text eol=lf\r\n",
            "  \"indented\"\ttext\n",
            "\"only the pattern\"\n",
        ];
        for lines in silent {
            assert!(lines_quiet(lines.as_bytes(), false), "{lines:?}");
        }
        assert!(lines_quiet(b"[attr]binary -diff -merge -text\n", true));
    }

    #[test]
    fn lines_git_complains_about_or_that_are_not_followed() {
        let loud: &[&str] = &[
            "* [\n",
            "!f text\n",
            "  !f text\n",
            "a\\ b.txt binary\r\n",
            "* -\n",
            "* --text\n",
            "* !\n",
            "* =lf\n",
            "* te/xt\n",
            "* builtin_objectmode=100644\n",
            "* \u{d55c}\n",
            "[attr]binary -diff\n",
            "ok text\n* bad^name\n",
            "\"!f\" text\n",
            "\"f\" [\n",
            // Quotes git or gix may read another way.
            "\"a\\tb\" text\n",
            "\"unclosed text\n",
            "\"f\"x text\n",
            "\"\" text\n",
            "\" \" text eol=crlf\r\n",
            "\"\t\" text\n",
            "\"[attr]binary\" -diff\n",
            // Not the common shape.
            "\u{feff}*.c diff=cpp\n",
            "* text\0\n",
            "* text\r",
        ];
        for lines in loud {
            assert!(!lines_quiet(lines.as_bytes(), false), "{lines:?}");
        }
        assert!(!lines_quiet(b"[attr]-bad text\n", true));
        assert!(!lines_quiet(b"[attr]builtin_x text\n", true));
        assert!(!lines_quiet(&[b"a ", &[b'x'; 1023][..]].concat(), false));
    }
}

#[cfg(test)]
#[path = "lines/pattern_tests.rs"]
mod pattern_tests;
