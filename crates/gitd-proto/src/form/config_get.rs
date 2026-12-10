//! `git config --get <key>`: the last value of one key.

/// A key as git's `git_config_parse_key` reads it: section and name lower
/// case, the subsection as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigGet {
    pub section: String,
    pub subsection: Option<String>,
    pub name: String,
}

/// `--get` and one key, nothing else. A key git rejects (no section, no
/// name, a name that does not start with a letter, a character a key may
/// not have) makes git print an error, so it stays with git. So does an
/// empty subsection, or one with a character that is not printable ASCII,
/// or with `"` or `\`, which a file can only spell with an escape.
pub(super) fn parse(args: &[String]) -> Option<ConfigGet> {
    let [get, key] = args else {
        return None;
    };
    if get != "--get" {
        return None;
    }
    let (rest, name) = key.rsplit_once('.')?;
    let (section, subsection) = match rest.split_once('.') {
        Some((section, subsection)) => (section, Some(subsection)),
        None => (rest, None),
    };
    let key_char = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let plain = |c: char| (' '..='~').contains(&c) && c != '"' && c != '\\';
    let valid = !section.is_empty()
        && !section.starts_with('-')
        && section.chars().all(key_char)
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(key_char)
        && subsection.is_none_or(|sub| !sub.is_empty() && sub.chars().all(plain));
    valid.then(|| ConfigGet {
        section: section.to_ascii_lowercase(),
        subsection: subsection.map(str::to_owned),
        name: name.to_ascii_lowercase(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<ConfigGet> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    fn key(section: &str, subsection: Option<&str>, name: &str) -> ConfigGet {
        ConfigGet {
            section: section.to_owned(),
            subsection: subsection.map(str::to_owned),
            name: name.to_owned(),
        }
    }

    #[test]
    fn section_and_name_fold_case_and_the_subsection_does_not() {
        let cases: &[(&str, ConfigGet)] = &[
            ("commit.template", key("commit", None, "template")),
            ("Core.AutoCRLF", key("core", None, "autocrlf")),
            ("remote.Origin.URL", key("remote", Some("Origin"), "url")),
            ("a.b.c.d", key("a", Some("b.c"), "d")),
            (
                "url.https://x/.insteadOf",
                key("url", Some("https://x/"), "insteadof"),
            ),
            ("x-1.y-2", key("x-1", None, "y-2")),
            ("s. sp ace .n", key("s", Some(" sp ace "), "n")),
        ];
        for (text, expected) in cases {
            assert_eq!(parsed(&["--get", text]).as_ref(), Some(expected), "{text}");
        }
    }

    #[test]
    fn keys_git_rejects_and_other_options_stay_with_git() {
        for args in [
            &["--get"][..],
            &["--get", "core.bare", "true"],
            &["--get-all", "core.bare"],
            &["core.bare"],
            &["get", "core.bare"],
            &["--type=bool", "--get", "core.bare"],
            &["--get", "core.bare", "--type=bool"],
            &["--get", "core"],
            &["--get", ".bare"],
            &["--get", "core."],
            &["--get", "-core.bare"],
            &["--get", "core.1bare"],
            &["--get", "core.ba_re"],
            &["--get", "co_re.bare"],
            &["--get", "core.bäre"],
            &["--get", "s..n"],
            &["--get", "remote.a\"b.url"],
            &["--get", "remote.a\\b.url"],
            &["--get", "remote.a\nb.url"],
            &["--get", "remote.한.url"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
