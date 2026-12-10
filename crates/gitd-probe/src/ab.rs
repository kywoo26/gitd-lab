use std::{
    env,
    fs::File,
    io,
    path::{Path, PathBuf},
    time::Instant,
};

use serde_json::json;

use crate::{
    ab_repo,
    ab_report::{self, LOOPS, Sample},
    ab_transport::{self as transport, Helper, command},
    process,
};

pub(crate) fn executable(name: &str, override_path: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let path = match override_path {
        Some(path) => path.to_owned(),
        None => env::current_exe()?.with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX)),
    };
    path.is_file().then(|| path.canonicalize()).transpose()
}

fn required<T>(value: Option<T>) -> io::Result<T> {
    value.ok_or_else(|| io::Error::other("measurement input unavailable"))
}

pub fn run(
    repo: &Path,
    dir: &Path,
    out: &Path,
    daemon_override: Option<&Path>,
    client_override: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    ab_repo::check_environment()?;
    let git =
        process::path_command("git").ok_or_else(|| io::Error::other("git missing from PATH"))?;
    // Keep Git for Windows' launcher path rather than resolving it to the actual exe.
    let git = std::path::absolute(git)?;
    let actual = process::actual_git(&git);
    let dir = dir.canonicalize()?;
    let (repo, calls, metadata) = ab_repo::inspect(&git, repo, &dir, out)?;
    let scratch = tempfile::tempdir_in(dir)?;
    let daemon_exe = executable("gitd", daemon_override)?;
    let client_exe = executable("gitc", client_override)?;
    let mut unique = Vec::new();
    let forms: Vec<_> = calls
        .iter()
        .map(|args| {
            unique
                .iter()
                .position(|other| *other == args)
                .unwrap_or_else(|| {
                    unique.push(args);
                    unique.len() - 1
                })
        })
        .collect();
    let daemon = daemon_exe
        .as_deref()
        .filter(|_| client_exe.is_some())
        .map(|exe| transport::daemon(exe, scratch.path()))
        .transpose()?;
    let client = client_exe.as_deref().zip(daemon.as_ref());
    let mut helper = None;
    let mut measured = [
        Some(&git),
        actual.as_ref(),
        client_exe.as_ref().filter(|_| client.is_some()),
        daemon_exe.as_ref(),
    ]
    .map(|exe| exe.map(|_| Vec::with_capacity(calls.len() * LOOPS)));
    for round in 0..LOOPS {
        for offset in 0..measured.len() {
            let method = (round + offset) % measured.len();
            let Some(samples) = &mut measured[method] else {
                continue;
            };
            for args in &calls {
                let start = Instant::now();
                let (reply, route) = match method {
                    0 => (transport::run(command(&git, &repo).args(args))?, "git"),
                    1 => (
                        transport::run(command(required(actual.as_ref())?, &repo).args(args))?,
                        "git",
                    ),
                    2 => {
                        let (exe, (_, pipe)) = required(client)?;
                        transport::gitc(exe, &repo, args, pipe)?
                    }
                    _ => {
                        let request = required(transport::request(&repo, args.clone()))?;
                        if helper.is_none() {
                            helper = Some(Helper::start(
                                required(daemon_exe.as_ref())?,
                                scratch.path(),
                            )?);
                        }
                        required(helper.as_mut())?.call(&request, &git, &repo)?
                    }
                };
                samples.push(Sample {
                    ns: start.elapsed().as_nanos(),
                    route,
                    reply,
                });
            }
        }
    }
    drop(helper);
    drop(daemon);
    scratch.close()?;

    let baseline = required(measured[0].as_deref())?;
    let methods = ab_report::table(
        &mut io::stdout().lock(),
        &metadata,
        &forms,
        baseline,
        ["PATH git", "actual git", "gitc", "stdio helper"],
        measured.each_ref().map(Option::as_deref),
    )?;
    serde_json::to_writer_pretty(
        File::create_new(out)?,
        &json!({
            "environment": metadata, "calls_per_loop": calls.len(), "methods": methods,
        }),
    )?;
    Ok(())
}
