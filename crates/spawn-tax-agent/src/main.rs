#[cfg(target_os = "linux")]
mod control;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::io::{self, Write as _};
    use std::{env, fs, path::Path, process::ExitCode};

    fn run() -> io::Result<()> {
        for name in ["LD_PRELOAD", "LD_AUDIT"] {
            if env::var_os(name).is_some() {
                return Err(io::Error::other(format!("{name} must be unset")));
            }
        }
        let args: Vec<_> = env::args_os().skip(1).collect();
        if let [operation, socket] = args.as_slice() {
            return control::send(operation, Path::new(socket));
        }
        let [socket, profile, log] = args.as_slice() else {
            return Err(io::Error::other(
                "usage: spawn-tax-agent <socket> <profile.toml> <log.jsonl> | --flush <socket> | --bump-generation <socket>",
            ));
        };
        let profile = spawn_tax_agent::profile::Profile::parse(&fs::read_to_string(profile)?)?;
        spawn_tax_agent::serve(Path::new(socket), profile, Path::new(log))
    }

    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr().lock(), "spawn-tax-agent: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {}
