#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("spawn-tax-{}-{label}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ParsedLog {
    procs: Vec<(u32, String)>,
    opens: Vec<(u32, u64)>,
}

fn try_shim_path() -> Result<&'static Path, String> {
    static SHIM: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let res = SHIM.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let mut cmd = Command::new(cargo);
        cmd.args([
            "build",
            "-p",
            "spawn-tax",
            "--lib",
            "--locked",
            "--message-format=json",
        ]);
        if !cfg!(debug_assertions) {
            cmd.arg("--release");
        }
        let out = cmd.output().map_err(|e| format!("build cdylib: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "cargo build failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        let stdout = String::from_utf8(out.stdout).map_err(|e| format!("json utf8: {e}"))?;
        let path = stdout
            .lines()
            .filter(|l| l.contains("\"compiler-artifact\"") && l.contains("\"cdylib\""))
            .find_map(|l| {
                let start = l.find("\"filenames\":[\"")? + "\"filenames\":[\"".len();
                let rest = l.get(start..)?;
                rest.get(..rest.find('"')?)
            })
            .ok_or_else(|| "libspawn_tax.so missing in cargo json".to_string())?;
        let so = PathBuf::from(path);
        so.exists()
            .then_some(so)
            .ok_or_else(|| "built cdylib missing".to_string())
    });
    res.as_deref().map_err(Clone::clone)
}

fn with_shim<'a>(
    cmd: &'a mut Command,
    so: &Path,
    proc_ms: &str,
    open_us: &str,
    log: &Path,
) -> &'a mut Command {
    cmd.env("LD_PRELOAD", so)
        .env("SPAWN_TAX_PROC_MS", proc_ms)
        .env("SPAWN_TAX_OPEN_US", open_us)
        .env("SPAWN_TAX_LOG", log)
}

fn parse_log(log_path: &Path) -> Result<ParsedLog, String> {
    let text = fs::read_to_string(log_path).map_err(|e| format!("read log: {e}"))?;
    let (mut procs, mut opens) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let parts: Vec<&str> = line.splitn(3, ' ').collect();
        match parts.as_slice() {
            ["P", pid, exe] if !exe.is_empty() => {
                procs.push((
                    pid.parse().map_err(|e| format!("pid: {e}"))?,
                    (*exe).to_string(),
                ));
            }
            ["O", pid, count] => opens.push((
                pid.parse().map_err(|e| format!("pid: {e}"))?,
                count.parse().map_err(|e| format!("count: {e}"))?,
            )),
            _ => return Err(format!("unexpected log line: {line:?}")),
        }
    }
    Ok(ParsedLog { procs, opens })
}

fn run_git(repo: &Path, args: &[&str], preload: Option<(&Path, &Path)>) -> io::Result<Output> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_PAGER", "cat")
        .env("LC_ALL", "C");
    if let Some((so, log)) = preload {
        with_shim(&mut cmd, so, "10", "100", log);
    }
    cmd.output()
}

#[test]
fn true_n_times_logs_and_delays() {
    const N: usize = 5;
    let dir = TempDir::new("true-n").expect("temp dir");
    let log = dir.path().join("tax.log");
    let so = try_shim_path().expect("shim");

    let start = Instant::now();
    for _ in 0..N {
        let mut cmd = Command::new("/bin/true");
        assert!(
            with_shim(&mut cmd, so, "40", "0", &log)
                .status()
                .expect("true")
                .success()
        );
    }
    let elapsed = start.elapsed();
    // Default ±20% jitter on 5 * 40ms gives >= 160ms injected delay.
    assert!(
        elapsed >= Duration::from_millis(150) && elapsed < Duration::from_secs(5),
        "{elapsed:?}"
    );

    let parsed = parse_log(&log).expect("parse");
    assert_eq!(parsed.procs.len(), N);
    assert_eq!(parsed.opens.len(), N);
    let p_pids: Vec<u32> = parsed.procs.iter().map(|(pid, _)| *pid).collect();
    let o_pids: Vec<u32> = parsed.opens.iter().map(|(pid, _)| *pid).collect();
    assert_eq!(p_pids, o_pids);
}

#[test]
fn shim_log_open_is_not_counted_or_delayed() {
    let dir = TempDir::new("log-self").expect("temp dir");
    let log = dir.path().join("tax.log");
    let so = try_shim_path().expect("shim");

    let start = Instant::now();
    let mut cmd = Command::new("/bin/true");
    cmd.env("LC_ALL", "C");
    assert!(
        with_shim(&mut cmd, so, "0", "500000", &log)
            .status()
            .expect("true")
            .success()
    );
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(400),
        "log open delayed: {elapsed:?}"
    );

    let parsed = parse_log(&log).expect("parse");
    assert_eq!(parsed.procs.len(), 1);
    assert_eq!(parsed.opens, vec![(parsed.procs[0].0, 0)]);
}

