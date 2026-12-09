//! Reading one LF-terminated line with a size limit. Requests and frame
//! headers both end in LF, and a line without it is not complete.

use std::io::{self, BufRead, Read as _};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Line {
    /// The input ended before the line began.
    End,
    /// A whole line, LF included, of at most the limit.
    Whole(Vec<u8>),
    /// The input ended inside the line.
    Cut,
    /// No LF within the limit.
    TooLong,
}

/// Reads up to `max` bytes, stopping after the first LF.
pub(crate) fn read(input: &mut impl BufRead, max: usize) -> io::Result<Line> {
    let mut line = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX);
    input.by_ref().take(limit).read_until(b'\n', &mut line)?;
    Ok(if line.ends_with(b"\n") {
        Line::Whole(line)
    } else if line.is_empty() {
        Line::End
    } else if line.len() >= max {
        Line::TooLong
    } else {
        Line::Cut
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_whole_only_with_its_newline_inside_the_limit() {
        let cases: [(&[u8], Line); 6] = [
            (b"", Line::End),
            (b"abc\nrest", Line::Whole(b"abc\n".to_vec())),
            (b"abcd", Line::Cut),
            // Four bytes are allowed, newline included.
            (b"abc\n", Line::Whole(b"abc\n".to_vec())),
            (b"abcd\n", Line::TooLong),
            (b"abcdefgh", Line::TooLong),
        ];
        for (input, expected) in cases {
            let max = if input == b"abcd" { 5 } else { 4 };
            assert_eq!(read(&mut &input[..], max).unwrap(), expected, "{input:?}");
        }
    }
}
