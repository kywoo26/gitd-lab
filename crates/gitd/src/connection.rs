//! Response writes to a local client must eventually make progress.

use std::io::{self, BufReader};
use std::time::Duration;

use interprocess::local_socket::{Stream, traits::Stream as _};

use crate::{idle::Activity, serve};

const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(unix)]
pub(crate) fn serve(client: &Stream, activity: &Activity) -> io::Result<()> {
    client.set_send_timeout(Some(WRITE_TIMEOUT))?;
    serve::requests(BufReader::new(client), Some(activity), |request| {
        serve::respond(request, &mut &*client)
    })
}

#[cfg(windows)]
pub(crate) fn serve(client: &Stream, activity: &Activity) -> io::Result<()> {
    let result = serve::requests(BufReader::new(client), Some(activity), |request| {
        // Read and write phases do not overlap. Idle reads still block
        // in the kernel, while response writes can detect a full pipe.
        client.set_nonblocking(true)?;
        serve::respond(request, &mut PipeWriter(client))?;
        client.set_nonblocking(false)
    });
    if result.is_err() {
        let Stream::NamedPipe(pipe) = client;
        // Drop a failed response immediately instead of waiting for the
        // peer to drain it in interprocess's background flush.
        pipe.inner().assume_flushed();
    }
    result
}

#[cfg(windows)]
struct PipeWriter<'a>(&'a Stream);

#[cfg(windows)]
impl io::Write for PipeWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let deadline = std::time::Instant::now() + WRITE_TIMEOUT;
        loop {
            match self.0.write(bytes) {
                Ok(0) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "client stopped reading",
                ));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
