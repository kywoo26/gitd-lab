use std::collections::HashMap;
use std::fs;
use std::io::{self, Write as _};
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use rustix::event::epoll::{self, EventData, EventFlags};
use rustix::io::Errno;
use rustix::net::{
    self, AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketFlags, SocketType,
};
use spawn_tax_wire::{
    Body, MAX_PACKET, MAX_RESPONSE, Request, Response, Status, decode_request, encode_response,
};

use crate::cache;
use crate::handler::{Handler, file_id, kind_name};
use crate::log::{Log, Observation};
use crate::profile::{Profile, WriteMode};
use crate::queue::Queue;

struct Peer {
    fd: OwnedFd,
    pid: i32,
}

struct Job {
    peer: Arc<Peer>,
    packet: Box<[u8]>,
}

struct SocketPath<'a>(&'a Path);

impl Drop for SocketPath<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0);
    }
}

pub fn serve(socket: &Path, profile: Profile, log: &Path) -> io::Result<()> {
    if socket.as_os_str().as_encoded_bytes().contains(&b'\n') {
        return Err(io::Error::other("socket path cannot contain a newline"));
    }
    let listener = net::socket_with(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?;
    net::bind(&listener, &SocketAddrUnix::new(socket)?)?;
    let _socket_path = SocketPath(socket);
    net::listen(&listener, 128)?;
    let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
    epoll::add(&epoll, &listener, EventData::new_u64(0), EventFlags::IN)?;
    let handler = Handler::new(profile);
    let queue = Queue::new();
    let log = Mutex::new(Log::new(log)?);
    thread::scope(|scope| {
        let mut workers = Vec::new();
        let result = (|| {
            for _ in 0..handler.profile.workers {
                workers.push(
                    thread::Builder::new()
                        .spawn_scoped(scope, || worker(&queue, &handler, &log))?,
                );
            }
            {
                let mut out = io::stdout().lock();
                out.write_all(b"ready ")?;
                out.write_all(socket.as_os_str().as_encoded_bytes())?;
                writeln!(out)?;
                out.flush()?;
            }
            receive(&listener, &epoll, &queue)
        })();
        queue.close();
        // Join all workers before returning an error from the receiver or logger.
        let mut result = result;
        for worker in workers {
            let outcome = worker
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("worker panicked")));
            result = result.and(outcome);
        }
        result
    })
}

fn receive(listener: &OwnedFd, epoll: &OwnedFd, queue: &Queue<Job>) -> io::Result<()> {
    let mut peers = HashMap::new();
    let mut next = 1_u64;
    let mut buf = vec![0; MAX_PACKET];
    let mut events = Vec::with_capacity(64);
    loop {
        events.clear();
        match epoll::wait(epoll, events.spare_capacity_mut(), None) {
            Ok((ready, _)) => {
                for event in ready {
                    let token = event.data.u64();
                    if token == 0 {
                        if let Some(peer) = accept(listener)? {
                            epoll::add(
                                epoll,
                                &peer.fd,
                                EventData::new_u64(next),
                                EventFlags::IN | EventFlags::RDHUP,
                            )?;
                            peers.insert(next, Arc::new(peer));
                            next += 1;
                        }
                    } else if let Some(peer) = peers.get(&token) {
                        match read(&peer.fd, &mut buf) {
                            Read::Packet(packet, request) => {
                                let flush = matches!(request.body, Body::Flush);
                                let barrier = flush || matches!(request.body, Body::BumpGeneration);
                                queue.push(
                                    Job {
                                        peer: Arc::clone(peer),
                                        packet: packet.into(),
                                    },
                                    file_id(request.body).map(cache::key),
                                    barrier,
                                );
                                if flush {
                                    return Ok(());
                                }
                            }
                            Read::Again => {}
                            Read::Disconnect => {
                                epoll::delete(epoll, &peer.fd)?;
                                peers.remove(&token);
                            }
                        }
                    }
                }
            }
            Err(Errno::INTR) => {}
            Err(err) => return Err(err.into()),
        }
    }
}

fn accept(listener: &OwnedFd) -> io::Result<Option<Peer>> {
    let fd = match net::accept_with(listener, SocketFlags::CLOEXEC | SocketFlags::NONBLOCK) {
        Ok(fd) => fd,
        Err(Errno::AGAIN | Errno::INTR | Errno::CONNABORTED) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let credentials = net::sockopt::socket_peercred(&fd)?;
    Ok(
        (credentials.uid == rustix::process::geteuid()).then_some(Peer {
            fd,
            pid: credentials.pid.as_raw_pid(),
        }),
    )
}

enum Read<'a> {
    Packet(&'a [u8], Request<'a>),
    Again,
    Disconnect,
}

fn read<'a>(fd: &OwnedFd, buf: &'a mut [u8]) -> Read<'a> {
    match net::recv(fd, &mut *buf, RecvFlags::TRUNC) {
        Ok((_, 0)) => Read::Disconnect,
        Ok((_, n)) => {
            if let Some((packet, request)) = buf
                .get(..n)
                .and_then(|bytes| decode_request(bytes).ok().map(|request| (bytes, request)))
            {
                Read::Packet(packet, request)
            } else {
                let _ = net::shutdown(fd, net::Shutdown::Both);
                Read::Disconnect
            }
        }
        Err(Errno::AGAIN | Errno::INTR) => Read::Again,
        Err(_) => Read::Disconnect,
    }
}

fn worker(queue: &Queue<Job>, handler: &Handler, log: &Mutex<Log>) -> io::Result<()> {
    let mut result = Ok(());
    queue.work(|job, queued, start| {
        let Ok(request) = decode_request(&job.packet) else {
            return;
        };
        let mut obs = Observation::default();
        let (status, hit) = handler.handle(job.peer.pid, request.body, &mut obs);
        let mut response = Response {
            seq: request.seq,
            status,
            hit,
            queue_wait_us: micros(start.duration_since(queued)),
            service_us: micros(start.elapsed()),
            proc_config: matches!(request.body, Body::ProcStart { .. })
                .then(|| handler.profile.proc_config()),
        };
        {
            let mut log = log.lock().unwrap_or_else(PoisonError::into_inner);
            let recorded = log.record(
                job.peer.pid,
                request.tid,
                kind_name(request.body),
                response,
                &obs,
            );
            let finished = if request.body == Body::Flush {
                log.finish(handler.profile.workers)
            } else {
                Ok(())
            };
            if let Err(err) = recorded.and(finished) {
                response.status = Status::Error;
                if result.is_ok() {
                    result = Err(err);
                }
            }
        }
        let no_reply = matches!(request.body, Body::Bye { .. })
            || (matches!(request.body, Body::CloseWritten { .. })
                && handler.profile.write_scan != WriteMode::OnClose);
        if !no_reply {
            reply(&job.peer.fd, response);
        }
    });
    result
}

fn micros(duration: std::time::Duration) -> u32 {
    u32::try_from(duration.as_micros()).unwrap_or(u32::MAX)
}

fn reply(fd: &OwnedFd, response: Response) {
    let mut packet = [0; MAX_RESPONSE];
    if let Ok(n) = encode_response(response, &mut packet) {
        loop {
            match net::send(fd, &packet[..n], SendFlags::NOSIGNAL) {
                Ok(sent) if sent == n => return,
                Err(Errno::INTR) => {}
                _ => {
                    let _ = net::shutdown(fd, net::Shutdown::Both);
                    return;
                }
            }
        }
    }
}
