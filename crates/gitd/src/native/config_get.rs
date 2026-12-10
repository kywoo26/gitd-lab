//! `git config --get <key>`.
//!
//! 1. arguments: `form::ConfigGet`, the key as git reads it.
//! 2. repository: the configuration `super::open` accepted. Values come
//!    from the files git reads, in git's order, which gix keeps except
//!    when one `include` or `includeIf` section names more than one file:
//!    gix reads those in reverse. Then every key stays with git. The value
//!    that wins must be written plainly (`plain`).
//! 3. output: the value and a newline, or nothing and exit code 1 if the
//!    key has no value.

use gitd_proto::form::ConfigGet;
use gix::bstr::{BStr, BString};
use gix::config::parse::{EventRef, Events};
use gix::config::{Source, file::SectionRef};

use super::Reply;

pub(super) fn answer(key: &ConfigGet, repo: &gix::Repository) -> Option<Reply> {
    let config = repo.config_snapshot();
    let sections: Vec<SectionRef<'_>> = config
        .plumbing()
        .sections()
        .filter(|section| read_by_git(section.meta().source))
        .collect();
    if sections.iter().any(includes_more_than_one) {
        return None;
    }
    let mut last = Found::Absent;
    for section in &sections {
        let header = section.header();
        if !header.name().eq_ignore_ascii_case(key.section.as_bytes()) {
            continue;
        }
        if header.subsection_name() != key.subsection.as_deref().map(BStr::new) {
            continue;
        }
        match last_value(section, &key.name)? {
            Found::Absent => {}
            found => last = found,
        }
    }
    let value = match last {
        Found::Absent => {
            return Some(Reply {
                stdout: Vec::new(),
                code: 1,
            });
        }
        Found::Plain(value) => value,
        Found::Other => return None,
    };
    let mut stdout = Vec::from(value);
    stdout.push(b'\n');
    Some(Reply { stdout, code: 0 })
}

/// The configuration files git reads. gix adds values of its own from the
/// environment and its API, which git does not see.
fn read_by_git(source: Source) -> bool {
    matches!(
        source,
        Source::GitInstallation
            | Source::System
            | Source::Git
            | Source::User
            | Source::Local
            | Source::Worktree
    )
}

fn includes_more_than_one(section: &SectionRef<'_>) -> bool {
    let header = section.header();
    let name = header.name();
    let includes = name.eq_ignore_ascii_case(b"include") || name.eq_ignore_ascii_case(b"includeif");
    includes && section.values("path").len() > 1
}

/// A value as written.
#[derive(Debug, PartialEq, Eq)]
enum Found {
    Absent,
    /// Its bytes are git's value (`plain`).
    Plain(BString),
    /// One that git reads with quotes, escapes or line continuations.
    Other,
}

/// The last value of `name` in `section`, or `None` if gix cannot read the
/// section back.
fn last_value(section: &SectionRef<'_>, name: &str) -> Option<Found> {
    let text = section.to_bstring();
    let events = Events::from_bytes(&text, None).ok()?;
    let mut last = Found::Absent;
    let mut ours = false;
    for event in events.iter() {
        match event {
            EventRef::SectionValueName(found) => ours = found.eq_ignore_ascii_case(name.as_bytes()),
            EventRef::Value(value) if ours => {
                last = plain(value).map_or(Found::Other, |v| Found::Plain(v.to_owned()));
            }
            EventRef::ValueNotDone(_) | EventRef::ValueDone(_) if ours => last = Found::Other,
            _ => {}
        }
    }
    Some(last)
}

/// A value whose bytes are git's value: no quotes, escapes or line
/// continuations to read, and no NUL, at which git's string ends. gix has
/// already left out the space around it and a comment after it, as git
/// does. A key without `=` is an empty value here; git prints a bare
/// newline for both. A tab or carriage return inside it is a space to git
/// 2.44 and itself to later versions, so it is not plain either.
fn plain(raw: &BStr) -> Option<&BStr> {
    let unread = |byte: &u8| matches!(byte, b'"' | b'\\' | 0 | b'\t' | b'\r');
    (!raw.iter().any(unread)).then_some(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str, name: &str) -> Found {
        let file = gix::config::File::try_from(text).unwrap();
        let section = file.sections().last().unwrap();
        last_value(&section, name).unwrap()
    }

    #[test]
    fn the_last_plain_value_as_written() {
        let cases: &[(&str, Option<&str>)] = &[
            ("[c]\n\tother = b\n", None),
            ("[c]\n\tk = v\n", Some("v")),
            ("[c]\n\tK = v\n", Some("v")),
            ("[c]\n\tk = a\n\tk = b\n", Some("b")),
            ("[c]\n\tk = a\n\tother = b\n", Some("a")),
            ("[c]\n\tk = a  b c  \t\n", Some("a  b c")),
            ("[c]\n\tk = v ; comment\n", Some("v")),
            ("[c]\n\tk = v# comment\n", Some("v")),
            ("[c]\n\tk\n", Some("")),
            ("[c]\n\tk =\n", Some("")),
            ("[c]\n\tk = ~/x y\n", Some("~/x y")),
            // Only the value that wins has to be plain.
            ("[c]\n\tk = \"a\"\n\tk = b\n", Some("b")),
        ];
        for &(text, expected) in cases {
            let expected = expected.map_or(Found::Absent, |value| Found::Plain(value.into()));
            assert_eq!(value(text, "k"), expected, "{text:?}");
        }
        for text in [
            "[c]\n\tk = \"v\"\n",
            "[c]\n\tk = a\\tb\n",
            "[c]\n\tk = a\\\n b\n",
            "[c]\n\tk = b\n\tk = \"a\"\n",
            // A space to git 2.44, itself to later versions.
            "[c]\n\tk = a\tb\n",
            "[c]\n\tk = in\rner\n",
        ] {
            assert_eq!(value(text, "k"), Found::Other, "{text:?}");
        }
    }
}
