//! `gitc <git arguments...>`: a thin stand-in for `git`.
//!
//! What the daemon answers in-process goes to the daemon. Everything else
//! becomes the real git right here, because a detour through the daemon would
//! cost a second process.

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use gitd::protocol::{self, Request};
use gitd::socket::{self, Conn};

/// Set to `1` to send everything to the daemon. For tests and benchmarks.
const FORCE_ENV: &str = "GITC_FORCE_DAEMON";
/// Exit code for failures of `gitc` itself.
const EXIT_FAILURE: i32 = 255;
/// How long a freshly started daemon gets to open its socket.
const DAEMON_START_TIMEOUT: Duration = Duration::from_secs(10);

fn main() {
    let code = run().unwrap_or_else(|error| {
        let _ = writeln!(io::stderr().lock(), "gitc: {error}");
        EXIT_FAILURE
    });
    std::process::exit(code);
}

fn run() -> io::Result<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    match daemon_request(&args) {
        Some(request) => via_daemon(&request),
        None => run_git(&args),
    }
}

/// The request to send to the daemon, or `None` if this call is for real git.
fn daemon_request(raw: &[OsString]) -> Option<Request> {
    // The request is JSON, so arguments that are not Unicode stay with git.
    let argv = raw.iter().map(|arg| arg.to_str().map(str::to_owned));
    let argv = argv.collect::<Option<Vec<_>>>()?;
    let forced = std::env::var_os(FORCE_ENV).is_some_and(|value| value == "1");
    // The daemon does not see this process's environment.
    let env_matters = || std::env::vars_os().any(|(key, _)| changes_repo(&key.to_string_lossy()));
    if !forced && (!gitd::is_native(&argv) || env_matters()) {
        return None;
    }
    let cwd = std::env::current_dir().ok()?.into_os_string();
    let cwd = cwd.into_string().ok()?;
    Some(Request { cwd, argv })
}

/// Whether an environment variable changes which repository or configuration
/// git uses.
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
    // Windows environment names ignore case.
    let key = key.to_ascii_uppercase();
    key.starts_with("GIT_CONFIG") || KEYS.contains(&key.as_str())
}

fn via_daemon(request: &Request) -> io::Result<i32> {
    let path = socket::path()?;
    let conn = if let Ok(conn) = socket::connect(&path) {
        conn
    } else {
        spawn_daemon()?;
        connect_started(&path)?
    };
    let (mut stdout, mut stderr) = (io::stdout().lock(), io::stderr().lock());
    let (code, _route) = protocol::roundtrip(&conn, request, &mut stdout, &mut stderr)?;
    Ok(code)
}

fn connect_started(path: &Path) -> io::Result<Conn> {
    let deadline = Instant::now() + DAEMON_START_TIMEOUT;
    loop {
        match socket::connect(path) {
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            result => return result,
        }
    }
}

/// `gitd` is installed next to `gitc`.
fn daemon_exe() -> io::Result<PathBuf> {
    let name = format!("gitd{}", std::env::consts::EXE_SUFFIX);
    Ok(std::env::current_exe()?.with_file_name(name))
}

/// Starts the daemon so that it outlives this process and holds on to
/// nothing of the caller: not its stdio (the caller's reader would never see
/// the end of output), not its terminal's Ctrl-C, not its directory.
#[cfg(unix)]
fn spawn_daemon() -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    use std::process::Stdio;

    let mut command = Command::new(daemon_exe()?);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    command.stderr(Stdio::null()).current_dir("/");
    command.process_group(0).spawn().map(drop)
}

/// As on Unix. `std::process::Command` hands every inheritable handle to the
/// child, and the stdio handles of a process whose output is being captured
/// are inheritable, so this calls `CreateProcess` with inheritance off. The
/// daemon gets a hidden console of its own, which the git processes it starts
/// share instead of each opening a window.
#[cfg(windows)]
fn spawn_daemon() -> io::Result<()> {
    use winsafe::{CreateProcess, STARTUPINFO, co::CREATE};

    let exe = daemon_exe()?;
    let dir = exe.parent().and_then(Path::to_str);
    let exe = exe.to_str();
    let exe = exe.ok_or_else(|| io::Error::other("the path of gitd is not Unicode"))?;
    let command_line = format!("\"{exe}\"");
    let mut startup = STARTUPINFO::default();
    let started = CreateProcess(
        Some(exe),
        Some(&command_line),
        None,
        None,
        false,
        CREATE::NO_WINDOW,
        &[],
        dir,
        &mut startup,
    );
    started.map(drop).map_err(io::Error::other)
}

/// Becomes the real git.
#[cfg(unix)]
fn run_git(args: &[OsString]) -> io::Result<i32> {
    use std::os::unix::process::CommandExt as _;
    Err(Command::new("git").args(args).exec())
}

/// Windows has no exec: run the real git, wait, and pass its exit code on.
#[cfg(windows)]
fn run_git(args: &[OsString]) -> io::Result<i32> {
    let status = Command::new("git").args(args).status()?;
    Ok(status.code().unwrap_or(EXIT_FAILURE))
}

#[cfg(test)]
mod tests {
    use super::changes_repo;

    #[test]
    fn repo_changing_environment_is_recognized() {
        for key in [
            "GIT_DIR",
            "git_work_tree",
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
