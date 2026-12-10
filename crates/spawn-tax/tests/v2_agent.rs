#![cfg(target_os = "linux")]
#![expect(
    clippy::expect_used,
    reason = "fixture helpers fail the integration test on setup or protocol errors"
)]

use std::ffi::{CString, OsString};
use std::fs::{self, FileTimes};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use spawn_tax_wire::{Body, MAX_RESPONSE, Request, Status, decode_response, encode_request};

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        // Keep path short so <dir>/a.sock fits inside sockaddr_un::sun_path (108 bytes).
        let dir = std::env::temp_dir().join(format!("st2-{}-{label}-{n}", std::process::id()));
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

struct Artifacts {
    shim: PathBuf,
    agent: PathBuf,
}

fn artifacts() -> &'static Artifacts {
    static BUILT: OnceLock<Artifacts> = OnceLock::new();
    BUILT.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
        let mut cmd = Command::new(cargo);
        cmd.env_remove("LD_PRELOAD").env_remove("LD_AUDIT").args([
            "build",
            "-p",
            "spawn-tax",
            "--lib",
            "-p",
            "spawn-tax-agent",
            "--bin",
            "spawn-tax-agent",
            "--locked",
            "--message-format=json",
        ]);
        if !cfg!(debug_assertions) {
            cmd.arg("--release");
        }
        let out = cmd.output().expect("cargo build");
        assert!(
            out.status.success(),
            "cargo build failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).expect("utf8 json");
        let mut shim = None;
        let mut agent = None;
        for line in stdout.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v["reason"] != "compiler-artifact" {
                continue;
            }
            let Some(kind) = v["target"]["kind"].as_array() else {
                continue;
            };
            let Some(file) = v["filenames"][0].as_str() else {
                continue;
            };
            if kind.iter().any(|k| k == "cdylib") {
                shim = Some(PathBuf::from(file));
            } else if v["target"]["name"] == "spawn-tax-agent" && kind.iter().any(|k| k == "bin") {
                agent = Some(PathBuf::from(file));
            }
        }
        Artifacts {
            shim: shim.expect("libspawn_tax.so artifact"),
            agent: agent.expect("spawn-tax-agent artifact"),
        }
    })
}

struct Agent {
    _dir: TempDir,
    sock: PathBuf,
    log: PathBuf,
    child: Child,
}

impl Agent {
    fn start(label: &str, profile: &str) -> Self {
        let dir = TempDir::new(label).expect("temp dir");
        let profile_path = dir.path().join("p.toml");
        let sock = dir.path().join("a.sock");
        let log = dir.path().join("log.jsonl");
        fs::write(&profile_path, profile).expect("write profile");
        let mut child = Command::new(&artifacts().agent)
            .env_remove("LD_PRELOAD")
            .env_remove("LD_AUDIT")
            .args([&sock, &profile_path, &log])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn agent");
        let stdout = child.stdout.take().expect("agent stdout");
        let mut ready = String::new();
        BufReader::new(stdout)
            .read_line(&mut ready)
            .expect("read ready line");
        assert_eq!(ready, format!("ready {}\n", sock.display()));
        Self {
            _dir: dir,
            sock,
            log,
            child,
        }
    }

    fn sock(&self) -> &Path {
        &self.sock
    }

