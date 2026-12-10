//! What a value must look like.
//!
//! Each kind takes a narrow set of spellings, each one checked against git
//! for every key of that kind (`crates/gitd/tests/config_values.rs`).
//! Anything else is a fallback, including spellings git might also take:
//! git reads numbers in any base, booleans and some words in any case, and
//! words with prefixes, and the cases where it does are not all alike.

/// The kinds of value. gix reads a key without `=` as an empty value, so
/// an empty value counts as missing: only `Bool` and `Unread` take it.
#[derive(Clone, Copy, Debug)]
pub enum Value {
    /// Anything: git does not read the key on these paths.
    Unread,
    /// `true`, `false`, `yes`, `no`, `on`, `off`, `1`, `0`, or none.
    Bool,
    /// One of `Bool`'s words, or one of these as written.
    BoolOr(&'static [&'static str]),
    /// One of these words as written.
    OneOf(&'static [&'static str]),
    /// `0`, or a decimal without leading zeros, maybe negative, maybe
    /// followed by `k`, `m` or `g`, in this range.
    Int(i64, i64),
    /// One of `Bool`'s words, or an `Int` in this range, as
    /// `git_config_bool_or_int` reads it.
    BoolOrInt(i64, i64),
    /// Text that is there.
    Text,
    /// A path that is there, not `~user/...` nor `%(prefix)/...`, without
    /// spaces around it or characters Windows does not take in a name (git
    /// for Windows dies on an include it cannot open that way).
    Path,
    /// `never`, `always`, `auto`, or one of `Bool`'s words.
    ColorBool,
    /// At most two colors and any attributes, as `color_parse` reads them:
    /// lower case, one space apart.
    Color,
    /// `core.abbrev`: `auto`, `false`, `no`, `off`, or 4 to 40.
    Abbrev,
    /// `log.date`: a format name, maybe with `-local`, or `format:` or
    /// `format-local:` and a pattern.
    Date,
}

use Value::{
    Abbrev, Bool, BoolOr, BoolOrInt, Color, ColorBool, Date, Int, OneOf, Path, Text, Unread,
};

pub(super) fn valid(kind: Value, value: &str) -> bool {
    match kind {
        Unread => true,
        Bool => value.is_empty() || boolean(value),
        BoolOr(words) => boolean(value) || words.contains(&value),
        OneOf(words) => words.contains(&value),
        Int(min, max) => integer(value).is_some_and(|number| (min..=max).contains(&number)),
        BoolOrInt(min, max) => {
            boolean(value) || integer(value).is_some_and(|number| (min..=max).contains(&number))
        }
        Text => !value.is_empty(),
        Path => {
            !value.is_empty()
                && value.trim() == value
                && !value.contains(|c: char| c.is_control() || "<>\"|?*".contains(c))
                && (!value.starts_with('~') || value.starts_with("~/"))
                && !value.starts_with("%(")
        }
        ColorBool => boolean(value) || ["never", "always", "auto"].contains(&value),
        Color => color(value),
        Abbrev => {
            ["auto", "false", "no", "off"].contains(&value)
                || integer(value).is_some_and(|length| (4..=40).contains(&length))
        }
        Date => date(value),
    }
}

fn boolean(value: &str) -> bool {
    ["true", "false", "yes", "no", "on", "off", "1", "0"].contains(&value)
}

/// `0` or `-?[1-9][0-9]*`, then maybe `k`, `m` or `g`. git reads numbers
/// with `strtoimax(_, _, 0)`, so `010` is eight and `08` an error.
fn integer(value: &str) -> Option<i64> {
    let (digits, unit) = match value.as_bytes().last()? {
        b'k' => (&value[..value.len() - 1], 1 << 10),
        b'm' => (&value[..value.len() - 1], 1 << 20),
        b'g' => (&value[..value.len() - 1], 1 << 30),
        _ => (value, 1),
    };
    let magnitude = digits.strip_prefix('-').unwrap_or(digits);
    let canonical = digits == "0"
        || (magnitude.starts_with(|c: char| ('1'..='9').contains(&c))
            && magnitude.bytes().all(|b| b.is_ascii_digit()));
    if !canonical {
        return None;
    }
    digits.parse::<i64>().ok()?.checked_mul(unit)
}

