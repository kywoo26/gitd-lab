#![cfg(target_os = "linux")]
#![expect(
    clippy::expect_used,
    reason = "fixture helpers fail the integration test on setup or protocol errors"
)]

use std::ffi::{CString, OsString};
use std::fs::{self, File, FileTimes};
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{SocketAddr, TcpListener};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Barrier, OnceLock};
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

fn run_self_test(name: &str, sock: &Path, extra_env: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(std::env::current_exe().expect("current_exe"));
    with_v2(&mut cmd, sock).args(["--exact", name, "--nocapture"]);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("run self test child");
    assert!(
        out.status.success(),
        "{name} child failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn parse_result_line(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .find_map(|line| line.strip_prefix("RESULT "))
        .expect("missing RESULT line in child stdout")
        .to_owned()
}

fn write_all_raw(fd: libc::c_int, buf: &[u8]) {
    let mut off = 0;
    while off < buf.len() {
        // SAFETY: fd is an open writable file descriptor and slice is initialized.
        let n = unsafe { libc::write(fd, buf[off..].as_ptr().cast(), buf.len() - off) };
        assert!(n > 0, "write failed: {}", io::Error::last_os_error());
        off += n.cast_unsigned();
    }
}

fn child_t4(dir: &Path) {
    let payload = vec![b'A'; 1_048_576];
    let p_fd = CString::new(dir.join("file_fd.bin").as_os_str().as_bytes()).expect("p_fd");
    // SAFETY: p_fd is NUL-terminated; O_CREAT requires mode_t.
    let fd = unsafe {
        libc::open(
            p_fd.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
            0o644_u32,
        )
    };
    assert!(fd >= 0);
    write_all_raw(fd, &payload);
    let t0 = Instant::now();
    // SAFETY: fd is open.
    assert_eq!(unsafe { libc::close(fd) }, 0);
    let open_close_ms = t0.elapsed().as_millis();

    // SAFETY: p_fd is NUL-terminated.
    let rfd = unsafe { libc::open(p_fd.as_ptr(), libc::O_RDONLY) };
    assert!(rfd >= 0);
    // SAFETY: rfd is open.
    assert_eq!(unsafe { libc::close(rfd) }, 0);

    let p_stdio = CString::new(dir.join("file_stdio.bin").as_os_str().as_bytes()).expect("stdio");
    // SAFETY: p_stdio and c"wb" are valid NUL-terminated strings.
    let fp = unsafe { libc::fopen(p_stdio.as_ptr(), c"wb".as_ptr()) };
    assert!(!fp.is_null());
    // SAFETY: payload has 1_048_576 readable bytes and fp is open.
    let written = unsafe { libc::fwrite(payload.as_ptr().cast(), 1, payload.len(), fp) };
    assert_eq!(written, payload.len());
    let t1 = Instant::now();
    // SAFETY: fp is open.
    assert_eq!(unsafe { libc::fclose(fp) }, 0);
    let fopen_fclose_ms = t1.elapsed().as_millis();

    // SAFETY: p_stdio and c"rb" are valid NUL-terminated strings.
    let rfp = unsafe { libc::fopen(p_stdio.as_ptr(), c"rb".as_ptr()) };
    assert!(!rfp.is_null());
    // SAFETY: rfp is open.
    assert_eq!(unsafe { libc::fclose(rfp) }, 0);

    let _ = writeln!(
        io::stdout().lock(),
        "RESULT {open_close_ms} {fopen_fclose_ms}"
    );
}

#[test]
fn t4_write_close_on_close_and_on_next_open() {
    if let Some(dir) = std::env::var_os("SPAWN_TAX_T4_DIR") {
        child_t4(Path::new(&dir));
        return;
    }

    // Mode 1: write_scan = on_close
    let work1 = TempDir::new("t4-close").expect("work1");
    let agent1 = Agent::start(
        "t4-close",
        "workers = 2\nwrite_scan = 'on_close'\nscan_fixed_us = 60000\nscan_mbps = 20.0\n",
    );
    let out1 = run_self_test(
        "t4_write_close_on_close_and_on_next_open",
        agent1.sock(),
        &[("SPAWN_TAX_T4_DIR", work1.path())],
    );
    let times1: Vec<u128> = parse_result_line(&out1.stdout)
        .split_whitespace()
        .map(|s| s.parse().expect("ms"))
        .collect();
    assert_eq!(times1.len(), 2, "times1={times1:?}");
    assert!(
        times1[0] >= 40 && times1[1] >= 40,
        "on_close times={times1:?}"
    );
    let log1 = agent1.finish();
    for file in ["file_fd.bin", "file_stdio.bin"] {
        let target = work1.path().join(file);
        let s = target.to_string_lossy();
        let rows: Vec<&Value> = log1
            .iter()
            .filter(|r| r["path"].as_str() == Some(s.as_ref()))
            .collect();
        assert!(
            rows.iter().any(|r| r["kind"] == "CLOSE_WRITTEN"
                && r["bytes_read"] == 1_048_576
                && r["hit"] == false),
            "{file} rows={rows:?}"
        );
        let cw_idx = rows
            .iter()
            .position(|r| r["kind"] == "CLOSE_WRITTEN")
            .expect("cw idx");
        assert!(
            rows[cw_idx + 1..]
                .iter()
                .any(|r| r["kind"] == "OPEN" && r["hit"] == true),
            "reopen after CLOSE_WRITTEN should hit: {rows:?}"
        );
    }

    // Mode 2: write_scan = on_next_open
    let work2 = TempDir::new("t4-next").expect("work2");
    let agent2 = Agent::start(
        "t4-next",
        "workers = 2\nwrite_scan = 'on_next_open'\nscan_fixed_us = 60000\nscan_mbps = 20.0\n",
    );
    let out2 = run_self_test(
        "t4_write_close_on_close_and_on_next_open",
        agent2.sock(),
        &[("SPAWN_TAX_T4_DIR", work2.path())],
    );
    let times2: Vec<u128> = parse_result_line(&out2.stdout)
        .split_whitespace()
        .map(|s| s.parse().expect("ms"))
        .collect();
    assert_eq!(times2.len(), 2, "times2={times2:?}");
    assert!(
        times2[0] < 35
            && times2[1] < 35
            && times1[0] >= times2[0] * 3
            && times1[1] >= times2[1] * 3,
        "on_next_open close should be fast vs on_close: on_close={times1:?} on_next_open={times2:?}"
    );
    let log2 = agent2.finish();
    for file in ["file_fd.bin", "file_stdio.bin"] {
        let target = work2.path().join(file);
        let s = target.to_string_lossy();
        let opens: Vec<&Value> = log2
            .iter()
            .filter(|r| r["kind"] == "OPEN" && r["path"].as_str() == Some(s.as_ref()))
            .collect();
        assert_eq!(opens.len(), 2, "{file} opens={opens:?}");
        let reopen = opens[1];
        assert_eq!(reopen["hit"], false, "reopen={reopen:?}");
        assert_eq!(reopen["bytes_read"], 1_048_576, "reopen={reopen:?}");
        let close_pos = log2
            .iter()
            .position(|r| {
                r["kind"] == "CLOSE_WRITTEN" && r["id"] == reopen["id"] && r["bytes_read"] == 0
            })
            .expect("fast CLOSE_WRITTEN matching file id");
        let reopen_pos = log2
            .iter()
            .position(|r| std::ptr::eq(r, reopen))
            .expect("reopen pos");
        assert!(close_pos < reopen_pos, "CLOSE_WRITTEN must precede reopen");
    }
}

fn child_t5(dir: &Path) {
    let target = CString::new(dir.join("target.bin").as_os_str().as_bytes()).expect("target");
    let renamed = CString::new(dir.join("renamed.bin").as_os_str().as_bytes()).expect("renamed");
    let sub = CString::new(dir.join("sub").as_os_str().as_bytes()).expect("sub");
    let missing = CString::new(dir.join("missing.bin").as_os_str().as_bytes()).expect("missing");

    // SAFETY: Zeroed libc::stat buffer and valid NUL-terminated path strings.
    unsafe {
        let mut st: libc::stat = core::mem::zeroed();
        assert_eq!(libc::stat(target.as_ptr(), &raw mut st), 0);
        assert_eq!(libc::lstat(target.as_ptr(), &raw mut st), 0);
        assert_eq!(libc::fstat(0, &raw mut st), 0);

        let path_fd = libc::open(target.as_ptr(), libc::O_PATH);
        assert!(path_fd >= 0);
        libc::close(path_fd);

        let dir_fd = libc::open(sub.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY);
        assert!(dir_fd >= 0);
        libc::close(dir_fd);

        assert_eq!(libc::open(missing.as_ptr(), libc::O_RDONLY), -1);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ENOENT)
        );

        assert_eq!(libc::rename(target.as_ptr(), renamed.as_ptr()), 0);
        assert_eq!(libc::unlink(renamed.as_ptr()), 0);
    }
}

