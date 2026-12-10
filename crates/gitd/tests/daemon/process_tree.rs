use std::io::{BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

use gitd_proto::frame::{Frame, Stream, read_frame};

use super::{Daemon, request};

const WITNESS_ADDRESS: &str = "GITD_TEST_TREE_WITNESS";
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(20);

// Git's shell alias starts this test executable with both response pipes
// inherited. Closure of the witness socket proves the descendant exited,
// even if Git was already reaped and the daemon itself could exit.
#[test]
#[ignore = "run only as a descendant of the test Git command"]
fn output_descendant() {
    let Some(address) = std::env::var_os(WITNESS_ADDRESS) else {
        return;
    };
    let mut witness = TcpStream::connect(address.to_str().unwrap()).unwrap();
    witness
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    std::thread::spawn(|| {
        let mut stdout = std::io::stdout().lock();
        let block = vec![b'x'; 64 * 1024];
        for _ in 0..512 {
            if stdout.write_all(&block).is_err() {
                break;
            }
        }
    });
    // On a test failure, dropping the test's socket also stops this process.
    let _ = witness.read(&mut [0]);
    std::process::exit(0);
}

#[test]
fn interrupted_response_stops_git_descendants() {
    let executable = std::env::current_exe().unwrap();
    let executable = executable.to_str().unwrap();
    #[cfg(windows)]
    let executable = executable.replace('\\', "/");
    let escaped = executable.replace('\'', "'\"'\"'");
    let alias = format!(
        "alias.output=!'{escaped}' --ignored --exact process_tree::output_descendant; exit $?"
    );
    let repo = tempfile::tempdir().unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(repo.path())
        .output()
        .unwrap();
    assert!(init.status.success(), "{init:?}");
    let request = request(repo.path(), &["-c", &alias, "output"]);

    for (name, disconnect) in [("tree-stalled", false), ("tree-disconnected", true)] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut daemon = Daemon::start_with(name, "1000", |command| {
            command.env(WITNESS_ADDRESS, listener.local_addr().unwrap().to_string());
            #[cfg(windows)]
            use_git_for_windows_launcher(command);
        });
        let conn = daemon.connect();
        (&conn).write_all(&request).unwrap();
        let mut reader = Some(BufReader::new(conn));
        let mut witness = accept_witness(&listener);
        witness.set_nonblocking(false).unwrap();
        witness.set_read_timeout(Some(CLEANUP_TIMEOUT)).unwrap();
        assert!(matches!(
            read_frame(reader.as_mut().unwrap()).unwrap(),
            Frame::Data(Stream::Stdout, _)
        ));
        if disconnect {
            drop(reader.take());
        }
        let observed = witness.read(&mut [0]);
        let reset = observed
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset);
        assert!(matches!(observed, Ok(0)) || reset, "{name}: {observed:?}");
        daemon.wait_for_idle(CLEANUP_TIMEOUT);
    }
}

fn accept_witness(listener: &TcpListener) -> TcpStream {
    let deadline = Instant::now() + CLEANUP_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, _)) => return stream,
            Err(error) => assert!(
                error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline,
                "Git's descendant did not connect: {error}"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(windows)]
fn use_git_for_windows_launcher(daemon: &mut Command) {
    use std::path::Path;

    let exec_path = Command::new("git").arg("--exec-path").output().unwrap();
    assert!(exec_path.status.success(), "{exec_path:?}");
    let exec_path = String::from_utf8(exec_path.stdout).unwrap();
    let git_root = Path::new(exec_path.trim()).ancestors().nth(3).unwrap();
    let launcher_dir = git_root.join("cmd");
    assert!(
        launcher_dir.join("git.exe").is_file(),
        "Git launcher missing from {}",
        launcher_dir.display()
    );
    let path = std::env::var_os("PATH").unwrap();
    let path =
        std::env::join_paths(std::iter::once(launcher_dir).chain(std::env::split_paths(&path)))
            .unwrap();
    daemon.env("PATH", path);
}