fn color(value: &str) -> bool {
    const COLORS: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    const ATTRIBUTES: [&str; 7] = ["bold", "dim", "italic", "ul", "blink", "reverse", "strike"];
    let mut colors = 0;
    let words = value.split(' ').all(|word| {
        let negated = ["no-", "no"].iter().find_map(|no| word.strip_prefix(no));
        if word == "reset"
            || ATTRIBUTES.contains(&word)
            || negated.is_some_and(|attribute| ATTRIBUTES.contains(&attribute))
        {
            return true;
        }
        colors += 1;
        let named = ["normal", "default"].contains(&word)
            || COLORS.contains(&word.strip_prefix("bright").unwrap_or(word));
        let hex = word.strip_prefix('#').is_some_and(|hex| {
            (hex.len() == 6 || hex.len() == 3) && hex.bytes().all(|b| b.is_ascii_hexdigit())
        });
        let numbered = word == "0"
            || (!word.starts_with('0') && word.bytes().all(|b| b.is_ascii_digit()))
                && word.parse::<u8>().is_ok();
        named || hex || numbered
    });
    words && colors <= 2
}

/// The names `parse_date_type` knows, and `local`, which it takes only bare.
fn date(value: &str) -> bool {
    const NAMES: [&str; 12] = [
        "relative",
        "iso8601-strict",
        "iso-strict",
        "iso8601",
        "iso",
        "rfc2822",
        "rfc",
        "short",
        "default",
        "human",
        "raw",
        "unix",
    ];
    value == "local"
        || value.starts_with("format:")
        || value.starts_with("format-local:")
        || NAMES.iter().any(|name| {
            value
                .strip_prefix(name)
                .is_some_and(|rest| ["", "-local"].contains(&rest))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_narrow_spellings_pass() {
        let cases: &[(Value, &[&str], &[&str])] = &[
            (
                Bool,
                &["", "true", "off", "1", "0"],
                &["TRUE", "2", "01", "08", "-1", " true"],
            ),
            (
                BoolOr(&["input"]),
                &["true", "input"],
                &["", "INPUT", "Input "],
            ),
            (OneOf(&["off", "on"]), &["off"], &["OFF", "", "of"]),
            (
                Int(-1, 1 << 30),
                &["0", "-1", "12", "1k", "1g"],
                &[
                    "", "08", "010", "0x10", "-0", "+1", "1K", "1kb", "2g", "-2", " 1",
                ],
            ),
            (Text, &["x", "a b"], &[""]),
            (
                Path,
                &["x", "~/x", "/x", "C:/x"],
                &["", " ", "x ", "~", "~x/y", "%(prefix)/x", "a*b", "a?b"],
            ),
            (
                ColorBool,
                &["auto", "never", "true"],
                &["", "AUTO", "Never"],
            ),
            (
                Color,
                &[
                    "red",
                    "brightred bold",
                    "#ff0000 #0f0 nobold no-ul",
                    "196 normal",
                    "reset",
                ],
                &[
                    "",
                    "Red",
                    "red green blue",
                    "brightnormal",
                    "brightdefault",
                    "noreset",
                    "NO-BOLD",
                    "red  bold",
                    " red",
                    "007",
                    "256",
                    "-1",
                    "chartreuse",
                ],
            ),
            (
                Abbrev,
                &["auto", "no", "4", "40"],
                &["", "AUTO", "yes", "true", "3", "41", "08"],
            ),
            (
                Date,
                &[
                    "iso",
                    "iso-local",
                    "local",
                    "format:%Y",
                    "format-local:",
                    "unix",
                ],
                &[
                    "",
                    "ISO",
                    "iso ",
                    "local-local",
                    "auto:iso",
                    "format",
                    "bogus",
                ],
            ),
        ];
        for (kind, good, bad) in cases {
            for value in *good {
                assert!(valid(*kind, value), "{kind:?} {value:?}");
            }
            for value in *bad {
                assert!(!valid(*kind, value), "{kind:?} {value:?}");
            }
        }
        assert_eq!(integer("16k"), Some(16 << 10));
        assert_eq!(integer("-3"), Some(-3));
    }
}
