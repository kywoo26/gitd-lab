//! Logon identity for the Windows pipe listener and client.

use std::io;
use std::os::windows::io::OwnedHandle;

use interprocess::os::windows::named_pipe::{DuplexPipeStream, pipe_mode};
use winsafe::co::{PROCESS, TOKEN, TOKEN_INFORMATION_CLASS, WAIT};
use winsafe::{ConvertSidToStringSid, GetSystemTimePreciseAsFileTime, HPROCESS, TokenInfo};

use crate::socket::Conn;

/// The SID of the logon that started this process, for the listener's DACL.
pub fn current_logon_sid() -> io::Result<String> {
    logon_sid(&HPROCESS::GetCurrentProcess())
}

fn logon_sid(process: &HPROCESS) -> io::Result<String> {
    let token = process
        .OpenProcessToken(TOKEN::QUERY)
        .map_err(io::Error::other)?;
    let info = token
        .GetTokenInformation(TOKEN_INFORMATION_CLASS::LogonSid)
        .map_err(io::Error::other)?;
    let sid = match &info {
        TokenInfo::LogonSid(groups) => groups
            .Groups()
            .first()
            .and_then(winsafe::SID_AND_ATTRIBUTES::Sid),
        _ => None,
    };
    let sid = sid.ok_or_else(|| io::Error::other("the process has no logon SID"))?;
    ConvertSidToStringSid(sid).map_err(io::Error::other)
}

pub(crate) fn verify_server(conn: Conn) -> io::Result<Conn> {
    let pipe = DuplexPipeStream::<pipe_mode::Bytes>::try_from(OwnedHandle::from(conn))?;
    // Use the wrapper only to query the handle. It must neither flush nor
    // perform stream I/O on this synchronous handle.
    pipe.assume_flushed();
    let before_lookup = GetSystemTimePreciseAsFileTime();
    let pid = pipe.server_process_id()?;
    let process = HPROCESS::OpenProcess(
        PROCESS::QUERY_LIMITED_INFORMATION | PROCESS::SYNCHRONIZE,
        false,
        pid,
    )
    .map_err(io::Error::other)?;
    let (created, ..) = process.GetProcessTimes().map_err(io::Error::other)?;
    if u64::from(created) >= u64::from(before_lookup) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the gitd server PID changed identity during lookup",
        ));
    }
    if logon_sid(&process)? != current_logon_sid()?
        || process
            .WaitForSingleObject(Some(0))
            .map_err(io::Error::other)?
            != WAIT::TIMEOUT
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "gitd pipe server is not live in the client's logon",
        ));
    }
    OwnedHandle::try_from(pipe)
        .map(Conn::from)
        .map_err(|_| io::Error::other("cannot recover the verified gitd pipe handle"))
}
