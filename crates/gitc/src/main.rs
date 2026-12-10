//! `gitc <git arguments...>`: a thin stand-in for `git`.
//!
//! What the daemon answers in-process goes to the daemon. Everything else
//! becomes the real git right here, because a detour through the daemon would
//! cost a second process.

mod git;

use std::ffi::OsString;
use std::io::{self, BufReader, Write as _};

use gitd_proto::client::{self, Outcome};
use gitd_proto::policy::{self, Plan};
use gitd_proto::request::Request;
use gitd_proto::{launch, socket};

/// Exit code for failures of `gitc` itself.
const EXIT_FAILURE: i32 = 255;

fn main() {
    let code = run().unwrap_or_else(|error| {
        let _ = writeln!(io::stderr().lock(), "gitc: {error}");
        EXIT_FAILURE
    });
    std::process::exit(code);
}

fn run() -> io::Result<i32> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some((request, plan)) = daemon_request(&args) else {
        return git::run(&args);
    };
    let before_connect = std::time::Instant::now();
    let conn = match launch::connect_or_start(&socket::path()?) {
        Ok(conn) => conn,
        Err(error) if plan == Plan::DaemonOrFail => return Err(error),
        Err(_) => return git::run(&args),
    };
    let connect = before_connect.elapsed();
    let (mut stdout, mut stderr) = (io::stdout().lock(), io::stderr().lock());
    let mut from_daemon = BufReader::new(&conn);
    let start = std::time::Instant::now();
    let outcome = client::exchange(
        &mut &conn,
        &mut from_daemon,
        &request,
        &mut stdout,
        &mut stderr,
    )?;
    let request = start.elapsed();
    let start = std::time::Instant::now();
    drop(conn);
    let close = start.elapsed();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    writeln!(
        stderr,
        "pipe-gitc {:.6} {:.6} {:.6}",
        ms(connect),
        ms(request),
        ms(close)
    )?;
    match outcome {
        Outcome::Exit { code, .. } => Ok(code),
        Outcome::Fallback | Outcome::Refused(_) => git::run(&args),
    }
}

/// The request for the daemon, or `None` if this call is for the real git.
fn daemon_request(raw: &[OsString]) -> Option<(Request, Plan)> {
    // A request is JSON, so arguments and paths that are not Unicode stay
    // with git.
    let argv = raw.iter().map(|arg| arg.to_str().map(str::to_owned));
    let argv = argv.collect::<Option<Vec<_>>>()?;
    let lossy = |text: OsString| text.to_string_lossy().into_owned();
    let env = std::env::vars_os().map(|(key, value)| (lossy(key), lossy(value)));
    let plan = policy::plan(&argv, env);
    if plan == Plan::Git {
        return None;
    }
    let cwd = std::env::current_dir().ok()?.into_os_string();
    let cwd = cwd.into_string().ok()?;
    Some((Request { cwd, argv }, plan))
}
