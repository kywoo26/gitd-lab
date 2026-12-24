use std::{
    env,
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use gitd_proto::{
    client::{self, Outcome},
    frame::Route,
    request::Request,
    socket,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply(pub Option<i32>, pub Vec<u8>, pub Vec<u8>);

pub(crate) fn command(exe: &Path, cwd: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null());
    command
}

pub(crate) fn run(command: &mut Command) -> io::Result<Reply> {
    let out = command.output()?;
    Ok(Reply(out.status.code(), out.stdout, out.stderr))
}

pub(crate) fn gitc(
    exe: &Path,
    repo: &Path,
    args: &[String],
    pipe: &Path,
) -> io::Result<(Reply, &'static str)> {
    let mut reply = run(command(exe, repo)
        .args(args)
        .env(socket::SOCKET_ENV, pipe)
        .env("GITC_PROBE_ROUTE", "1")
        .env_remove("GITC_FORCE_DAEMON"))?;
    for (route, marker) in [
        ("git", &b"gitc-probe: git\n"[..]),
        ("fallback", &b"gitc-probe: fallback\n"[..]),
    ] {
        if reply.2.starts_with(marker) {
            reply.2.drain(..marker.len());
            return Ok((reply, route));
        }
    }
    for (route, marker) in [
        ("native", &b"gitc-probe: native\n"[..]),
        ("git", &b"gitc-probe: daemon git\n"[..]),
    ] {
        if reply.2.ends_with(marker) {
            reply.2.truncate(reply.2.len() - marker.len());
            return Ok((reply, route));
        }
    }
    Ok((reply, "unknown"))
}

pub(crate) struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub(crate) fn daemon(exe: &Path, scratch: &Path) -> io::Result<(OwnedChild, PathBuf)> {
    let pipe = if cfg!(windows) {
        PathBuf::from(format!(
            r"\\.\pipe\gitd-probe-{}-{}",
            std::process::id(),
            scratch
                .file_name()
                .ok_or_else(|| io::Error::other("missing scratch name"))?
                .to_string_lossy()
        ))
    } else {
        scratch.join("d.sock")
    };
    let mut child = OwnedChild(
        command(exe, scratch)
            .env(socket::SOCKET_ENV, &pipe)
            .env("GITD_IDLE_MS", "600000")
            .env_remove("GITD_RUN_GIT")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while let Err(error) = socket::connect_verified(&pipe) {
        if child.0.try_wait()?.is_some()
            || Instant::now() >= deadline
            || error.kind() == io::ErrorKind::PermissionDenied
        {
            return Err(error);
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok((child, pipe))
}

pub(crate) struct Helper {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    _child: OwnedChild,
}

impl Helper {
    pub(crate) fn start(exe: &Path, scratch: &Path) -> io::Result<Self> {
        let mut child = OwnedChild(
            command(exe, scratch)
                .arg("--stdio")
                .env_remove("GITD_RUN_GIT")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?,
        );
        let missing = || io::Error::other("missing helper pipe");
        Ok(Self {
            input: child.0.stdin.take().ok_or_else(missing)?,
            output: BufReader::new(child.0.stdout.take().ok_or_else(missing)?),
            _child: child,
        })
    }

    pub(crate) fn call(
        &mut self,
        request: &Request,
        git: &Path,
        repo: &Path,
    ) -> io::Result<(Reply, &'static str)> {
        let mut reply = Reply(None, Vec::new(), Vec::new());
        let outcome = exchange(&mut self.input, &mut self.output, request, &mut reply)?;
        match outcome {
            Outcome::Exit { code, route } => {
                reply.0 = Some(code);
                Ok((
                    reply,
                    match route {
                        Route::Native => "native",
                        Route::Git => "git",
                    },
                ))
            }
            Outcome::Fallback | Outcome::Refused(_) => {
                Ok((run(command(git, repo).args(&request.argv))?, "fallback"))
            }
        }
    }
}

pub(crate) fn request(repo: &Path, argv: Vec<String>) -> Option<Request> {
    let cwd = repo.to_str()?.to_owned();
    let env = gitd_proto::env::for_request(env::vars_os(), &cwd)?;
    let mut request = Request {
        cwd,
        argv,
        env: Some(env),
    };
    request
        .env
        .as_mut()?
        .insert("GIT_OPTIONAL_LOCKS".into(), "0".into());
    Some(request)
}

pub(crate) fn exchange(
    writer: &mut impl Write,
    reader: &mut impl BufRead,
    request: &Request,
    reply: &mut Reply,
) -> io::Result<Outcome> {
    client::exchange(writer, reader, request, &mut reply.1, &mut reply.2)
        .map_err(|failure| failure.error)
}
