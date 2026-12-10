//! Whether the daemon's environment, which a request must match, is one
//! under which gix finds and reads the same configuration git does.

use gitd_proto::env::Env;

/// Checks `env`, the compared part of the daemon's environment.
pub(super) fn reproducible(env: &Env) -> bool {
    env.keys().all(|name| reproduced(name))
        && LOCATIONS
            .iter()
            .all(|name| env.get(*name).is_none_or(|path| absolute(path)))
        && env
            .get("GIT_CONFIG_NOSYSTEM")
            .is_none_or(|value| ["0", "1", "true", "false"].contains(&value.as_str()))
        && same_windows_home(env)
}

/// Whether gix gives git's answer with the compared variable `name` set.
/// Home, locale and time zone variables only have to match. Of the `GIT_*`
/// ones, those that move the repository, add configuration gix does not
/// read (`GIT_CONFIG_PARAMETERS`), or make git trace to stderr are not here.
fn reproduced(name: &str) -> bool {
    const GIT: [&str; 14] = [
        // Configuration files, which gix finds as git does.
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        // Only for commands that write, prompt, page or lock.
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "GIT_COMMITTER_DATE",
        "GIT_EDITOR",
        "GIT_PAGER",
        "GIT_ASKPASS",
        "GIT_TERMINAL_PROMPT",
        "GIT_OPTIONAL_LOCKS",
    ];
    !name.starts_with("GIT_") || GIT.contains(&name)
}

/// Variables that say where configuration files are. A relative path, or an
/// empty one, would be taken from the caller's directory by git and from
/// the daemon's by gix, so the same string is not the same file.
const LOCATIONS: [&str; 5] = [
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "HOME",
    "XDG_CONFIG_HOME",
    "USERPROFILE",
];

fn absolute(path: &str) -> bool {
    std::path::Path::new(path).is_absolute()
}

/// Without `HOME`, Git for Windows takes `HOMEDRIVE` and `HOMEPATH` for the
/// home directory and gix takes `USERPROFILE`. They must be the same
/// string, or neither be needed: a directory may tell `PROFILE` from
/// `Profile` (a case-sensitive share or directory).
fn same_windows_home(env: &Env) -> bool {
    if !cfg!(windows) || env.contains_key("HOME") {
        return true;
    }
    match (
        env.get("HOMEDRIVE"),
        env.get("HOMEPATH"),
        env.get("USERPROFILE"),
    ) {
        (None, None, _) => true,
        (Some(drive), Some(path), Some(profile)) => format!("{drive}{path}") == *profile,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> Env {
        vars.iter()
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect()
    }

    /// An absolute path on the platform the tests run on.
    const ROOT: &str = if cfg!(windows) { "C:\\cfg" } else { "/cfg" };

    #[test]
    fn git_variables_are_reproduced_only_when_listed() {
        for name in ["HOME", "TZ", "LC_ALL", "GIT_CONFIG_GLOBAL", "GIT_PAGER"] {
            assert!(reproduced(name), "{name}");
        }
        for name in [
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
            "GIT_TRACE",
            "GIT_TRACE2",
            "GIT_REPLACE_REF_BASE",
            "GIT_NO_REPLACE_OBJECTS",
            "GIT_SHALLOW_FILE",
        ] {
            assert!(!reproduced(name), "{name}");
        }
    }

    #[test]
    fn configuration_must_be_found_where_git_finds_it() {
        assert!(reproducible(&env(&[
            ("GIT_CONFIG_GLOBAL", ROOT),
            ("HOME", ROOT)
        ])));
        assert!(reproducible(&env(&[
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("HOME", ROOT)
        ])));
        for vars in [
            [("GIT_CONFIG_GLOBAL", "relative.cfg"), ("HOME", ROOT)],
            [("GIT_CONFIG_SYSTEM", "relative.cfg"), ("HOME", ROOT)],
            [("XDG_CONFIG_HOME", "rel"), ("HOME", ROOT)],
            [("HOME", "rel"), ("TZ", "UTC")],
            [("HOME", ""), ("TZ", "UTC")],
            [("GIT_CONFIG_NOSYSTEM", "bogus"), ("HOME", ROOT)],
            [("GIT_CONFIG_NOSYSTEM", ""), ("HOME", ROOT)],
            [("GIT_TRACE", "1"), ("HOME", ROOT)],
        ] {
            assert!(!reproducible(&env(&vars)), "{vars:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn without_home_the_windows_homes_must_agree() {
        let profile = ("USERPROFILE", "C:\\Users\\u");
        assert!(reproducible(&env(&[
            profile,
            ("HOMEDRIVE", "C:"),
            ("HOMEPATH", "\\Users\\u")
        ])));
        assert!(!reproducible(&env(&[
            profile,
            ("HOMEDRIVE", "C:"),
            ("HOMEPATH", "\\Users\\U")
        ])));
        assert!(!reproducible(&env(&[
            profile,
            ("HOMEDRIVE", "H:"),
            ("HOMEPATH", "\\")
        ])));
        assert!(reproducible(&env(&[
            profile,
            ("HOME", "C:\\elsewhere"),
            ("HOMEDRIVE", "H:"),
            ("HOMEPATH", "\\")
        ])));
    }
}