#[test]
fn t5_stat_opath_dir_missing_send_no_open() {
    if let Some(dir) = std::env::var_os("SPAWN_TAX_T5_DIR") {
        child_t5(Path::new(&dir));
        return;
    }

    let work = TempDir::new("t5").expect("work dir");
    fs::write(work.path().join("target.bin"), b"hello").expect("write target");
    fs::create_dir(work.path().join("sub")).expect("mkdir sub");
    let shim_log = work.path().join("shim.log");
    let agent = Agent::start("t5", "workers = 2\nscan_mbps = 0\n");

    let _ = run_self_test(
        "t5_stat_opath_dir_missing_send_no_open",
        agent.sock(),
        &[
            ("SPAWN_TAX_T5_DIR", work.path()),
            ("SPAWN_TAX_LOG", &shim_log),
        ],
    );
    let log = agent.finish();
    let prefix = work.path().to_string_lossy();
    let leaked: Vec<&Value> = log
        .iter()
        .filter(|r| {
            r["kind"] == "OPEN"
                && r["path"]
                    .as_str()
                    .is_some_and(|p| p.starts_with(prefix.as_ref()))
        })
        .collect();
    assert!(leaked.is_empty(), "unexpected OPEN rows: {leaked:?}");

    let bye = log.iter().find(|r| r["kind"] == "BYE").expect("BYE row");
    let counts = bye["counts"].as_array().expect("BYE counts");
    let opens = counts[0].as_u64().expect("open count");
    let stats = counts[2].as_u64().expect("stat count");
    let renames = counts[3].as_u64().expect("rename count");
    assert!(
        opens >= 3 && stats >= 3 && renames >= 2,
        "counts={counts:?}"
    );
}

