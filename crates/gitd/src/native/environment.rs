//! Which caller variables must match, and whether the resulting environment
//! lets gix find and read the same configuration git does.

use gitd_proto::env::{Env, PWD};

/// The caller still sends all `GIT_*` variables. These five are only read
/// when Git connects over SSH (`connect.c`) or prompts for input
/// (`prompt.c`). The native forms neither connect nor prompt. `open`
/// excludes repositories that could fetch missing objects during a read.
fn irrelevant_to_local_reads(name: &str) -> bool {
    matches!(
        name,
        "GIT_ASKPASS" | "GIT_TERMINAL_PROMPT" | "GIT_SSH" | "GIT_SSH_COMMAND" | "GIT_SSH_VARIANT"
    )
}

/// The variables that are not the same for a local read. `PWD` is not one to
/// compare: it says where the caller is, and `include_condition` looks at it.
pub(super) fn different(caller: &Env, daemon: &Env) -> Vec<String> {
    let only_daemon = daemon.keys().filter(|name| !caller.contains_key(*name));
    let names = caller.keys().chain(only_daemon);
    names
        .filter(|name| !irrelevant_to_local_reads(name) && *name != PWD)
        .filter(|name| caller.get(*name) != daemon.get(*name))
        .cloned()
        .collect()
}

/// The variables in the compared part of the daemon's environment that gix
/// may not follow as git does, with `HOME` if git has no home directory:
/// gix then asks the system for one and reads its files. There must be none.
/// Every caller variable outside the local read exceptions must match this
/// environment.
pub(super) fn not_reproducible(env: &Env) -> Vec<String> {
    let same_home = same_windows_home(env);
    let followed = |name: &str, value: &str| {
        reproduced(name)
            && (!LOCATIONS.contains(&name) || absolute(value))
            && (name != "GIT_CONFIG_NOSYSTEM" || ["0", "1", "true", "false"].contains(&value))
            && (same_home || !["HOMEDRIVE", "HOMEPATH", "USERPROFILE"].contains(&name))
    };
    let home = env.contains_key("HOME") || cfg!(windows) && env.contains_key("USERPROFILE");
    env.iter()
        .filter(|(name, value)| !followed(name, value))
        .map(|(name, _)| name.clone())
        .chain((!home).then(|| "HOME".into()))
        .collect()
}

/// Whether gix gives git's answer with the compared variable `name` set.
/// Home, locale and time zone variables only have to match. Of the `GIT_*`
/// ones, those that move the repository, add configuration gix does not
/// read (`GIT_CONFIG_PARAMETERS`), or make git trace to stderr are not here.
fn reproduced(name: &str) -> bool {
    const GIT: [&str; 12] = [
        // Configuration files, which gix finds as git does.
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_SYSTEM",
        "GIT_CONFIG_NOSYSTEM",
        // Only for commands that write, page or lock.
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_AUTHOR_DATE",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
        "GIT_COMMITTER_DATE",
        "GIT_EDITOR",
        "GIT_PAGER",
        "GIT_OPTIONAL_LOCKS",
    ];
    !name.starts_with("GIT_") || GIT.contains(&name) || irrelevant_to_local_reads(name)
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

    fn reproducible(env: &Env) -> bool {
        not_reproducible(env).is_empty()
    }

    /// An absolute path on the platform the tests run on.
    const ROOT: &str = if cfg!(windows) { "C:\\cfg" } else { "/cfg" };

    #[test]
    fn git_variables_are_reproduced_only_when_listed() {
        for name in [
            "HOME",
            "TZ",
            "LC_ALL",
            "GIT_CONFIG_GLOBAL",
            "GIT_PAGER",
            "GIT_SSH_COMMAND",
        ] {
            assert!(reproduced(name), "{name}");
        }
        for name in [
            "GIT_DIR",
            "GIT_CONFIG_PARAMETERS",
            "GIT_CONFIG_COUNT",
            "GIT_TRACE",
            "GIT_TRACE2",
            "GIT_SSH_UNKNOWN",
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

    #[test]
    fn git_must_have_a_home() {
        assert_eq!(
            not_reproducible(&env(&[("XDG_CONFIG_HOME", ROOT)])),
            ["HOME"]
        );
        let profile = env(&[("USERPROFILE", ROOT)]);
        assert_eq!(reproducible(&profile), cfg!(windows));
    }

    #[test]
    fn the_name_of_the_directory_is_not_compared() {
        let caller = env(&[("HOME", ROOT), ("PWD", ROOT)]);
        assert_eq!(different(&caller, &env(&[("TZ", "UTC")])), ["HOME", "TZ"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pwd_is_sent_where_git_may_match_it() {
        use std::ffi::OsStr;
        use std::os::unix::{ffi::OsStrExt as _, fs::symlink};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("repo/sub")).unwrap();
        symlink("repo", root.join("alias")).unwrap();
        symlink("repo", root.join(OsStr::from_bytes(b"\xff"))).unwrap();
        // The last one a request cannot carry: the call is left to git.
        for (pwd, sent) in [
            (&b"repo/sub"[..], Some(false)),
            (b"repo", Some(false)),
            (b"/", Some(false)),
            (b"alias/sub", Some(true)),
            (b"alias", Some(true)),
            (b"repo/../repo", Some(true)),
            (b"alias/missing", Some(false)),
            (b"other", Some(false)),
            (b"\xff", None),
        ] {
            let name = root.join(OsStr::from_bytes(pwd));
            let vars = [("PWD".into(), name.into_os_string())];
            let env = gitd_proto::env::for_request(vars, root.join("repo/sub").to_str().unwrap());
            assert_eq!(env.map(|env| env.contains_key(PWD)), sent, "{pwd:?}");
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
