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
    ab_transport::{self as transport, Helper, Reply, command},
    process,
};

pub(crate) fn executable(name: &str, override_path: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let path = match override_path {
        Some(path) => path.to_owned(),
        None => env::current_exe()?.with_file_name(format!("{name}{}", env::consts::EXE_SUFFIX)),
    };
    path.is_file().then(|| path.canonicalize()).transpose()
}

fn measure(
    calls: &[Vec<String>],
    mut call: impl FnMut(&[String]) -> io::Result<(Reply, &'static str)>,
) -> io::Result<Vec<Sample>> {
    calls
        .iter()
        .cycle()
        .take(calls.len() * LOOPS)
        .map(|args| {
            let start = Instant::now();
            let (reply, route) = call(args)?;
            Ok(Sample {
                ns: start.elapsed().as_nanos(),
                route,
                reply,
            })
        })
        .collect()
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
    let direct =
        |exe, args: &[String]| Ok((transport::run(command(exe, &repo).args(args))?, "git"));
    let path = measure(&calls, |args| direct(&git, args))?;
    let real = actual
        .as_deref()
        .map(|exe| measure(&calls, |args| direct(exe, args)))
        .transpose()?;
    let daemon = daemon_exe
        .as_deref()
        .filter(|_| client_exe.is_some())
        .map(|exe| transport::daemon(exe, scratch.path()))
        .transpose()?;
    let client = client_exe
        .as_deref()
        .zip(daemon.as_ref())
        .map(|(exe, (_, pipe))| measure(&calls, |args| transport::gitc(exe, &repo, args, pipe)))
        .transpose()?;
    let helper = daemon_exe
        .as_deref()
        .map(|exe| {
            let mut helper = None;
            measure(&calls, |args| {
                let request = transport::request(&repo, args.to_vec())
                    .ok_or_else(|| io::Error::other("cannot encode helper request"))?;
                if helper.is_none() {
                    helper = Some(Helper::start(exe, scratch.path())?);
                }
                helper
                    .as_mut()
                    .ok_or_else(|| io::Error::other("helper unavailable"))?
                    .call(&request, &git, &repo)
            })
        })
        .transpose()?;
    drop(daemon);
    scratch.close()?;

    let methods = ab_report::table(
        &mut io::stdout().lock(),
        &metadata,
        &forms,
        &path,
        [
            ("PATH git", Some(path.as_slice())),
            ("actual git", real.as_deref()),
            ("gitc", client.as_deref()),
            ("stdio helper", helper.as_deref()),
        ],
    )?;
    serde_json::to_writer_pretty(
        File::create_new(out)?,
        &json!({
            "environment": metadata, "calls_per_loop": calls.len(), "methods": methods,
        }),
    )?;
    Ok(())
}