#[test]
fn t6_fork_without_exec_reconnects_with_child_pid() {
    if let Some(dir) = std::env::var_os("SPAWN_TAX_T6_DIR") {
        let dir = Path::new(&dir);
        let _pf = File::open(dir.join("parent.txt")).expect("open parent.txt");
        // SAFETY: Single-threaded child helper process calling fork + _exit.
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0, "fork failed");
        if pid == 0 {
            let Ok(_cf) = File::open(dir.join("child.txt")) else {
                // SAFETY: _exit terminates child immediately without running parent dtors.
                unsafe { libc::_exit(1) };
            };
            // SAFETY: _exit terminates child cleanly.
            unsafe { libc::_exit(0) };
        }
        let mut status = 0;
        // SAFETY: pid is the forked child PID.
        assert_eq!(unsafe { libc::waitpid(pid, &raw mut status, 0) }, pid);
        assert!(libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0);
        let _ = writeln!(io::stdout().lock(), "RESULT {} {pid}", std::process::id());
        return;
    }

    let work = TempDir::new("t6").expect("work dir");
    fs::write(work.path().join("parent.txt"), b"p").expect("parent.txt");
    fs::write(work.path().join("child.txt"), b"c").expect("child.txt");
    let agent = Agent::start("t6", "workers = 2\nscan_mbps = 0\n");

    let out = run_self_test(
        "t6_fork_without_exec_reconnects_with_child_pid",
        agent.sock(),
        &[("SPAWN_TAX_T6_DIR", work.path())],
    );
    let pids: Vec<i64> = parse_result_line(&out.stdout)
        .split_whitespace()
        .map(|s| s.parse().expect("pid"))
        .collect();
    assert_eq!(pids.len(), 2, "pids={pids:?}");
    let (parent_pid, child_pid) = (pids[0], pids[1]);
    assert_ne!(parent_pid, child_pid);

    let log = agent.finish();
    let p_path = work.path().join("parent.txt");
    let c_path = work.path().join("child.txt");
    assert!(
        log.iter().any(|r| r["kind"] == "OPEN"
            && r["pid"] == parent_pid
            && r["path"].as_str() == Some(p_path.to_string_lossy().as_ref())),
        "missing parent OPEN in {log:?}"
    );
    assert!(
        log.iter().any(|r| r["kind"] == "OPEN"
            && r["pid"] == child_pid
            && r["path"].as_str() == Some(c_path.to_string_lossy().as_ref())),
        "missing child OPEN in {log:?}"
    );
}

