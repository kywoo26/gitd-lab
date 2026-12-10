#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "fixture helpers fail the integration test on setup or protocol errors"
)]

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use rustix::net::{self, AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketType};
use serde_json::Value;
use spawn_tax_agent::cache::identity;
use spawn_tax_wire::{
    Body, MAX_RESPONSE, Request, Response, Status, WriteScan, decode_response, encode_request,
};

struct Agent {
    dir: tempfile::TempDir,
    child: Child,
}

impl Agent {
    fn start(profile: &str) -> Self {
        let scratch = Path::new("../../.scratch");
        fs::create_dir_all(scratch).unwrap();
        let dir = tempfile::tempdir_in(scratch).unwrap();
        let profile_path = dir.path().join("profile.toml");
        fs::write(&profile_path, profile).unwrap();
        let mut child = command()
            .args([
                socket_path(dir.path()),
                profile_path,
                dir.path().join("log.jsonl"),
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let agent = Self { dir, child };
        let mut ready = String::new();
        BufReader::new(stdout).read_line(&mut ready).unwrap();
        assert_eq!(
            ready,
            format!("ready {}\n", socket_path(agent.dir.path()).display())
        );
        agent
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn connect(&self) -> OwnedFd {
        let fd = net::socket(AddressFamily::UNIX, SocketType::SEQPACKET, None).unwrap();
        net::connect(
            &fd,
            &SocketAddrUnix::new(socket_path(self.dir.path())).unwrap(),
        )
        .unwrap();
        net::sockopt::set_socket_timeout(
            &fd,
            net::sockopt::Timeout::Recv,
            Some(Duration::from_secs(10)),
        )
        .unwrap();
        fd
    }

    fn finish(mut self, fd: &OwnedFd) -> Vec<Value> {
        assert_eq!(exchange(fd, Body::Flush).status, Status::Ok);
        assert!(self.child.wait().unwrap().success());
        assert!(!self.path("agent.sock").exists());
        fs::read_to_string(self.path("log.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn socket_path(dir: &Path) -> PathBuf {
    // A relative address fits sun_path even in a deeply nested worktree.
    Path::new("../../.scratch")
        .join(dir.file_name().unwrap())
        .join("agent.sock")
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_spawn-tax-agent"));
    command.env_remove("LD_PRELOAD").env_remove("LD_AUDIT");
    command
}

fn send(fd: &OwnedFd, seq: u32, body: Body<'_>) {
    let mut buf = [0; 4096];
    let len = encode_request(
        Request {
            seq,
            tid: 123,
            body,
        },
        &mut buf,
    )
    .unwrap();
    assert_eq!(net::send(fd, &buf[..len], SendFlags::empty()).unwrap(), len);
}

fn receive(fd: &OwnedFd, seq: u32) -> Response {
    let mut buf = [0; MAX_RESPONSE];
    let (_, len) = net::recv(fd, &mut buf, RecvFlags::empty()).unwrap();
    let response = decode_response(&buf[..len]).unwrap();
    assert_eq!(response.seq, seq);
    response
}

fn exchange(fd: &OwnedFd, body: Body<'_>) -> Response {
    send(fd, 1, body);
    receive(fd, 1)
}

fn open(file: &File) -> Body<'static> {
    Body::Open {
        fd: file.as_raw_fd(),
        flags: 0,
        id: identity(&file.metadata().unwrap()),
    }
}

fn image(path: &Path) -> Body<'_> {
    Body::Image {
        id: identity(&fs::metadata(path).unwrap()),
        path: path.as_os_str().as_bytes(),
    }
}

fn check_hit(fd: &OwnedFd, body: Body<'_>, expected: bool) {
    let result = exchange(fd, body);
    assert_eq!(
        (result.status, result.hit),
        (Status::Ok, expected),
        "{body:?}"
    );
}

#[test]
fn file_identity_scan_and_generation() {
    let agent = Agent::start("workers=2\nscan_mbps=50\nscan_max_bytes=65537");
    let client = agent.connect();
    let data = agent.path("data");
    let binary = agent.path("image");
    fs::write(&binary, b"image").unwrap();
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&data)
        .unwrap();
    file.write_all(&vec![7; 128 * 1024]).unwrap();

    check_hit(&client, open(&file), false);
    check_hit(&client, open(&file), true);
    let stale_id = identity(&file.metadata().unwrap());
    file.write_all(b"more").unwrap();
    check_hit(&client, open(&file), false);
    file.set_times(
        FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(123)),
    )
    .unwrap();
    check_hit(&client, open(&file), false);
    fs::rename(&data, agent.path("renamed")).unwrap();
    check_hit(&client, open(&file), true);

    let closing = Body::CloseWritten {
        fd: file.as_raw_fd(),
        id: identity(&file.metadata().unwrap()),
    };
    check_hit(&client, closing, false);
    drop(file);
    let reopened = File::open(agent.path("renamed")).unwrap();
    check_hit(&client, open(&reopened), true);
    check_hit(&client, image(&binary), false);
    check_hit(&client, image(&binary), true);
    assert!(
        command()
            .arg("--bump-generation")
            .arg(socket_path(agent.dir.path()))
            .status()
            .unwrap()
            .success()
    );
    let stale = Body::Open {
        fd: reopened.as_raw_fd(),
        flags: 0,
        id: stale_id,
    };
    assert_eq!(exchange(&client, stale).status, Status::Mismatch);
    check_hit(&client, open(&reopened), false);
    check_hit(&client, image(&binary), false);
    send(&client, 2, Body::Bye { counts: [7; 8] });

    let log = agent.finish(&client);
    assert!(
        log.iter()
            .any(|row| row["kind"] == "CLOSE_WRITTEN" && row["bytes_read"] == 65_537)
    );
    assert!(
        log.iter().any(|row| row["kind"] == "OPEN"
            && row["pid"] == std::process::id()
            && row["tid"] == 123)
    );
    assert!(
        log.iter()
            .any(|row| row["kind"] == "BYE"
                && row["counts"] == serde_json::to_value([7; 8]).unwrap())
    );
    assert_eq!(log.last().unwrap()["counts_by_kind"]["IMAGE"]["hits"], 1);
}

#[test]
fn close_modes_apply_before_following_open_and_do_not_reply() {
    for (mode, wire_mode, hit) in [
        ("on_next_open", WriteScan::OnNextOpen, false),
        ("off", WriteScan::Off, true),
    ] {
        let agent = Agent::start(&format!("workers=2\nwrite_scan='{mode}'"));
        let client = agent.connect();
        let data = agent.path("data");
        fs::write(&data, b"data").unwrap();
        let file = File::open(&data).unwrap();
        let id = identity(&file.metadata().unwrap());
        let result = exchange(
            &client,
            Body::ProcStart {
                ppid: 0,
                id,
                path: data.as_os_str().as_bytes(),
            },
        );
        assert_eq!(result.status, Status::Ok);
        assert_eq!(result.proc_config.unwrap().write_scan, wire_mode);
        send(
            &client,
            2,
            Body::CloseWritten {
                fd: file.as_raw_fd(),
                id,
            },
        );
        send(&client, 3, open(&file));
        let next = receive(&client, 3);
        assert_eq!((next.status, next.hit), (Status::Ok, hit));
        agent.finish(&client);
    }
}

#[test]
fn two_workers_serve_eight_images_in_four_waves() {
    const S_MS: u64 = 150;
    let agent = Agent::start(&format!("workers=2\nuntrusted_image_ms={S_MS}"));
    let files: Vec<_> = (0..8)
        .map(|n| {
            let file = agent.path(&format!("image{n}"));
            fs::write(&file, b"image").unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o664)).unwrap();
            file
        })
        .collect();
    let clients: Vec<_> = files.iter().map(|_| agent.connect()).collect();
    let start = Instant::now();
    for (fd, path) in clients.iter().zip(&files) {
        send(fd, 1, image(path));
    }
    for fd in &clients {
        let response = receive(fd, 1);
        assert_eq!((response.status, response.hit), (Status::Ok, false));
    }
    let elapsed = start.elapsed();
    let log = agent.finish(&clients[0]);
    let mut waits: Vec<_> = log
        .iter()
        .filter(|row| row["kind"] == "IMAGE")
        .map(|row| row["queue_wait_us"].as_u64().unwrap())
        .collect();
    waits.sort_unstable();
    let s = S_MS * 1000;
    assert_eq!(waits.len(), 8);
    // A dequeue has positive scheduling overhead even with an idle worker.
    assert_eq!(
        waits.iter().filter(|&&wait| wait >= s / 2).count(),
        6,
        "{waits:?}"
    );
    assert!(waits[7] >= 5 * s / 2, "{waits:?}");
    assert!(
        (Duration::from_millis(3 * S_MS)..=Duration::from_millis(5 * S_MS + 200))
            .contains(&elapsed),
        "{elapsed:?}, waits {waits:?}"
    );
}

#[test]
fn rejects_recursion_environment_even_with_empty_values() {
    for var in ["LD_PRELOAD", "LD_AUDIT"] {
        let result = command().env(var, "").output().unwrap();
        assert!(!result.status.success());
        assert_eq!(result.stdout, [] as [u8; 0]);
        assert!(String::from_utf8_lossy(&result.stderr).contains(var));
    }
}
