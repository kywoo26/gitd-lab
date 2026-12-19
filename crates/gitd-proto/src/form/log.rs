//! `git log -n <N> --format=<template> [-z]`: the first N commits from
//! HEAD, a single commit from an explicit ref, or a two-dot range.

/// How the commits are put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    /// `tformat:`, and a template without a prefix: every commit ends with
    /// the line ending.
    Terminator,
    /// `format:`: a line ending between commits, none after the last.
    Separator,
}

/// A piece of the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Literal bytes, including the expansions of `%n`, `%%` and `%x00`.
    Literal(String),
    /// `%H`
    Hash,
    /// `%s`: the first paragraph, folded onto one line.
    Subject,
    /// `%P`: the parents' ids, space separated.
    Parents,
    /// `%aN`: the author's name, with the mailmap applied.
    AuthorName,
    /// `%aE`: the author's email, with the mailmap applied.
    AuthorEmail,
    /// `%at`
    AuthorTime,
    /// `%ct`
    CommitterTime,
    /// `%D`: the ref names, without the parentheses.
    Decorations,
    /// `%B`: the raw message.
    Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    /// Explicit starting ref for a single commit followed by `--`.
    pub reference: Option<String>,
    /// Explicit two-dot range followed by `--`.
    pub range: Option<[String; 2]>,
    /// Reverse the selected commits after applying the count.
    pub reverse: bool,
    /// At most this many commits. `None` is an unlimited range.
    pub max_count: Option<u32>,
    pub ending: Ending,
    /// `-z`: the line ending is NUL.
    pub nul: bool,
    /// Never empty: git writes nothing at all for an empty template.
    pub template: Vec<Part>,
    /// `-c i18n.logOutputEncoding=UTF-8` came before `log`.
    pub utf8_output: bool,
}

impl Log {
    /// Whether the template reads more of a commit than its id.
    pub fn hash_only(&self) -> bool {
        self.template
            .iter()
            .all(|part| matches!(part, Part::Hash | Part::Literal(_)))
    }
}

/// One format and optional `-z` and `--reverse`, in any order. The count is
/// optional for a two-dot range followed by `--`. The spellings are
/// the ones the parity tests run against git:
///
/// - count: `-n N`, `-nN`, `-N`, `--max-count=N`, `--max-count N`
/// - format: `--format=` or `--pretty=`, then `tformat:`, `format:` or
///   nothing, then a template of the placeholders in `Part`. Without a
///   prefix the template must have a `%`, or git takes it for the name of
///   a format.
///
/// A count is plain decimal digits. git also takes a sign and leading
/// blanks, and a negative count means no limit; those stay with git.
pub(super) fn parse(args: &[String], utf8_output: bool) -> Option<Log> {
    let (options, explicit) = match args {
        [options @ .., end] if end == "--" => (options, true),
        _ => (args, false),
    };
    let mut range = None;
    let mut reference = None;
    let (mut max_count, mut format, mut nul) = (None, None, false);
    let mut reverse = false;
    let mut args = options.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--reverse" {
            (!reverse).then_some(())?;
            reverse = true;
            continue;
        }
        if arg == "-z" {
            (!nul).then_some(())?;
            nul = true;
            continue;
        }
        if let Some(value) = ["--format=", "--pretty="]
            .iter()
            .find_map(|option| arg.strip_prefix(option))
        {
            format
                .replace(user_format(value)?)
                .is_none()
                .then_some(())?;
            continue;
        }
        if explicit && !arg.starts_with('-') {
            if let Some(pair) = super::revision::range(arg) {
                range.replace(pair).is_none().then_some(())?;
            } else {
                // Preserve the single-commit form with a trailing plain branch.
                let short = arg.strip_prefix("refs/heads/").unwrap_or(arg);
                if !short.starts_with(|c: char| c.is_ascii_alphabetic())
                    || !short
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_/".contains(&b))
                    || short.ends_with('/')
                    || short.contains("//")
                    || args.next().is_some()
                {
                    return None;
                }
                reference = Some(arg.to_owned());
            }
            continue;
        }
        let digits = match arg {
            "-n" | "--max-count" => args.next()?,
            _ => arg
                .strip_prefix("--max-count=")
                .or_else(|| arg.strip_prefix("-n"))
                .or_else(|| arg.strip_prefix('-').filter(|rest| rest.starts_with(digit)))?,
        };
        max_count.replace(count(digits)?).is_none().then_some(())?;
    }
    let (ending, template) = format?;
    if (explicit && range.is_none() && reference.is_none())
        || (range.is_none() && max_count.is_none())
        || (reference.is_some() && (range.is_some() || max_count != Some(1)))
    {
        return None;
    }
    Some(Log {
        reference,
        range,
        reverse,
        max_count,
        ending,
        nul,
        template,
        utf8_output,
    })
}