    fn finish(mut self) -> Vec<Value> {
        send_flush(&self.sock);
        let status = self.child.wait().expect("wait agent");
        assert!(status.success(), "agent exited with {status}");
        assert!(!self.sock.exists(), "socket should be removed after FLUSH");
        fs::read_to_string(&self.log)
            .expect("read log.jsonl")
            .lines()
            .map(|line| serde_json::from_str(line).expect("json line"))
            .collect()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn send_flush(sock: &Path) {
    let c_path = CString::new(sock.as_os_str().as_bytes()).expect("sock cstr");
    // SAFETY: AF_UNIX + SOCK_SEQPACKET creates a valid local socket fd.
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0, "socket failed: {}", io::Error::last_os_error());

    // SAFETY: All-zero initialization is valid for libc::sockaddr_un.
    let mut addr: libc::sockaddr_un = unsafe { core::mem::zeroed() };
    #[expect(
        clippy::cast_possible_truncation,
        reason = "AF_UNIX fits in sa_family_t"
    )]
    {
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    }
    let bytes = c_path.as_bytes_with_nul();
    assert!(bytes.len() <= addr.sun_path.len());
    for (dst, &src) in addr.sun_path.iter_mut().zip(bytes.iter()) {
        *dst = src.cast_signed();
    }
    let addr_len =
        libc::socklen_t::try_from(core::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len())
            .expect("addr_len");
    // SAFETY: fd is an open AF_UNIX socket and addr points to addr_len initialized bytes.
    let rc = unsafe { libc::connect(fd, (&raw const addr).cast::<libc::sockaddr>(), addr_len) };
    assert_eq!(rc, 0, "connect failed: {}", io::Error::last_os_error());

    let mut req = [0_u8; 32];
    let len = encode_request(
        Request {
            seq: 1,
            tid: 1,
            body: Body::Flush,
        },
        &mut req,
    )
    .expect("encode flush");
    // SAFETY: fd is connected and req[..len] is initialized.
    let sent = unsafe { libc::send(fd, req.as_ptr().cast(), len, 0) };
    assert_eq!(sent, isize::try_from(len).expect("len"));

    let mut resp_buf = [0_u8; MAX_RESPONSE];
    // SAFETY: fd is connected and resp_buf is writable for MAX_RESPONSE bytes.
    let recvd = unsafe { libc::recv(fd, resp_buf.as_mut_ptr().cast(), resp_buf.len(), 0) };
    assert!(recvd > 0, "recv failed: {}", io::Error::last_os_error());
    let resp = decode_response(&resp_buf[..recvd.cast_unsigned()]).expect("decode flush resp");
    assert_eq!(resp.seq, 1);
    assert_eq!(resp.status, Status::Ok);

    // SAFETY: fd was opened above and is no longer needed.
    unsafe { libc::close(fd) };
}

fn with_v2<'a>(cmd: &'a mut Command, sock: &Path) -> &'a mut Command {
    cmd.env("LD_PRELOAD", &artifacts().shim)
        .env("SPAWN_TAX_AGENT", sock)
}

