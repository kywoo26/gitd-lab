//! Logon identity for the Windows pipe listener and client.

use std::io;
use std::os::windows::io::OwnedHandle;

use interprocess::os::windows::named_pipe::{DuplexPipeStream, pipe_mode};
use winsafe::co::{PROCESS, TOKEN, TOKEN_INFORMATION_CLASS, WAIT};
use winsafe::{
    ConvertSidToStringSid, GetSystemTimePreciseAsFileTime, HACCESSTOKEN, HPROCESS, TokenInfo,
};

use crate::socket::Conn;

/// The SID of the logon that started this process, for the listener's DACL.
pub fn current_logon_sid() -> io::Result<String> {
    let token = HPROCESS::GetCurrentProcess()
        .OpenProcessToken(TOKEN::QUERY)
        .map_err(io::Error::other)?;
    logon_sid(&token)
}

fn logon_sid(token: &HACCESSTOKEN) -> io::Result<String> {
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

fn integrity_level(token: &HACCESSTOKEN) -> io::Result<u32> {
    let info = token
        .GetTokenInformation(TOKEN_INFORMATION_CLASS::IntegrityLevel)
        .map_err(io::Error::other)?;
    let rid = match &info {
        TokenInfo::IntegrityLevel(label) => {
            label.Label.Sid().and_then(|sid| sid.SubAuthority().last())
        }
        _ => None,
    };
    rid.map(winsafe::co::RID::raw)
        .ok_or_else(|| io::Error::other("the process token has no integrity RID"))
}

fn check_integrity(server: u32, client: u32) -> io::Result<()> {
    if server < client {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "gitd pipe server has lower integrity than the client",
        ));
    }
    Ok(())
}

pub(crate) fn verify_server(conn: Conn) -> io::Result<Conn> {
    use std::io::Write as _;
    let start = std::time::Instant::now();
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
    let server_token = process
        .OpenProcessToken(TOKEN::QUERY)
        .map_err(io::Error::other)?;
    let client_token = HPROCESS::GetCurrentProcess()
        .OpenProcessToken(TOKEN::QUERY)
        .map_err(io::Error::other)?;
    check_integrity(
        integrity_level(&server_token)?,
        integrity_level(&client_token)?,
    )?;
    if logon_sid(&server_token)? != logon_sid(&client_token)?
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
    let verified = OwnedHandle::try_from(pipe)
        .map(Conn::from)
        .map_err(|_| io::Error::other("cannot recover the verified gitd pipe handle"));
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    let _ = writeln!(io::stderr().lock(), "pipe-check {ms:.6}");
    verified
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_lower_integrity_only() {
        assert_eq!(
            check_integrity(0x1000, 0x2000).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(check_integrity(0x2000, 0x2000).is_ok());
        assert!(check_integrity(0x3000, 0x2000).is_ok());
    }
}