#[test]
fn t12_parallel_threads_overlap_in_agent() {
    if let Some(dir) = std::env::var_os("SPAWN_TAX_T12_DIR") {
        let dir = PathBuf::from(dir);
        let barrier = Barrier::new(4);
        let start = Instant::now();
        thread::scope(|s| {
            for i in 0..4 {
                let b = &barrier;
                let p = dir.join(format!("f{i}.txt"));
                s.spawn(move || {
                    b.wait();
                    let _f = File::open(&p).expect("open thread file");
                });
            }
        });
        let _ = writeln!(
            io::stdout().lock(),
            "RESULT {}",
            start.elapsed().as_millis()
        );
        return;
    }

    let work = TempDir::new("t12").expect("work dir");
    let mut paths = Vec::new();
    for i in 0..4 {
        let p = work.path().join(format!("f{i}.txt"));
        fs::write(&p, b"data").expect("write");
        paths.push(p.to_string_lossy().into_owned());
    }
    let agent = Agent::start(
        "t12",
        "workers = 4\nscan_fixed_us = 100000\nscan_mbps = 0\n",
    );

    let out = run_self_test(
        "t12_parallel_threads_overlap_in_agent",
        agent.sock(),
        &[("SPAWN_TAX_T12_DIR", work.path())],
    );
    let wall_ms: u128 = parse_result_line(&out.stdout)
        .trim()
        .parse()
        .expect("wall_ms");
    assert!(wall_ms < 350, "expected parallel < 350ms, got {wall_ms}ms");

    let log = agent.finish();
    let opens: Vec<&Value> = log
        .iter()
        .filter(|r| {
            r["kind"] == "OPEN"
                && r["path"]
                    .as_str()
                    .is_some_and(|p| paths.iter().any(|x| x == p))
        })
        .collect();
    assert_eq!(opens.len(), 4, "opens={opens:?}");
    let mut tids: Vec<u64> = opens
        .iter()
        .map(|r| r["tid"].as_u64().expect("tid"))
        .collect();
    tids.sort_unstable();
    tids.dedup();
    assert_eq!(tids.len(), 4, "expected 4 distinct tids: {opens:?}");

    let intervals: Vec<(u64, u64)> = opens
        .iter()
        .map(|r| {
            let end = r["t"].as_u64().expect("t");
            let dur = r["service_us"].as_u64().expect("service_us");
            (end.saturating_sub(dur), end)
        })
        .collect();
    let max_overlap = intervals
        .iter()
        .map(|&(s, _)| intervals.iter().filter(|&&(a, b)| a <= s && s < b).count())
        .max()
        .unwrap_or(0);
    assert!(
        max_overlap >= 3,
        "expected >= 3 concurrent OPEN intervals, got {max_overlap} in {intervals:?}"
    );
}