fn copy_user_true(dir: &Path, name: &str) -> PathBuf {
    let dst = dir.join(name);
    fs::copy("/bin/true", &dst).expect("copy /bin/true");
    fs::set_permissions(&dst, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
    dst
}

#[test]
fn t1_same_exe_first_run_misses_second_hits() {
    const UNTRUSTED_MS: u64 = 200;
    let work = TempDir::new("t1").expect("work dir");
    let exe = copy_user_true(work.path(), "app");
    let agent = Agent::start(
        "t1",
        &format!("workers = 2\nuntrusted_image_ms = {UNTRUSTED_MS}\nscan_mbps = 0\n"),
    );

    let t1 = Instant::now();
    assert!(
        with_v2(&mut Command::new(&exe), agent.sock())
            .status()
            .expect("run 1")
            .success()
    );
    let d1 = t1.elapsed();

    let t2 = Instant::now();
    assert!(
        with_v2(&mut Command::new(&exe), agent.sock())
            .status()
            .expect("run 2")
            .success()
    );
    let d2 = t2.elapsed();

    let min_gap = Duration::from_millis((UNTRUSTED_MS * 8) / 10);
    assert!(
        d1 >= d2 + min_gap,
        "expected first run ({d1:?}) >= second run ({d2:?}) + {min_gap:?}"
    );

    let log = agent.finish();
    let proc_starts: Vec<&Value> = log.iter().filter(|r| r["kind"] == "PROC_START").collect();
    assert_eq!(proc_starts.len(), 2, "proc_starts={proc_starts:?}");
    assert_eq!(proc_starts[0]["hit"], false);
    assert_eq!(proc_starts[0]["trusted"], false);
    assert_eq!(proc_starts[1]["hit"], true);

    let p1 = proc_starts[0]["pid"].as_i64().expect("pid1");
    let p2 = proc_starts[1]["pid"].as_i64().expect("pid2");
    let imgs1: Vec<&Value> = log
        .iter()
        .filter(|r| r["kind"] == "IMAGE" && r["pid"] == p1)
        .collect();
    let imgs2: Vec<&Value> = log
        .iter()
        .filter(|r| r["kind"] == "IMAGE" && r["pid"] == p2)
        .collect();
    assert!(!imgs1.is_empty(), "expected initial images for pid1");
    assert!(!imgs2.is_empty(), "expected initial images for pid2");
    assert!(imgs1.iter().any(|r| r["hit"] == false));
    assert!(imgs2.iter().all(|r| r["hit"] == true), "imgs2={imgs2:?}");
    assert!(
        !log.iter()
            .filter(|r| r["kind"] == "IMAGE")
            .any(|r| r["path"]
                .as_str()
                .is_some_and(|p| p.contains("libspawn_tax"))),
        "shim itself should be excluded from IMAGE events"
    );
}

#[test]
fn t2_rewrite_touch_miss_rename_hit() {
    let work = TempDir::new("t2").expect("work dir");
    let exe = copy_user_true(work.path(), "app");
    let renamed = work.path().join("app-renamed");
    let agent = Agent::start("t2", "workers = 2\nscan_mbps = 0\n");

    let run_once = |path: &Path| {
        assert!(
            with_v2(&mut Command::new(path), agent.sock())
                .status()
                .expect("run exe")
                .success()
        );
    };

    // 1: cold miss -> 2: warm hit
    run_once(&exe);
    run_once(&exe);

    // 3: append 1 byte -> miss -> 4: hit
    let mut f = fs::OpenOptions::new()
        .append(true)
        .open(&exe)
        .expect("open append");
    f.write_all(&[0]).expect("append byte");
    drop(f);
    run_once(&exe);
    run_once(&exe);

    // 5: mtime change (touch) -> miss -> 6: hit
    let f = fs::File::options()
        .write(true)
        .open(&exe)
        .expect("open for times");
    f.set_times(
        FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
    )
    .expect("set mtime");
    drop(f);
    run_once(&exe);
    run_once(&exe);

    // 7: rename preserves (dev, ino, size, mtime) -> hit
    fs::rename(&exe, &renamed).expect("rename");
    run_once(&renamed);

    let log = agent.finish();
    let hits: Vec<bool> = log
        .iter()
        .filter(|r| r["kind"] == "PROC_START")
        .map(|r| r["hit"].as_bool().expect("hit bool"))
        .collect();
    assert_eq!(hits, vec![false, true, false, true, false, true, true]);
}

#[test]
fn t3_two_workers_queue_eight_processes() {
    const S_MS: u64 = 150;

    let work2 = TempDir::new("t3-w2").expect("work2");
    let exes2: Vec<PathBuf> = (0..8)
        .map(|i| copy_user_true(work2.path(), &format!("app-{i}")))
        .collect();
    let agent2 = Agent::start(
        "t3-w2",
        &format!("workers = 2\nuntrusted_image_ms = {S_MS}\nscan_mbps = 0\n"),
    );

    let start2 = Instant::now();
    let handles2: Vec<_> = exes2
        .iter()
        .map(|exe| {
            let exe = exe.clone();
            let sock = agent2.sock().to_owned();
            thread::spawn(move || {
                assert!(
                    with_v2(&mut Command::new(&exe), &sock)
                        .status()
                        .expect("run")
                        .success()
                );
            })
        })
        .collect();
    for h in handles2 {
        h.join().expect("join");
    }
    let elapsed2 = start2.elapsed();
    let log2 = agent2.finish();

    let mut waits: Vec<u64> = log2
        .iter()
        .filter(|r| r["kind"] == "PROC_START")
        .map(|r| r["queue_wait_us"].as_u64().expect("queue_wait_us"))
        .collect();
    waits.sort_unstable();
    assert_eq!(waits.len(), 8, "waits={waits:?}");
    let half_s_us = (S_MS * 1000) / 2;
    assert!(
        waits.iter().filter(|&&w| w >= half_s_us).count() >= 6,
        "expected >= 6 queued >= {half_s_us}us, got {waits:?}"
    );
    assert!(
        elapsed2 >= Duration::from_millis(3 * S_MS)
            && elapsed2 <= Duration::from_millis(5 * S_MS + 1000),
        "workers=2 elapsed={elapsed2:?}, waits={waits:?}"
    );

    // Repeat with workers=8 and 8 fresh binaries: should finish in ~S instead of ~4S.
    let work8 = TempDir::new("t3-w8").expect("work8");
    let exes8: Vec<PathBuf> = (0..8)
        .map(|i| copy_user_true(work8.path(), &format!("app-{i}")))
        .collect();
    let agent8 = Agent::start(
        "t3-w8",
        &format!("workers = 8\nuntrusted_image_ms = {S_MS}\nscan_mbps = 0\n"),
    );
    let start8 = Instant::now();
    let handles8: Vec<_> = exes8
        .iter()
        .map(|exe| {
            let exe = exe.clone();
            let sock = agent8.sock().to_owned();
            thread::spawn(move || {
                assert!(
                    with_v2(&mut Command::new(&exe), &sock)
                        .status()
                        .expect("run")
                        .success()
                );
            })
        })
        .collect();
    for h in handles8 {
        h.join().expect("join");
    }
    let elapsed8 = start8.elapsed();
    let _ = agent8.finish();
    assert!(
        elapsed8 < Duration::from_millis(3 * S_MS),
        "workers=8 should be much faster than workers=2 ({elapsed8:?} vs {elapsed2:?})"
    );
}

#[test]
fn t7_fail_open_without_agent() {
    let work = TempDir::new("t7").expect("work dir");
    let dead_sock = work.path().join("missing.sock");
    let log = work.path().join("shim.log");

    let out = with_v2(&mut Command::new("/bin/true"), &dead_sock)
        .env("SPAWN_TAX_LOG", &log)
        .output()
        .expect("run /bin/true");
    assert!(out.status.success());
    assert!(out.stderr.is_empty(), "stderr={:?}", out.stderr);

    let text = fs::read_to_string(&log).expect("read shim.log");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "log={text:?}");
    assert!(lines[0].starts_with("P "));
    let parts: Vec<&str> = lines[1]
        .strip_prefix("O ")
        .expect("O line")
        .split(' ')
        .collect();
    assert_eq!(parts.len(), 10, "expected 10 v2 fields in {lines:?}");
    let unavailable: u64 = parts[9].parse().expect("agent_unavailable");
    assert!(unavailable > 0, "parts={parts:?}");
}

