//! The lines of an attributes file, as far as git reads them without a
//! diagnostic (`attr.c`, `parse_attr_line`).

/// `attr.h`: git ignores, with a warning, a line of this length.
const MAX_LINE: usize = 2048;

/// Where the lines are from, which decides where git ends one.
#[derive(Clone, Copy)]
pub(super) enum Source {
    /// A file: a carriage return before the line feed is not of the line.
    File,
    /// A blob of the index: it is.
    Blob,
}

/// Whether git reads these attribute lines without a diagnostic: none is
/// too long, names an attribute outside `[-._0-9A-Za-z]` or in git's own
/// `builtin_` namespace, has a pattern that starts with `!`, or defines a
/// macro where it may not (`macros`). A pattern in quotes is followed when
/// it has no escape in it, which git and gix would have to undo alike; a
/// NUL is not followed at all.
pub(super) fn quiet(lines: &[u8], macros: bool, source: Source) -> bool {
    let lines = lines.strip_prefix(b"\xef\xbb\xbf").unwrap_or(lines);
    !lines.contains(&0)
        && lines.split(|&byte| byte == b'\n').all(|line| {
            let line = match source {
                Source::File => line.strip_suffix(b"\r").unwrap_or(line),
                Source::Blob => line,
            };
            line.len() < MAX_LINE && line_quiet(line, macros)
        })
}

fn blank(byte: u8) -> bool {
    b" \t\r\n".contains(&byte)
}

/// An attribute or macro name git accepts.
fn named(name: &[u8]) -> bool {
    let plain = |byte: &u8| byte.is_ascii_alphanumeric() || b"-._".contains(byte);
    !name.is_empty() && name[0] != b'-' && name.iter().all(plain) && !name.starts_with(b"builtin_")
}

fn line_quiet(line: &[u8], macros: bool) -> bool {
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
        let plain = !name.is_empty() && !name.contains(&b'\\') && !name.starts_with(b"[attr]");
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
        _ => pattern[0] != b'!',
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
    use super::{Source, quiet};

    fn lines_quiet(lines: &[u8], macros: bool) -> bool {
        quiet(lines, macros, Source::File)
    }

    #[test]
    fn lines_git_reads_without_a_word() {
        let silent: &[&str] = &[
            "",
            "\n\n",
            "# comment\n  # indented\n",
            "*.txt text eol=lf -diff !merge\n",
            "\u{feff}*.c diff=cpp\n",
            "a\\ b.txt binary\r\n",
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
        assert!(lines_quiet(&[b"a ", &[b'x'; 2045][..]].concat(), false));
        // A file's line ends before the carriage return, a blob's after it.
        let long = [b"a ", &[b'x'; 2045][..], b"\r\n"].concat();
        assert!(quiet(&long, false, Source::File));
        assert!(!quiet(&long, false, Source::Blob));
    }

    #[test]
    fn lines_git_complains_about_or_that_are_not_followed() {
        let loud: &[&str] = &[
            "* [\n",
            "!f text\n",
            "  !f text\n",
            "* -\n",
            "* --text\n",
            "* !\n",
            "* =lf\n",
            "* te/xt\n",
            "* builtin_objectmode=100644\n",
            "* \u{d55c}\n",
            "[attr]binary -diff\n",
            "ok text\n* bad^name\n",
            "* text\0\n",
            "\"!f\" text\n",
            "\"f\" [\n",
            // Quotes git or gix may read another way.
            "\"a\\tb\" text\n",
            "\"unclosed text\n",
            "\"f\"x text\n",
            "\"\" text\n",
            "\"[attr]binary\" -diff\n",
        ];
        for lines in loud {
            assert!(!lines_quiet(lines.as_bytes(), false), "{lines:?}");
        }
        assert!(!lines_quiet(b"[attr]-bad text\n", true));
        assert!(!lines_quiet(b"[attr]builtin_x text\n", true));
        assert!(!lines_quiet(&[b"a ", &[b'x'; 2046][..]].concat(), false));
    }
}
