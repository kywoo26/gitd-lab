use std::{env, io, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args_os().skip(1).eq(["--noop"]) {
        return Ok(());
    }
    let mut args = env::args_os().skip(1).peekable();
    if args.next_if(|arg| arg == "ab").is_some() {
        return ab(args);
    }
    let calibrate = args.next_if(|arg| arg == "calibrate").is_some();
    let mut daemon = None;
    let mut dir = None;
    let mut out = PathBuf::from(if calibrate {
        "gitd-probe-calibrate.json"
    } else {
        "gitd-probe.json"
    });
    let mut quick = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--quick") => quick = true,
            Some("--gitd") if calibrate => {
                daemon = Some(PathBuf::from(
                    args.next()
                        .ok_or(io::Error::other("missing path argument"))?,
                ));
            }
            Some("--dir" | "--out") => {
                let path = args
                    .next()
                    .ok_or(io::Error::other("missing path argument"))?;
                if arg == "--dir" {
                    dir = Some(path.into());
                } else {
                    out = path.into();
                }
            }
            _ => {
                return Err(io::Error::other(
                    "usage: gitd-probe [--dir PATH] [--out FILE] [--quick]",
                )
                .into());
            }
        }
    }
    let dir = dir.unwrap_or_else(env::temp_dir);
    if calibrate {
        return gitd_probe::calibrate::run(&dir, &out, quick, daemon.as_deref());
    }
    gitd_probe::run(&dir, &out, quick)
}

fn ab(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut repo, mut dir, mut out, mut daemon, mut client) = (None, None, None, None, None);
    while let Some(arg) = args.next() {
        let slot = match arg.to_str() {
            Some("--repo") => &mut repo,
            Some("--dir") => &mut dir,
            Some("--out") => &mut out,
            Some("--gitd") => &mut daemon,
            Some("--gitc") => &mut client,
            _ => return Err(io::Error::other("usage: gitd-probe ab --repo PATH [--dir PATH] [--out FILE] [--gitd PATH] [--gitc PATH]").into()),
        };
        *slot = Some(PathBuf::from(
            args.next()
                .ok_or(io::Error::other("missing path argument"))?,
        ));
    }
    let repo = repo.ok_or(io::Error::other("ab requires --repo"))?;
    gitd_probe::ab::run(
        &repo,
        &dir.unwrap_or_else(env::temp_dir),
        &out.unwrap_or_else(|| "gitd-probe-ab.json".into()),
        daemon.as_deref(),
        client.as_deref(),
    )
}

fn ab(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (mut repo, mut dir, mut out, mut daemon, mut client) = (None, None, None, None, None);
    while let Some(arg) = args.next() {
        let slot = match arg.to_str() {
            Some("--repo") => &mut repo,
            Some("--dir") => &mut dir,
            Some("--out") => &mut out,
            Some("--gitd") => &mut daemon,
            Some("--gitc") => &mut client,
            _ => return Err(io::Error::other("usage: gitd-probe ab --repo PATH [--dir PATH] [--out FILE] [--gitd PATH] [--gitc PATH]").into()),
        };
        *slot = Some(PathBuf::from(
            args.next()
                .ok_or(io::Error::other("missing path argument"))?,
        ));
    }
    let repo = repo.ok_or(io::Error::other("ab requires --repo"))?;
    gitd_probe::ab::run(
        &repo,
        &dir.unwrap_or_else(env::temp_dir),
        &out.unwrap_or_else(|| "gitd-probe-ab.json".into()),
        daemon.as_deref(),
        client.as_deref(),
    )
}
