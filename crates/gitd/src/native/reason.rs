//! Why a request was handed back: the first condition it did not meet, as
//! the code that decides knows it. `gitd explain` prints it; the protocol
//! does not carry it.

use std::fmt::{self, Display};

use gitd_proto::form::Rejected;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The variables that differ from the daemon's or that gix does not
    /// follow as git does. None are named if one is not Unicode or the
    /// caller sent none.
    Environment(Vec<String>),
    Arguments(Rejected),
    /// `git --version` did not say 2.44 or later: what it said, if that
    /// was a version.
    GitVersion(Option<(u32, u32)>),
    /// The condition of `native::open` that does not hold.
    Repository(&'static str),
    /// The keys with a value the rules do not allow (`native::config`).
    Config(Vec<String>),
    /// gix may not have read the files git reads (`native::config_files`).
    ConfigFiles,
    /// The command's own module, which does not say why.
    Command(&'static str),
}

/// One JSON object: the stage and what is known there. Variables and keys
/// are named without their values, which may be secret.
impl Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |names: &[String]| {
            let names: Vec<_> = names.iter().map(|name| quoted(name)).collect();
            format!("[{}]", names.join(","))
        };
        let (stage, field, value) = match self {
            Self::Environment(names) => ("environment", "names", list(names)),
            Self::Arguments(Rejected::GlobalOption) => {
                ("arguments", "condition", quoted("global-option"))
            }
            Self::Arguments(Rejected::Command) => {
                ("arguments", "condition", quoted("unregistered-command"))
            }
            Self::Arguments(Rejected::Arguments(name)) => ("arguments", "command", quoted(name)),
            Self::GitVersion(None) => ("git-version", "version", "null".to_owned()),
            Self::GitVersion(Some((major, minor))) => {
                ("git-version", "version", format!("\"{major}.{minor}\""))
            }
            Self::Repository(condition) => ("repository", "condition", quoted(condition)),
            Self::Config(names) => ("config", "names", list(names)),
            Self::ConfigFiles => ("config", "condition", quoted("files")),
            Self::Command(name) => ("command", "command", quoted(name)),
        };
        write!(
            f,
            "{{\"route\":\"fallback\",\"stage\":\"{stage}\",\"{field}\":{value}}}"
        )
    }
}

/// `text` as a JSON string.
fn quoted(text: &str) -> String {
    let escaped = text.chars().map(|c| match c {
        '"' | '\\' => format!("\\{c}"),
        c if c.is_control() => format!("\\u{:04x}", u32::from(c)),
        c => c.to_string(),
    });
    format!("\"{}\"", escaped.collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_json_strings() {
        let names = ["GIT_\"\\\n\u{1b}", "LC_한"].map(str::to_owned).to_vec();
        assert_eq!(
            Reason::Environment(names).to_string(),
            r#"{"route":"fallback","stage":"environment","names":["GIT_\"\\\u000a\u001b","LC_한"]}"#
        );
    }
}
