use std::{
    env, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    thread,
};

use crate::{report::Row, timed};

fn status(result: std::process::ExitStatus) -> io::Result<()> {
    if result.success() {
        Ok(())
    } else {
        Err(io::Error::other("probe child exited unsuccessfully"))
    }
}

pub(crate) fn series(name: &'static str, command: &mut Command, count: usize) -> io::Result<Row> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        timed(&mut samples, || status(command.status()?))?;
    }
    Ok(Row::new(name, samples))
}

pub(crate) fn batch(this: &Path, width: usize, samples: &mut Vec<u128>) -> io::Result<()> {
    let start = OnceLock::new();
    thread::scope(|scope| {
        let children: Vec<_> = (0..width)
            .map(|_| {
                thread::Builder::new().spawn_scoped(scope, || {
                    let mut command = Command::new(this);
                    command
                        .arg("--noop")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null());
                    start.wait();
                    status(command.status()?)
                })
            })
            .collect();
        timed(samples, || {
            start.get_or_init(|| ());
            let mut result = Ok(());
            for child in children {
                let waited = child.and_then(|child| {
                    child
                        .join()
                        .map_err(|_| io::Error::other("probe worker panicked"))?
                });
                result = result.and(waited);
            }
            result
        })
    })
}

pub(crate) fn query(program: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn path_command(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    let extensions = if cfg!(windows) {
        env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
    } else {
        String::new()
    };
    env::split_paths(&path)
        .flat_map(|dir| {
            extensions
                .split(';')
                .map(move |ext| dir.join(format!("{name}{ext}")))
        })
        .find(|path| path.is_file())
}

pub(crate) fn measure(
    this: &Path,
    count: usize,
    rows: &mut Vec<Row>,
) -> io::Result<Option<String>> {
    rows.push(series("self", Command::new(this).arg("--noop"), count)?);
    let mut samples = Vec::with_capacity(count);
    for _ in 0..count {
        batch(this, 4, &mut samples)?;
    }
    rows.push(Row::new("self x4 wall", samples));

    if cfg!(windows) {
        rows.push(series(
            "cmd",
            Command::new("cmd.exe").args(["/d", "/c", "exit"]),
            count,
        )?);
        if let Some(pwsh) = path_command("pwsh") {
            rows.push(series(
                "pwsh",
                Command::new(pwsh).args(["-NoProfile", "-Command", "exit"]),
                count,
            )?);
        }
    }
    let Some(git) = path_command("git") else {
        return Ok(None);
    };
    rows.push(series(
        "PATH git",
        Command::new(&git).arg("--version"),
        count,
    )?);
    if let Some(actual) = actual_git(&git) {
        rows.push(series(
            "actual git",
            Command::new(actual).arg("--version"),
            count,
        )?);
    }
    Ok(git_version(&git))
}

pub(crate) fn actual_git(git: &Path) -> Option<PathBuf> {
    let path = query(git, &["--exec-path"])?;
    let core = Path::new(&path);
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    [core.join(name), core.join("../../bin").join(name)]
        .into_iter()
        .find(|path| path.is_file())
}

pub(crate) fn git_version(git: &Path) -> Option<String> {
    query(git, &["--version"]).and_then(|value| {
        let token = value.strip_prefix("git version ")?;
        let numeric = token.replace(".windows.", ".");
        numeric
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| token.to_owned())
    })
}
