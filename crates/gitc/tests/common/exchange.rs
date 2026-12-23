//! An open connection alone does not keep gitd from exiting when idle.

use std::io::{BufReader, ErrorKind, Read, Write};
use std::time::{Duration, Instant};

use gitd_proto::client::{self, Failure, Outcome};
use gitd_proto::request::Request;
use gitd_proto::socket;

use super::Harness;

pub(crate) struct Exchange {
    pub(super) outcome: Result<Outcome, Failure>,
    pub(crate) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    received: bool,
}

impl Exchange {
    pub(crate) fn send(mut writer: impl Write, reader: impl Read, request: &Request) -> Self {
        // Count bytes below the buffer. Even a truncated header or an empty
        // data frame starts a reply, though can_fallback may still be true.
        let mut wire = reader.take(u64::MAX);
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let outcome = client::exchange(
            &mut writer,
            &mut BufReader::new(&mut wire),
            request,
            &mut stdout,
            &mut stderr,
        );
        Self {
            outcome,
            stdout,
            stderr,
            received: wire.limit() != u64::MAX,
        }
    }

    pub(crate) fn disconnected_before_reply(&self) -> bool {
        const ERROR_PIPE_NOT_CONNECTED: i32 = 233;
        let Err(failure) = &self.outcome else {
            return false;
        };
        let error = &failure.error;
        let disconnected = matches!(
            error.kind(),
            ErrorKind::BrokenPipe
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::NotConnected
                | ErrorKind::UnexpectedEof
        ) || (cfg!(windows)
            && error.raw_os_error() == Some(ERROR_PIPE_NOT_CONNECTED));
        !self.received && failure.can_fallback && disconnected
    }
}

impl Harness {
    pub(crate) fn exchange(&self, conn: socket::Conn, request: &Request) -> Exchange {
        let first = Exchange::send(&conn, &conn, request);
        // Release the old pipe handle before starting another Windows listener.
        drop(conn);
        if first.disconnected_before_reply() && self.exited_after_disconnect() {
            let conn = self.connect();
            return Exchange::send(&conn, &conn, request);
        }
        first
    }

    fn exited_after_disconnect(&self) -> bool {
        let mut daemon = self.daemon.borrow_mut();
        // Allow for the OS reporting the closed socket before the exit status.
        let deadline = Instant::now() + Duration::from_millis(250);
        while daemon.child.is_some() {
            if daemon.reap_if_exited(false) {
                return true;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}
