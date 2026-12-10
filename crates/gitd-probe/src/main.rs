use std::{env, io, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if env::args_os().skip(1).eq(["--noop"]) {
        return Ok(());
    }
    let mut args = env::args_os().skip(1);
    let mut dir = None;
    let mut out = PathBuf::from("gitd-probe.json");
    let mut quick = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--quick") => quick = true,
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
    gitd_probe::run(&dir.unwrap_or_else(env::temp_dir), &out, quick)
}