fn digit(c: char) -> bool {
    c.is_ascii_digit()
}

/// A count that git parses to the same number: digits only, within `int`.
fn count(digits: &str) -> Option<u32> {
    if digits.is_empty() || !digits.chars().all(digit) {
        return None;
    }
    let count: u32 = digits.parse().ok()?;
    (i32::try_from(count).is_ok()).then_some(count)
}

fn user_format(value: &str) -> Option<(Ending, Vec<Part>)> {
    let (ending, template) = if let Some(template) = value.strip_prefix("tformat:") {
        (Ending::Terminator, template)
    } else if let Some(template) = value.strip_prefix("format:") {
        (Ending::Separator, template)
    } else if value.contains('%') {
        (Ending::Terminator, value)
    } else {
        return None;
    };
    let parts = template_parts(template)?;
    (!parts.is_empty()).then_some((ending, parts))
}

/// The template's pieces, or `None` if it has a placeholder not in `Part`.
fn template_parts(template: &str) -> Option<Vec<Part>> {
    const TEXT: [(&str, char); 3] = [("x00", '\0'), ("%", '%'), ("n", '\n')];
    const PLACEHOLDERS: [(&str, Part); 9] = [
        ("H", Part::Hash),
        ("P", Part::Parents),
        ("s", Part::Subject),
        ("aN", Part::AuthorName),
        ("aE", Part::AuthorEmail),
        ("at", Part::AuthorTime),
        ("ct", Part::CommitterTime),
        ("D", Part::Decorations),
        ("B", Part::Body),
    ];
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut rest = template;
    while let Some((literal, tail)) = rest.split_once('%') {
        text.push_str(literal);
        if let Some((suffix, c)) = TEXT
            .into_iter()
            .find_map(|(name, c)| tail.strip_prefix(name).map(|suffix| (suffix, c)))
        {
            text.push(c);
            rest = suffix;
            continue;
        }
        let (suffix, part) = PLACEHOLDERS
            .iter()
            .find_map(|(name, part)| tail.strip_prefix(name).map(|suffix| (suffix, part)))?;
        if !text.is_empty() {
            parts.push(Part::Literal(std::mem::take(&mut text)));
        }
        parts.push(part.clone());
        rest = suffix;
    }
    text.push_str(rest);
    if !text.is_empty() {
        parts.push(Part::Literal(text));
    }
    Some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Log> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args, false)
    }

    fn log(max_count: u32, ending: Ending) -> Log {
        Log {
            reference: None,
            range: None,
            reverse: false,
            max_count: Some(max_count),
            ending,
            nul: false,
            template: vec![Part::Hash],
            utf8_output: false,
        }
    }

    #[test]
    fn every_spelling_of_count_and_format() {
        use Ending::{Separator, Terminator};
        let cases: &[(&[&str], Log)] = &[
            (&["-n", "20", "--format=%H"], log(20, Terminator)),
            (&["--format=%H", "-n", "20"], log(20, Terminator)),
            (&["-n20", "--format=%H"], log(20, Terminator)),
            (&["-20", "--format=%H"], log(20, Terminator)),
            (&["--max-count=20", "--format=%H"], log(20, Terminator)),
            (&["--max-count", "20", "--format=%H"], log(20, Terminator)),
            (&["-n", "020", "--format=%H"], log(20, Terminator)),
            (&["-n", "0", "--format=%H"], log(0, Terminator)),
            (
                &["-n", "2147483647", "--format=%H"],
                log(i32::MAX.cast_unsigned(), Terminator),
            ),
            (&["-1", "--format=tformat:%H"], log(1, Terminator)),
            (&["-1", "--pretty=%H"], log(1, Terminator)),
            (&["-1", "--pretty=tformat:%H"], log(1, Terminator)),
            (&["-1", "--format=format:%H"], log(1, Separator)),
            (&["-1", "--pretty=format:%H"], log(1, Separator)),
        ];
        for (args, expected) in cases {
            assert_eq!(parsed(args).as_ref(), Some(expected), "{args:?}");
        }
        let z = parsed(&["-z", "-1", "--format=%H"]).unwrap();
        assert!(z.nul);
    }

    #[test]
    fn templates_are_split_into_placeholders_and_text() {
        use Part::{
            AuthorEmail, AuthorName, AuthorTime, Body, CommitterTime, Decorations, Hash, Parents,
        };
        let text = |s: &str| Part::Literal(s.to_owned());
        let cases: &[(&str, Vec<Part>)] = &[
            (
                "%H%n%aN%n%aE%n%at%n%ct%n%P%n%D%n%B",
                vec![
                    Hash,
                    text("\n"),
                    AuthorName,
                    text("\n"),
                    AuthorEmail,
                    text("\n"),
                    AuthorTime,
                    text("\n"),
                    CommitterTime,
                    text("\n"),
                    Parents,
                    text("\n"),
                    Decorations,
                    text("\n"),
                    Body,
                ],
            ),
            ("x%%y %H", vec![text("x%y "), Hash]),
            ("%H%x00%s", vec![Hash, text("\0"), Part::Subject]),
            ("%n", vec![text("\n")]),
            ("a%%", vec![text("a%")]),
            ("%%n%n", vec![text("%n\n")]),
            ("한 %B", vec![text("한 "), Body]),
        ];
        for (template, expected) in cases {
            let args = ["-1".to_owned(), format!("--format={template}")];
            let parsed = parse(&args, true).unwrap();
            assert_eq!(&parsed.template, expected, "{template}");
            assert!(parsed.utf8_output);
        }
    }

    #[test]
    fn explicit_ref_ends_the_single_commit_form() {
        let args = ["-1", "--format=%s", "topic", "--"];
        assert_eq!(parsed(&args).unwrap().reference.as_deref(), Some("topic"));
        for args in [
            ["-2", "--format=%s", "topic", "--"],
            ["-1", "--format=%s", "main...topic", "--"],
            ["-1", "--format=%H%x00%h", "topic", "--"],
            ["-1", "--format=%s", "--", "topic"],
        ] {
            assert_eq!(parsed(&args), None);
        }
    }

    #[test]
    fn range_count_and_reverse_are_independent() {
        let parsed = parsed(&["-z", "a..b", "--reverse", "--format=%P", "--"]).unwrap();
        assert_eq!(parsed.range, Some(["a".into(), "b".into()]));
        assert_eq!(parsed.max_count, None);
        assert!(parsed.reverse && parsed.nul);
    }

    #[test]
    fn anything_else_stays_with_git() {
        let cases: &[&[&str]] = &[
            &["--format=%H"],
            &["-n", "3"],
            &["-n", "3", "--format=%h"],
            &["-n", "3", "--format=%an"],
            &["-n", "3", "--format=%ae"],
            &["-n", "3", "--format=%d"],
            &["-n", "3", "--format=%S"],
            &["-n", "3", "--format=%b"],
            &["-n", "3", "--format=%x01"],
            &["-n", "3", "--format=%C(auto)%H"],
            &["-n", "3", "--format=%"],
            &["-n", "3", "--format=%H%"],
            &["-n", "3", "--format=%a"],
            &["-n", "3", "--format=%-B"],
            &["-n", "3", "--format=%+D"],
            &["-n", "3", "--format="],
            &["-n", "3", "--format=tformat:"],
            &["-n", "3", "--format=format:"],
            &["-n", "3", "--format=oneline"],
            &["-n", "3", "--format=H"],
            &["-n", "3", "--format", "%H"],
            &["-n", "3", "--oneline"],
            &["-n", "-1", "--format=%H"],
            &["-n", "+1", "--format=%H"],
            &["-n", " 1", "--format=%H"],
            &["-n", "x", "--format=%H"],
            &["-n", "", "--format=%H"],
            &["-n"],
            &["-n", "2147483648", "--format=%H"],
            &["-n", "99999999999", "--format=%H"],
            &["-n", "1", "-n", "2", "--format=%H"],
            &["-n", "1", "--format=%H", "--format=%H"],
            &["-n", "1", "--format=%H", "-z", "-z"],
            &["-n", "1", "--format=%H", "-Z"],
            &["-n", "1", "--format=%H", "HEAD"],
            &["-n", "1", "--format=%H", "--"],
            &["-n", "1", "--format=%H", "--", "file"],
            &["--reverse", "--reverse", "-1", "--format=%H"],
            &["--reverse", "--format=%H", "a..b"],
            &["-n", "1", "--format=%H", "--all"],
            &["-n", "1", "--format=%H", "--first-parent"],
            &["-", "--format=%H"],
            &["-x1", "--format=%H"],
        ];
        for args in cases {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