#[test]
fn dlopen_reports_dynamically_loaded_image() {
    if let Some(plugin_path) = std::env::var_os("SPAWN_TAX_DLOPEN_PLUGIN") {
        let c_path = CString::new(plugin_path.as_bytes()).expect("cstr");
        // SAFETY: c_path is a valid NUL-terminated path to a test shared library.
        let handle = unsafe { libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW) };
        assert!(!handle.is_null(), "dlopen failed");
        // SAFETY: handle was just returned by dlopen.
        unsafe { libc::dlclose(handle) };
        return;
    }

    let work = TempDir::new("dlopen").expect("work dir");
    let plugin_src = work.path().join("plugin.rs");
    let plugin_so = work.path().join("libst_plugin.so");
    fs::write(
        &plugin_src,
        "#[unsafe(no_mangle)] pub extern \"C\" fn st_plugin_id() -> i32 { 7 }\n",
    )
    .expect("write plugin.rs");
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
    let compiled = Command::new(rustc)
        .args(["--crate-type", "cdylib", "--edition", "2024"])
        .arg(&plugin_src)
        .arg("-o")
        .arg(&plugin_so)
        .output()
        .expect("compile plugin");
    assert!(
        compiled.status.success(),
        "rustc plugin failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let agent = Agent::start("dlopen", "workers = 2\nscan_mbps = 0\n");
    let status = with_v2(
        &mut Command::new(std::env::current_exe().expect("current_exe")),
        agent.sock(),
    )
    .args([
        "--exact",
        "dlopen_reports_dynamically_loaded_image",
        "--nocapture",
    ])
    .env("SPAWN_TAX_DLOPEN_PLUGIN", &plugin_so)
    .status()
    .expect("run child");
    assert!(status.success());

    let log = agent.finish();
    let plugin_str = plugin_so.to_string_lossy();
    let plugin_rows: Vec<&Value> = log
        .iter()
        .filter(|r| {
            r["kind"] == "IMAGE" && r["path"].as_str().is_some_and(|p| p == plugin_str.as_ref())
        })
        .collect();
    assert_eq!(plugin_rows.len(), 1, "plugin_rows={plugin_rows:?}");
    assert_eq!(plugin_rows[0]["hit"], false);
}
