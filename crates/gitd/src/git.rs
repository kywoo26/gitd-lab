//! Starting git and preparing the native path once per serving process.

use std::io::{self, Read as _};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use process_wrap::std::{ChildWrapper, CommandWrap};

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

pub(crate) fn prepare_native() -> bool {
    if !supports_native() {
        return false;
    }
    // Prime gix's process-wide path caches before opening any repository.
    // Unknown Git layouts may run Git and MSYS path conversion here.
    let _ = gix::path::env::installation_config();
    let _ = gix::path::env::system_prefix();
    true
}

fn supports_native() -> bool {
    let Ok(mut child) = command().arg("--version").stderr(Stdio::null()).spawn() else {
        return false;
    };
    if let Some(bytes) = version_output(&mut child) {
        return supported_version(&bytes);
    }
    // A completed child has already been reaped by try_wait. On failure,
    // stop the probe and let reaping finish without delaying fallback.
    if child.try_wait().is_ok_and(|status| status.is_none()) {
        let _ = child.kill();
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
    false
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

fn supported_version(output: &[u8]) -> bool {
    let first_line = output
        .split(|&byte| byte == b'\n')
        .next()
        .unwrap_or_default();
    let Ok(line) = std::str::from_utf8(first_line) else {
        return false;
    };
    let Some(version) = line.strip_prefix("git version ") else {
        return false;
    };
    let mut parts = version.splitn(3, '.');
    let numbers = (|| {
        let major: u32 = parts.next()?.parse().ok()?;
        let minor: u32 = parts.next()?.parse().ok()?;
        let patch = parts.next()?.split(['.', '-', ' ', '\r']).next()?;
        patch.parse::<u32>().ok()?;
        Some((major, minor))
    })();
    numbers.is_some_and(|version| version >= (2, 44))
}

#[cfg(test)]
mod tests {
    use super::supported_version;

    #[test]
    fn checks_the_version_on_the_first_line() {
        let cases = [
            ("git version 2.43.0", false),
            ("git version 2.44.0", true),
            ("git version 2.56.1.windows.1\r\n", true),
            ("git version 2.39.5 (Apple Git-154)", false),
            ("git version 2.45.0-rc1", true),
            ("git version 2.44.0\nextra line\n", true),
            ("junk\ngit version 2.44.0\n", false),
            ("git version 3.0.0", true),
            ("", false),
            ("git version 2.forty-four.0", false),
            ("git version 2.44.x", false),
            ("git version 2.44", false),
        ];
        for (output, supported) in cases {
            assert_eq!(
                supported_version(output.as_bytes()),
                supported,
                "{output:?}"
            );
        }
    }
}
