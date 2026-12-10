//! Response writes to a local client must eventually make progress.

use std::io::{self, BufReader};
use std::sync::OnceLock;
use std::time::Duration;
#[cfg(windows)]
use std::{cell::RefCell, os::windows::io::OwnedHandle};

#[cfg(unix)]
use interprocess::local_socket::{Stream, traits::Stream as _};

use crate::{idle::Activity, serve};

const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(unix)]
pub(crate) fn serve(
    client: &Stream,
    activity: &Activity,
    supports_native: &OnceLock<bool>,
) -> io::Result<()> {
    client.set_send_timeout(Some(WRITE_TIMEOUT))?;
    serve::requests(BufReader::new(client), Some(activity), |request| {
        serve::respond(request, &mut &*client, supports_native)
    })
}

#[cfg(windows)]
use interprocess::os::windows::named_pipe::{self, pipe_mode::Bytes};
#[cfg(windows)]
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    runtime::Handle,
};

#[cfg(windows)]
pub(crate) fn serve(
    client: named_pipe::DuplexPipeStream<Bytes>,
    activity: &Activity,
    supports_native: &OnceLock<bool>,
    runtime: &Handle,
) -> io::Result<()> {
    let io = PipeIo {
        pipe: RefCell::new(Some(Pipe::Sync(client))),
        runtime,
    };
    let result = serve::requests(BufReader::new(&io), Some(activity), |request| {
        io.set_nonblocking(true)?;
        serve::respond(request, &mut &io, supports_native)?;
        io.set_nonblocking(false)
    });
    if result.is_err() {
        // A failed response must not leave a background flush waiting on its reader.
        match io.pipe.into_inner() {
            Some(Pipe::Sync(pipe)) => pipe.assume_flushed(),
            Some(Pipe::Async(pipe)) => pipe.assume_flushed(),
            None => {}
        }
    }
    result
}

#[cfg(windows)]
enum Pipe {
    Sync(named_pipe::DuplexPipeStream<Bytes>),
    Async(named_pipe::tokio::DuplexPipeStream<Bytes>),
}

#[cfg(windows)]
struct PipeIo<'a> {
    pipe: RefCell<Option<Pipe>>,
    runtime: &'a Handle,
}

#[cfg(windows)]
impl PipeIo<'_> {
    fn set_nonblocking(&self, enabled: bool) -> io::Result<()> {
        if let Some(Pipe::Sync(pipe)) = self.pipe.borrow().as_ref() {
            pipe.set_nonblocking(enabled)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
impl io::Read for &PipeIo<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self.pipe.borrow().as_ref() {
            Some(Pipe::Sync(pipe)) => (&*pipe).read(bytes),
            Some(Pipe::Async(pipe)) => self.runtime.block_on((&*pipe).read(bytes)),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

#[cfg(windows)]
impl io::Write for &PipeIo<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut state = self.pipe.borrow_mut();
        if let Some(Pipe::Sync(pipe)) = state.as_ref() {
            match (&*pipe).write(bytes) {
                Ok(0) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            // The frame-sized buffer normally accepts the write immediately.
            // On backpressure, switch this connection once to IOCP readiness.
            if let Some(Pipe::Sync(pipe)) = state.take() {
                pipe.assume_flushed();
                pipe.set_nonblocking(false)?;
                let handle = OwnedHandle::try_from(pipe)
                    .map_err(|_| io::Error::other("named pipe handle is shared"))?;
                let _entered = self.runtime.enter();
                *state = Some(Pipe::Async(handle.try_into()?));
            }
        }
        let Some(Pipe::Async(pipe)) = state.as_ref() else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        self.runtime.block_on(async {
            tokio::time::timeout(WRITE_TIMEOUT, (&*pipe).write(bytes))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "client stopped reading"))?
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        // A pipe flush waits for the reader to consume queued bytes.
        Ok(())
    }
}