#[test]
fn t16_git_fopen_config_and_real_git_parity() {
    let work = TempDir::new("t16").expect("work dir");
    let repo = work.path().join("repo");
    let global_cfg = work.path().join("gitconfig");
    fs::create_dir_all(&repo).expect("repo dir");
    fs::write(&global_cfg, "[user]\n\tname = T\n\temail = t@e.com\n").expect("global_cfg");

    let run_plain = |args: &[&str]| -> Output {
        Command::new("git")
            .current_dir(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", &global_cfg)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PAGER", "cat")
            .env("LC_ALL", "C")
            .output()
            .expect("git")
    };
    for args in [["init", "-b", "main"].as_slice(), ["add", "."].as_slice()] {
        if args[0] == "add" {
            fs::write(repo.join("a.txt"), "hello\n").expect("a.txt");
        }
        assert!(run_plain(args).status.success());
    }
    assert!(run_plain(&["commit", "-m", "init"]).status.success());
    fs::write(repo.join("a.txt"), "world\n").expect("modify");
    fs::write(repo.join("b.txt"), "untracked\n").expect("untracked");

    let agent = Agent::start(
        "t16",
        include_str!("../../spawn-tax-agent/profiles/p0-prime.toml"),
    );
    for args in [
        ["status"].as_slice(),
        ["rev-parse", "HEAD"].as_slice(),
        ["submodule", "status"].as_slice(),
        ["config", "--list"].as_slice(),
    ] {
        let base = run_plain(args);
        let mut cmd = Command::new("git");
        cmd.current_dir(&repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", &global_cfg)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PAGER", "cat")
            .env("LC_ALL", "C");
        let shimmed = with_v2(&mut cmd, agent.sock()).output().expect("git v2");
        assert_eq!(
            (base.status.code(), &base.stdout, &base.stderr),
            (shimmed.status.code(), &shimmed.stdout, &shimmed.stderr),
            "mismatch for git {args:?}"
        );
    }

    let log = agent.finish();
    assert!(log.iter().any(|r| r["kind"] == "PROC_START"));
    assert!(log.iter().any(|r| r["kind"] == "IMAGE"));
    assert!(log.iter().any(|r| r["kind"] == "BYE"));
    assert!(
        log.iter().any(|r| r["kind"] == "OPEN"
            && r["path"]
                .as_str()
                .is_some_and(|p| p.ends_with("/.git/config"))),
        "expected fopen64 on .git/config to be logged"
    );
}

fn child_connect_pipe(unix_path: &Path, abs_name: &[u8], tcp_port: u16) {
    // 1. AF_UNIX pathname socket -> should emit PIPE.
    // SAFETY: AF_UNIX socket creation and connect to valid sockaddr_un.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        assert!(fd >= 0);
        let mut addr: libc::sockaddr_un = core::mem::zeroed();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "AF_UNIX fits in sa_family_t"
        )]
        {
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        }
        let b = unix_path.as_os_str().as_bytes();
        for (d, &s) in addr.sun_path.iter_mut().zip(b.iter()) {
            *d = s.cast_signed();
        }
        let len = libc::socklen_t::try_from(
            core::mem::offset_of!(libc::sockaddr_un, sun_path) + b.len() + 1,
        )
        .expect("len");
        assert_eq!(
            libc::connect(fd, (&raw const addr).cast::<libc::sockaddr>(), len),
            0
        );
        libc::close(fd);
    }

    // 2. AF_UNIX abstract socket -> should NOT emit PIPE.
    // SAFETY: AF_UNIX abstract socket connect.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        assert!(fd >= 0);
        let mut addr: libc::sockaddr_un = core::mem::zeroed();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "AF_UNIX fits in sa_family_t"
        )]
        {
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        }
        addr.sun_path[0] = 0;
        for (d, &s) in addr.sun_path[1..].iter_mut().zip(abs_name.iter()) {
            *d = s.cast_signed();
        }
        let len = libc::socklen_t::try_from(
            core::mem::offset_of!(libc::sockaddr_un, sun_path) + 1 + abs_name.len(),
        )
        .expect("len");
        assert_eq!(
            libc::connect(fd, (&raw const addr).cast::<libc::sockaddr>(), len),
            0
        );
        libc::close(fd);
    }

    // 3. AF_INET socket -> should NOT emit PIPE.
    let tcp_addr = SocketAddr::from(([127, 0, 0, 1], tcp_port));
    drop(std::net::TcpStream::connect(tcp_addr).expect("tcp connect"));
}

