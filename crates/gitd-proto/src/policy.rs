//! Whether a git call goes to the daemon at all. Every client follows these
//! rules before it connects.

/// `GITD_DISABLE=1`: do not connect to the daemon and do not start it.
pub const DISABLE_ENV: &str = "GITD_DISABLE";
/// `GITC_FORCE_DAEMON=1`: send everything to the daemon and fail if it cannot
/// be reached. For tests and benchmarks.
pub const FORCE_ENV: &str = "GITC_FORCE_DAEMON";

/// What a client does with one git call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Run the real git.
    Git,
    /// Ask the daemon; run the real git if the daemon cannot be reached.
    Daemon,
    /// Ask the daemon; fail if it cannot be reached.
    DaemonOrFail,
}

/// Whether the daemon answers `argv` (the arguments after `git`) in-process.
/// Nothing is answered in-process yet.
///
/// A client that is itself a process asks before it connects: a call the
/// daemon would not answer itself is cheaper to run directly.
pub fn is_native(_argv: &[String]) -> bool {
    false
}

/// Decides from the arguments and the caller's environment.
pub fn plan(argv: &[String], env: impl IntoIterator<Item = (String, String)>) -> Plan {
    let (mut disabled, mut forced, mut repo_env) = (false, false, false);
    for (key, value) in env {
        // Windows environment names ignore case.
        let key = key.to_ascii_uppercase();
        disabled |= key == DISABLE_ENV && value == "1";
        forced |= key == FORCE_ENV && value == "1";
        repo_env |= changes_repo(&key);
    }
    if disabled {
        Plan::Git
    } else if forced {
        Plan::DaemonOrFail
    } else if is_native(argv) && !repo_env {
        Plan::Daemon
    } else {
        Plan::Git
    }
}

/// Whether an environment variable (name in upper case) changes which
/// repository or configuration git uses. The daemon does not see the caller's
/// environment, so such a call stays with the caller.
fn changes_repo(key: &str) -> bool {
    const KEYS: [&str; 8] = [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_NAMESPACE",
        "GIT_CEILING_DIRECTORIES",
    ];
    key.starts_with("GIT_CONFIG") || KEYS.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_with(env: &[(&str, &str)]) -> Plan {
        let argv = ["status".to_owned()];
        let owned = |&(key, value): &(&str, &str)| (key.to_owned(), value.to_owned());
        plan(&argv, env.iter().map(owned))
    }

    #[test]
    fn switches_decide_in_order() {
        let cases: &[(&[(&str, &str)], Plan)] = &[
            (&[], Plan::Git),
            (&[("PATH", "/bin"), ("GIT_PAGER", "cat")], Plan::Git),
            (&[("GITC_FORCE_DAEMON", "1")], Plan::DaemonOrFail),
            (&[("GITC_FORCE_DAEMON", "0")], Plan::Git),
            // Forcing is for tests, which isolate git with GIT_CONFIG_*.
            (
                &[("GITC_FORCE_DAEMON", "1"), ("GIT_DIR", "x")],
                Plan::DaemonOrFail,
            ),
            // The off switch wins over everything.
            (
                &[("GITC_FORCE_DAEMON", "1"), ("GITD_DISABLE", "1")],
                Plan::Git,
            ),
            (
                &[("gitd_disable", "1"), ("GITC_FORCE_DAEMON", "1")],
                Plan::Git,
            ),
            (
                &[("GITD_DISABLE", ""), ("GITC_FORCE_DAEMON", "1")],
                Plan::DaemonOrFail,
            ),
        ];
        for (env, expected) in cases {
            assert_eq!(plan_with(env), *expected, "{env:?}");
        }
    }

    #[test]
    fn repo_changing_environment_is_recognized() {
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_COUNT",
        ] {
            assert!(changes_repo(key), "{key}");
        }
        for key in ["GIT_PAGER", "GIT_ASKPASS", "PATH", "GITC_FORCE_DAEMON"] {
            assert!(!changes_repo(key), "{key}");
        }
    }
}