#[test]
fn git_status_matches_without_shim() {
    let dir = TempDir::new("git").expect("temp dir");
    let repo = dir.path().join("repo");
    fs::create_dir_all(&repo).expect("repo dir");
    for args in [
        ["init", "-b", "main"].as_slice(),
        ["config", "user.name", "T"].as_slice(),
        ["config", "user.email", "t@e.com"].as_slice(),
    ] {
        assert!(
            run_git(&repo, args, None)
                .expect("git init")
                .status
                .success()
        );
    }
    fs::write(repo.join("a.txt"), "hello\n").expect("write");
    assert!(
        run_git(&repo, &["add", "a.txt"], None)
            .expect("add")
            .status
            .success()
    );
    assert!(
        run_git(&repo, &["commit", "-m", "init"], None)
            .expect("commit")
            .status
            .success()
    );
    fs::write(repo.join("a.txt"), "world\n").expect("modify");
    fs::write(repo.join("b.txt"), "new\n").expect("untracked");

    let so = try_shim_path().expect("shim");
    for (idx, args) in [
        ["status"].as_slice(),
        ["status", "--porcelain=v2", "-b"].as_slice(),
    ]
    .into_iter()
    .enumerate()
    {
        let log = dir.path().join(format!("git-{idx}.log"));
        let base = run_git(&repo, args, None).expect("baseline");
        let shim = run_git(&repo, args, Some((so, &log))).expect("shimmed");
        assert_eq!(
            (base.status.code(), base.stdout, base.stderr),
            (shim.status.code(), shim.stdout, shim.stderr)
        );

        let parsed = parse_log(&log).expect("parse");
        assert_ne!(parsed.procs.len(), 0);
        assert!(parsed.opens.iter().any(|(_, count)| *count > 0));
    }
}

#[test]
fn open_delay_and_count_with_cat() {
    const M: usize = 30;
    let dir = TempDir::new("cat").expect("temp dir");
    let files: Vec<PathBuf> = (0..M)
        .map(|i| {
            let p = dir.path().join(format!("f-{i}.txt"));
            fs::write(&p, b"x").expect("write");
            p
        })
        .collect();
    let so = try_shim_path().expect("shim");
    let (base_log, delay_log) = (dir.path().join("base.log"), dir.path().join("delay.log"));

    let t0 = Instant::now();
    let mut base_cmd = Command::new("/usr/bin/cat");
    base_cmd
        .args(&files)
        .env("LC_ALL", "C")
        .env("SPAWN_TAX_JITTER_PCT", "0");
    let base_out = with_shim(&mut base_cmd, so, "0", "0", &base_log)
        .output()
        .expect("cat base");
    let base_elapsed = t0.elapsed();
    assert!(base_out.status.success());

    let t1 = Instant::now();
    let mut delay_cmd = Command::new("/usr/bin/cat");
    delay_cmd
        .args(&files)
        .env("LC_ALL", "C")
        .env("SPAWN_TAX_JITTER_PCT", "0");
    let delay_out = with_shim(&mut delay_cmd, so, "0", "6000", &delay_log)
        .output()
        .expect("cat delay");
    let delay_elapsed = t1.elapsed();
    assert!(delay_out.status.success());
    assert_eq!(delay_out.stdout, vec![b'x'; M]);
    assert!(
        delay_elapsed >= Duration::from_millis(170),
        "{delay_elapsed:?} vs {base_elapsed:?}"
    );
    assert!(
        delay_elapsed >= base_elapsed + Duration::from_millis(80),
        "{delay_elapsed:?} vs {base_elapsed:?}"
    );

    let parsed = parse_log(&delay_log).expect("parse");
    assert_eq!(parsed.procs.len(), 1);
    assert_eq!(parsed.opens.len(), 1);
    assert!(parsed.opens[0].1 >= M as u64, "opens={:?}", parsed.opens);
}

#[test]
fn create_mode_and_errno_preserved() {
    if let Some(child_dir) = std::env::var_os("SPAWN_TAX_CHILD_DIR") {
        let dir = PathBuf::from(child_dir);
        let _f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("created.txt"))
            .expect("create");
        let err = OpenOptions::new()
            .read(true)
            .open(dir.join("missing.txt"))
            .expect_err("missing");
        assert_eq!(err.kind(), ErrorKind::NotFound);
        return;
    }
    let dir = TempDir::new("mode-errno").expect("temp dir");
    let log = dir.path().join("child.log");
    let so = try_shim_path().expect("shim");
    let mut cmd = Command::new(std::env::current_exe().expect("current_exe"));
    cmd.args(["--exact", "create_mode_and_errno_preserved", "--nocapture"])
        .env("SPAWN_TAX_CHILD_DIR", dir.path());
    assert!(
        with_shim(&mut cmd, so, "0", "100", &log)
            .status()
            .expect("child")
            .success()
    );

    let mode = fs::metadata(dir.path().join("created.txt"))
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let parsed = parse_log(&log).expect("parse");
    assert_eq!(parsed.procs.len(), 1);
    assert!(parsed.opens.len() == 1 && parsed.opens[0].1 >= 2);
}
