//! Response writes to a local client must eventually make progress.

use std::io::{self, BufReader};
use std::time::Duration;
#[cfg(windows)]
use std::{
    pin::Pin,
    task::{Context, Poll, Waker},
};

#[cfg(unix)]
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
use interprocess::os::windows::named_pipe::{pipe_mode::Bytes, tokio::DuplexPipeStream};
#[cfg(windows)]
use tokio::{
    io::{AsyncReadExt as _, AsyncWrite as _, AsyncWriteExt as _},
    runtime::Handle,
};

#[cfg(windows)]
pub(crate) fn serve(
    client: &DuplexPipeStream<Bytes>,
    activity: &Activity,
    runtime: &Handle,
) -> io::Result<()> {
    let io = PipeIo { client, runtime };
    let result = serve::requests(BufReader::new(&io), Some(activity), |request| {
        serve::respond(request, &mut &io)
    });
    if result.is_err() {
        // Drop failed output without a background flush waiting for its reader.
        client.assume_flushed();
    }
    result
}

#[cfg(windows)]
struct PipeIo<'a> {
    client: &'a DuplexPipeStream<Bytes>,
    runtime: &'a Handle,
}

#[cfg(windows)]
impl io::Read for &PipeIo<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.runtime.block_on((&*self.client).read(bytes))
    }
}

#[cfg(windows)]
impl io::Write for &PipeIo<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut client = self.client;
        // Most frames fit immediately. Start the timer only when the
        // overlapped pipe reports backpressure and needs a readiness wake-up.
        let mut context = Context::from_waker(Waker::noop());
        if let Poll::Ready(result) = Pin::new(&mut client).poll_write(&mut context, bytes) {
            return result;
        }
        self.runtime.block_on(async {
            tokio::time::timeout(WRITE_TIMEOUT, client.write(bytes))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "client stopped reading"))?
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        // A pipe flush waits for the reader to consume queued bytes.
        Ok(())
    }
}
