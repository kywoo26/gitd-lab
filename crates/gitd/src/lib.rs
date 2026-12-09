//! `gitd`: answers git invocations over a local socket (daemon mode) or
//! over standard input and output (`--stdio` helper mode). The protocol lives
//! in `gitd-proto`; this crate owns the listener, the transport streams, and
//! the daemon's lifetime.
//!
//! This first version runs the real git for every request, to exercise the
//! protocol. See `docs/DESIGN.md` for where it is going.

mod idle;
mod listener;
mod serve;

use std::io::{self, BufReader};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use interprocess::local_socket::traits::ListenerExt as _;

/// Serves until idle. Returns at once if another daemon already owns the socket.
pub fn run() -> io::Result<()> {
    let path = gitd_proto::socket::path()?;
    // `bound` lives as long as the process: it holds the daemon's turn.
    let Some(bound) = listener::open(&path)? else {
        return Ok(());
    };
    let activity = Arc::new(idle::Activity::new());
    {
        let activity = Arc::clone(&activity);
        thread::spawn(move || idle::exit_when_idle(&activity, idle::limit(), &path));
    }
    for client in bound.listener.incoming() {
        match client {
            Ok(client) => {
                let activity = Arc::clone(&activity);
                // A failed connection only ends that client.
                thread::spawn(move || {
                    serve::stream(BufReader::new(&client), &client, Some(&activity))
                });
            }
            Err(_) => thread::sleep(Duration::from_millis(10)),
        }
    }
    Ok(())
}

/// Serves requests from stdin and writes response frames to stdout until
/// stdin ends. Does not open a socket or run an idle timer.
pub fn run_stdio() -> io::Result<()> {
    serve::stream(io::stdin().lock(), io::stdout(), None)
}