#[test]
fn h7_connect_unix_path_sends_pipe_skips_abstract_and_inet() {
    if let Some(unix_sock) = std::env::var_os("SPAWN_TAX_PIPE_UNIX") {
        let abs = std::env::var("SPAWN_TAX_PIPE_ABS").expect("abs");
        let port: u16 = std::env::var("SPAWN_TAX_PIPE_PORT")
            .expect("port")
            .parse()
            .expect("u16");
        child_connect_pipe(Path::new(&unix_sock), abs.as_bytes(), port);
        return;
    }

    let work = TempDir::new("h7").expect("work dir");
    let unix_path = work.path().join("peer.sock");
    let _unix_listener = UnixListener::bind(&unix_path).expect("bind unix");
    let tcp_listener = TcpListener::bind("127.0.0.1:0").expect("bind tcp");
    let port = tcp_listener.local_addr().expect("local_addr").port();
    let abs_name = format!("st2-abs-{}", std::process::id());

    // SAFETY: Bind and listen on an abstract AF_UNIX socket for this test.
    let abs_fd = unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        assert!(fd >= 0);
        let mut addr: libc::sockaddr_un = core::mem::zeroed();
        #[expect(
            clippy::cast_possible_truncation,
            reason = "AF_UNIX fits in sa_family_t"
        )]
        {
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        }
        addr.sun_path[0] = 0;
        for (d, &s) in addr.sun_path[1..].iter_mut().zip(abs_name.as_bytes()) {
            *d = s.cast_signed();
        }
        let len = libc::socklen_t::try_from(
            core::mem::offset_of!(libc::sockaddr_un, sun_path) + 1 + abs_name.len(),
        )
        .expect("len");
        assert_eq!(
            libc::bind(fd, (&raw const addr).cast::<libc::sockaddr>(), len),
            0
        );
        assert_eq!(libc::listen(fd, 8), 0);
        fd
    };

    let agent = Agent::start("h7", "workers = 2\nscan_mbps = 0\n");
    let port_s = port.to_string();
    let out = with_v2(
        &mut Command::new(std::env::current_exe().expect("current_exe")),
        agent.sock(),
    )
    .args([
        "--exact",
        "h7_connect_unix_path_sends_pipe_skips_abstract_and_inet",
        "--nocapture",
    ])
    .env("SPAWN_TAX_PIPE_UNIX", &unix_path)
    .env("SPAWN_TAX_PIPE_ABS", &abs_name)
    .env("SPAWN_TAX_PIPE_PORT", &port_s)
    .output()
    .expect("run child");
    assert!(
        out.status.success(),
        "h7 child failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    // SAFETY: abs_fd was opened above.
    unsafe { libc::close(abs_fd) };

    let log = agent.finish();
    let pipes: Vec<&Value> = log.iter().filter(|r| r["kind"] == "PIPE").collect();
    assert_eq!(pipes.len(), 1, "pipes={pipes:?}");
    assert_eq!(
        pipes[0]["path"].as_str(),
        Some(unix_path.to_string_lossy().as_ref())
    );
}
