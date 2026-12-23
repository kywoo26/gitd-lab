//! The test executable also stands in for git (including git.exe on Windows).

#![expect(clippy::unwrap_used, reason = "test helpers fail by panicking")]

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use gitd_proto::client::{self, Outcome};
use gitd_proto::env;
use gitd_proto::frame::Route;
use gitd_proto::request::Request;
use gitd_proto::socket::{self, Conn};
use testkit::{Fixture, Repo, assert_git_eq};

#[path = "common/binaries.rs"]
mod binaries;

const ARGS: &[&str] = &["rev-parse", "HEAD"];

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Ok(version) = std::env::var("FAKE_GIT_VERSION") {
        return fake_git(&args, &version);
    }
    // Nextest asks for the full list and the ignored list separately.
    if args.iter().any(|arg| arg == "--list") {
        if !args.iter().any(|arg| arg == "--ignored") {
            writeln!(io::stdout().lock(), "check_versions: test").unwrap();
        }
        return ExitCode::SUCCESS;
    }
    check_versions();
    ExitCode::SUCCESS
}

fn fake_git(args: &[String], version: &str) -> ExitCode {
    if args == ["--version"] {
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(std::env::var_os("FAKE_GIT_PROBES").unwrap())
            .unwrap();
        writeln!(log, "probe").unwrap();
        if version == "hang" {
            std::thread::sleep(Duration::from_secs(30));
        }
        let output = match version {
            "fail" | "hang" => "git version 2.56.0".to_owned(),
            "unreadable" => "no version here".to_owned(),
            _ => format!("git version {version}"),
        };
        writeln!(io::stdout().lock(), "{output}").unwrap();
        return ExitCode::from(u8::from(version == "fail"));
    }
    assert_eq!(args, ARGS);
    writeln!(io::stdout().lock(), "from fallback git").unwrap();
    writeln!(io::stderr().lock(), "fallback diagnostic").unwrap();
    ExitCode::from(23)
}

fn check_versions() {
    let binaries = binaries::get();
    let repo = Repo::new(Fixture::Clean).unwrap();
    let dir = repo.path().parent().unwrap();
    // A cargo-mutants copy can put the fixture beyond the Unix socket path limit.
    let sockets = tempfile::tempdir().unwrap();
    let bin = dir.join("bin");
    let empty = dir.join("empty");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&empty).unwrap();
    fs::copy(
        std::env::current_exe().unwrap(),
        bin.join(format!("git{}", std::env::consts::EXE_SUFFIX)),
    )
    .unwrap();
    let head = repo.git(ARGS).unwrap();
    assert!(head.status.success());

    for (index, (version, native)) in [
        (Some("2.43.0"), false),
        (Some("2.44.0"), true),
        (Some("2.56.1.windows.1"), true),
        (Some("unreadable"), false),
        (Some("fail"), false),
        (None, false),
        (Some("hang"), false),
    ]
    .into_iter()
    .enumerate()
    {
        let socket = if cfg!(windows) {
            PathBuf::from(format!(
                r"\\.\pipe\gitd-version-{}-{index}",
                std::process::id()
            ))
        } else {
            sockets.path().join(format!("gitd-{index}.sock"))
        };
        let probes = dir.join(format!("probes-{index}"));
        let command = |exe: &Path| {
            let mut cmd = repo.command(exe);
            cmd.env("PATH", if version.is_some() { &bin } else { &empty })
                .env("FAKE_GIT_VERSION", version.unwrap_or_default())
                .env("FAKE_GIT_PROBES", &probes)
                .env("GITD_SOCKET", &socket)
                .env("GITD_IDLE_MS", "10000")
                .env("GITD_RUN_GIT", "1")
                .env_remove("GITD_DISABLE");
            cmd
        };
        check_explain(command(&binaries.gitd), version, native);
        // Only the probes of the servers below are counted.
        let _ = fs::remove_file(&probes);
        let stdio = command(&binaries.gitd);
        let request = request(&stdio);
        let expected = native.then_some(head.stdout.as_slice());
        let stdio_time = check_stdio(stdio, &request, expected, version, &probes);

        let start = Instant::now();
        let mut daemon = command(&binaries.gitd).spawn().unwrap();
        let conn = connect(&socket);
        let reader = BufReader::new(&conn);
        check_route("socket", &conn, reader, &request, expected, version);
        let daemon_time = start.elapsed();
        drop(conn);
        assert!(
            daemon_time < Duration::from_secs(10),
            "daemon startup: {version:?}"
        );
        if version == Some("2.44.0") {
            writeln!(
                io::stdout().lock(),
                "First native response (stand-in git): stdio {stdio_time:?}, shared {daemon_time:?}"
            )
            .unwrap();
        }

        if !native {
            let called = command(&binaries.gitc)
                .env("GITC_FORCE_DAEMON", "1")
                .env_remove("GITC_PROBE_ROUTE")
                .args(ARGS)
                .output()
                .unwrap();
            if version.is_some() {
                let expected = command(Path::new("git")).args(ARGS).output().unwrap();
                assert_eq!(expected.status.code(), Some(23));
                assert_git_eq(("gitc", version), "fallback", ARGS, &expected, &called);
            } else {
                assert_eq!(called.status.code(), Some(255));
                assert_eq!(called.stdout, b"");
                assert!(called.stderr.starts_with(b"gitc: "));
            }
        }
        daemon.kill().unwrap();
        daemon.wait().unwrap();
        if version.is_some() {
            assert_eq!(
                fs::read_to_string(probes).unwrap().lines().count(),
                2,
                "{version:?}"
            );
        } else {
            assert!(!probes.exists());
        }
    }
}

