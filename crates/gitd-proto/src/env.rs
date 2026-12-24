//! The part of the caller's environment that can change what git prints.
//! A client sends it with each request; the daemon checks that the variables
//! relevant to the in-process answer match its own environment.
//! The list is in `docs/PROTOCOL.md`, section 3.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;

/// Variable names and values, as sent in a request's `env`.
pub type Env = BTreeMap<String, String>;

/// Variables compared by their whole name: where configuration is found
/// (git also falls back to the Windows profile variables for its home), the
/// time zone, and the language.
const NAMES: [&str; 8] = [
    "HOME",
    "XDG_CONFIG_HOME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "TZ",
    "LANG",
    "LANGUAGE",
];
/// Every variable whose name starts with one of these is compared too.
const PREFIXES: [&str; 2] = ["GIT_", "LC_"];

/// Whether the variable `name` is part of the compared environment. On
/// Windows, where names ignore case, `name` is in upper case.
pub fn is_compared(name: &str) -> bool {
    NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// The compared part of `vars`. `None` if a compared variable is not
/// Unicode: a request is JSON and could not carry it faithfully.
///
/// Windows ignores case in names, so there they are put in upper case.
/// Elsewhere `git_dir` is not `GIT_DIR` and names stay as they are.
pub fn compared(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Option<Env> {
    let mut env = Env::new();
    for (name, value) in vars {
        let name = match name.into_string() {
            Ok(name) if cfg!(windows) => name.to_ascii_uppercase(),
            Ok(name) => name,
            Err(name) => {
                let lossy = name.to_string_lossy().to_ascii_uppercase();
                if is_compared(&lossy) {
                    return None;
                }
                continue;
            }
        };
        if is_compared(&name) {
            env.insert(name, value.into_string().ok()?);
        }
    }
    Some(env)
}

/// The caller's name for its directory. A request has it only where git may
/// take it for the name of the repository (`for_request`), and no daemon
/// compares it with its own.
pub const PWD: &str = "PWD";

/// The `env` of a request from `cwd`, the real path of this process's
/// directory: the compared part of `vars`, and `PWD` if it is another name of
/// `cwd` or of a directory above it. git matches `includeIf "gitdir:…"` with
/// that name too, except on Windows. `None` as in `compared`.
pub fn for_request(vars: impl IntoIterator<Item = (OsString, OsString)>, cwd: &str) -> Option<Env> {
    let vars: Vec<_> = vars.into_iter().collect();
    let pwd = vars.iter().find(|(name, _)| name == PWD);
    let pwd = pwd.map(|(_, value)| value.clone());
    let mut env = compared(vars)?;
    if let Some(pwd) = pwd.filter(|pwd| cfg!(unix) && another_name(pwd, cwd)) {
        env.insert(PWD.into(), pwd.into_string().ok()?);
    }
    Some(env)
}

/// Most callers' `PWD` is `cwd` as it is, which costs no system call.
fn another_name(pwd: &OsStr, cwd: &str) -> bool {
    let below = pwd.to_str().and_then(|pwd| cwd.strip_prefix(pwd));
    if below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/')) {
        return false;
    }
    std::fs::canonicalize(pwd)
        .is_ok_and(|real| real.as_os_str() != pwd && Path::new(cwd).starts_with(real))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        let pairs = pairs
            .iter()
            .map(|&(name, value)| (name.into(), value.into()));
        pairs.collect()
    }

    #[test]
    fn only_the_listed_variables_are_compared() {
        for name in [
            "HOME",
            "TZ",
            "LANG",
            "LC_ALL",
            "LC_TIME",
            "GIT_DIR",
            "GIT_CONFIG_GLOBAL",
        ] {
            assert!(is_compared(name), "{name}");
        }
        for name in ["PATH", "GITD_SOCKET", "GITC_FORCE_DAEMON", "HOMEX", "LCX"] {
            assert!(!is_compared(name), "{name}");
        }
        let env = compared(vars(&[("PATH", "/bin"), ("TZ", "UTC"), ("LANG", "")]));
        let expected = Env::from([("LANG".into(), String::new()), ("TZ".into(), "UTC".into())]);
        assert_eq!(env, Some(expected), "an empty value is still a value");
    }

    #[test]
    fn names_ignore_case_on_windows_only() {
        let env = compared(vars(&[("git_dir", "x")])).unwrap();
        let expected = cfg!(windows).then(|| ("GIT_DIR".to_owned(), "x".to_owned()));
        assert_eq!(env.into_iter().next(), expected);
    }

    #[cfg(unix)]
    #[test]
    fn a_compared_variable_that_is_not_unicode_cannot_be_sent() {
        use std::os::unix::ffi::OsStringExt as _;

        let bad = || OsString::from_vec(vec![0xff]);
        assert_eq!(compared([("TZ".into(), bad())]), None);
        let mut name = b"GIT_".to_vec();
        name.push(0xff);
        assert_eq!(compared([(OsString::from_vec(name), "x".into())]), None);
        // Variables that are not compared do not matter.
        assert_eq!(compared([("PATH".into(), bad())]), Some(Env::new()));
        assert_eq!(compared([(bad(), "x".into())]), Some(Env::new()));
    }
}
