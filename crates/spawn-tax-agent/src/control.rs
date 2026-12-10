use std::{ffi::OsStr, io, path::Path, time::Duration};

use rustix::net::{self, AddressFamily, RecvFlags, SendFlags, SocketAddrUnix, SocketType};
use spawn_tax_wire::{Body, MAX_RESPONSE, Request, Status, decode_response, encode_request};

pub(crate) fn send(operation: &OsStr, socket: &Path) -> io::Result<()> {
    let body = match operation.to_str() {
        Some("--flush") => Body::Flush,
        Some("--bump-generation") => Body::BumpGeneration,
        _ => return Err(io::Error::other("unknown agent control command")),
    };
    let fd = net::socket(AddressFamily::UNIX, SocketType::SEQPACKET, None)?;
    net::sockopt::set_socket_timeout(
        &fd,
        net::sockopt::Timeout::Recv,
        Some(Duration::from_secs(30)),
    )?;
    net::connect(&fd, &SocketAddrUnix::new(socket)?)?;
    let mut packet = [0; 32];
    let len = encode_request(
        Request {
            seq: 1,
            tid: 0,
            body,
        },
        &mut packet,
    )
    .map_err(|error| io::Error::other(format!("{error:?}")))?;
    if net::send(&fd, &packet[..len], SendFlags::NOSIGNAL)? != len {
        return Err(io::Error::other("short control write"));
    }
    let mut response = [0; MAX_RESPONSE];
    let (_, len) = net::recv(&fd, &mut response, RecvFlags::TRUNC)?;
    let reply = response
        .get(..len)
        .and_then(|bytes| decode_response(bytes).ok());
    if !reply.is_some_and(|reply| reply.seq == 1 && reply.status == Status::Ok) {
        return Err(io::Error::other("invalid agent control reply"));
    }
    Ok(())
}