fn check_explain(mut command: Command, version: Option<&str>, native: bool) {
    let explained = command.arg("explain").args(ARGS).output().unwrap();
    let reason = match version {
        _ if native => r#""native""#,
        Some("2.43.0") => r#""fallback","stage":"git-version","version":"2.43""#,
        _ => r#""fallback","stage":"git-version","version":null"#,
    };
    let line = format!("{{\"route\":{reason}}}\n");
    assert_eq!(explained.stdout, line.as_bytes(), "{version:?}");
}

fn request(command: &Command) -> Request {
    let mut vars: BTreeMap<_, _> = std::env::vars_os().collect();
    for (key, value) in command.get_envs() {
        vars.remove(key);
        if let Some(value) = value {
            vars.insert(key.to_owned(), value.to_owned());
        }
    }
    Request {
        cwd: command
            .get_current_dir()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned(),
        argv: ARGS.iter().map(|arg| (*arg).to_owned()).collect(),
        env: env::compared(vars),
    }
}

fn check_stdio(
    mut command: Command,
    request: &Request,
    expected: Option<&[u8]>,
    version: Option<&str>,
    probes: &Path,
) -> Duration {
    let start = Instant::now();
    let mut helper = command
        .arg("--stdio")
        .env_remove("GITD_RUN_GIT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to = helper.stdin.take().unwrap();
    let mut from = BufReader::new(helper.stdout.take().unwrap());
    let mut unsupported = request.clone();
    unsupported.argv = vec!["--version".into()];
    check_route("stdio", &mut to, &mut from, &unsupported, None, version);
    assert!(
        !probes.exists(),
        "unsupported request ran the version probe"
    );
    let mut mismatched = request.clone();
    mismatched.env = None;
    check_route("stdio", &mut to, &mut from, &mismatched, None, version);
    assert!(
        !probes.exists(),
        "environment mismatch ran the version probe"
    );
    check_route("stdio", &mut to, &mut from, request, expected, version);
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(10),
        "stdio startup: {version:?}"
    );
    check_route("stdio", to, from, request, expected, version);
    assert!(helper.wait().unwrap().success());
    elapsed
}

fn check_route(
    target: &str,
    mut to: impl Write,
    mut from: impl BufRead,
    request: &Request,
    expected: Option<&[u8]>,
    version: Option<&str>,
) {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let outcome = client::exchange(&mut to, &mut from, request, &mut stdout, &mut stderr).unwrap();
    let route = expected.map_or(Outcome::Fallback, |_| Outcome::Exit {
        code: 0,
        route: Route::Native,
    });
    assert_eq!(outcome, route, "{version:?}");
    if expected.is_some() {
        testkit::record_comparison(target, version, ARGS);
    }
    assert_eq!(stdout, expected.unwrap_or_default());
    assert_eq!(stderr, b"");
}

fn connect(socket: &Path) -> Conn {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match socket::connect(socket) {
            Ok(conn) => return conn,
            Err(error) => assert!(Instant::now() < deadline, "no daemon: {error}"),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
