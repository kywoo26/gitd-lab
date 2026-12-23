//! Starting git and preparing the native path once per serving process.

use std::io::{self, Read as _};
use std::process::{Child, Command, Stdio};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use process_wrap::std::{ChildWrapper, CommandWrap};

use crate::native::Reason;

// Both clients allow up to 10 seconds to connect to a new daemon.
const VERSION_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_VERSION_OUTPUT: u64 = 1024;
// A detached daemon would otherwise start a console host per child.
#[cfg(windows)]
const DETACHED_PROCESS: u32 = 0x0000_0008;

pub(crate) fn command() -> Command {
    // Same executable lookup as gitc's fallback.
    #[expect(
        clippy::disallowed_methods,
        reason = "The daemon only launches git here"
    )]
    let mut command = Command::new("git");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;

        command.creation_flags(DETACHED_PROCESS);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Only transport tests run Git on behalf of a request. Isolate each test
/// command before it can spawn children that inherit its output pipes.
pub(crate) fn spawn_test_git(
    request: &gitd_proto::request::Request,
) -> io::Result<Box<dyn ChildWrapper>> {
    let mut git = command();
    git.args(&request.argv).current_dir(&request.cwd);
    let mut git = CommandWrap::from(git);
    #[cfg(unix)]
    git.wrap(process_wrap::std::ProcessSession);
    #[cfg(windows)]
    git.wrap(process_wrap::std::CreationFlags(DETACHED_PROCESS))
        .wrap(process_wrap::std::JobObject);
    git.spawn()
}

/// Whether the native path may answer, found out once (`prepare_native`).
pub(crate) type Check = OnceLock<Result<(), Reason>>;

pub(crate) fn prepare_native() -> Result<(), Reason> {
    let version = installed_version();
    if version.is_none_or(|version| version < (2, 44)) {
        return Err(Reason::GitVersion(version));
    }
    // Prime gix's process-wide path caches before opening any repository.
    // Unknown Git layouts may run Git and MSYS path conversion here.
    let _ = gix::path::env::installation_config();
    let _ = gix::path::env::system_prefix();
    Ok(())
}

fn installed_version() -> Option<(u32, u32)> {
    let probe = command().arg("--version").stderr(Stdio::null()).spawn();
    let mut child = probe.ok()?;
    if let Some(bytes) = version_output(&mut child) {
        return parse_version(&bytes);
    }
    // A completed child has already been reaped by try_wait. On failure,
    // stop the probe and let reaping finish without delaying fallback.
    if child.try_wait().is_ok_and(|status| status.is_none()) {
        let _ = child.kill();
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
    None
}

fn version_output(child: &mut Child) -> Option<Vec<u8>> {
    let deadline = Instant::now() + VERSION_TIMEOUT;
    let stdout = child.stdout.take()?;
    let (send, receive) = mpsc::channel();
    thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stdout.take(MAX_VERSION_OUTPUT + 1).read_to_end(&mut bytes);
            let _ = send.send(result.map(|_| bytes));
        })
        .ok()?;
    let bytes = receive
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .ok()?
        .ok()?;
    if u64::try_from(bytes.len()).ok()? > MAX_VERSION_OUTPUT {
        return None;
    }
    loop {
        if let Some(status) = child.try_wait().ok()? {
            return status.success().then_some(bytes);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn parse_version(output: &[u8]) -> Option<(u32, u32)> {
    let first_line = output.split(|&byte| byte == b'\n').next()?;
    let line = std::str::from_utf8(first_line).ok()?;
    let mut parts = line.strip_prefix("git version ")?.splitn(3, '.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.split(['.', '-', ' ', '\r']).next()?;
    patch.parse::<u32>().ok()?;
    Some((major, minor))
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn checks_the_version_on_the_first_line() {
        let cases = [
            ("git version 2.43.0", Some((2, 43))),
            ("git version 2.44.0", Some((2, 44))),
            ("git version 2.56.1.windows.1\r\n", Some((2, 56))),
            ("git version 2.39.5 (Apple Git-154)", Some((2, 39))),
            ("git version 2.45.0-rc1", Some((2, 45))),
            ("git version 2.44.0\nextra line\n", Some((2, 44))),
            ("junk\ngit version 2.44.0\n", None),
            ("git version 3.0.0", Some((3, 0))),
            ("", None),
            ("git version 2.forty-four.0", None),
            ("git version 2.44.x", None),
            ("git version 2.44", None),
        ];
        for (output, version) in cases {
            assert_eq!(parse_version(output.as_bytes()), version, "{output:?}");
        }
    }
}
