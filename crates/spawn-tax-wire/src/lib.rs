//! Allocation-free codec for the Linux spawn-tax simulator's packet protocol.
#![no_std]

pub const MAGIC: u16 = 0x5354;
pub const VERSION: u8 = 1;
#[expect(
    clippy::as_conversions,
    reason = "u16 fits usize and From is not const"
)]
pub const MAX_PACKET: usize = 12 + 4 + 32 + 2 + u16::MAX as usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub dev: u64,
    pub ino: u64,
    pub size: u64,
    pub mtime_ns: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body<'a> {
    ProcStart {
        ppid: u32,
        id: Identity,
        path: &'a [u8],
    },
    Image {
        id: Identity,
        path: &'a [u8],
    },
    Open {
        fd: i32,
        flags: u32,
        id: Identity,
    },
    CloseWritten {
        fd: i32,
        id: Identity,
    },
    Pipe {
        path: &'a [u8],
    },
    Bye {
        counts: [u64; 8],
    },
    Flush,
    BumpGeneration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request<'a> {
    pub seq: u32,
    pub tid: u32,
    pub body: Body<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Ok = 0,
    Mismatch = 1,
    Error = 2,
}

impl Status {
    #[expect(
        clippy::as_conversions,
        reason = "The wire byte is the repr(u8) discriminant"
    )]
    pub const fn byte(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum WriteScan {
    #[default]
    OnClose = 0,
    OnNextOpen = 1,
    Off = 2,
}

impl WriteScan {
    #[expect(
        clippy::as_conversions,
        reason = "The wire byte is the repr(u8) discriminant"
    )]
    pub const fn byte(self) -> u8 {
        self as u8
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcConfig {
    pub write_scan: WriteScan,
    pub stat_us: u64,
    pub rename_us: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Response {
    pub seq: u32,
    pub status: Status,
    pub hit: bool,
    pub queue_wait_us: u32,
    pub service_us: u32,
    pub proc_config: Option<ProcConfig>,
}

impl Body<'_> {
    pub const fn kind(self) -> u8 {
        match self {
            Self::ProcStart { .. } => 1,
            Self::Image { .. } => 2,
            Self::Open { .. } => 3,
            Self::CloseWritten { .. } => 4,
            Self::Pipe { .. } => 5,
            Self::Bye { .. } => 6,
            Self::Flush => 16,
            Self::BumpGeneration => 17,
        }
    }
}

fn take<'a>(src: &mut &'a [u8], len: usize) -> Result<&'a [u8], WireError> {
    let (head, tail) = src.split_at_checked(len).ok_or(WireError)?;
    *src = tail;
    Ok(head)
}

fn get<const N: usize>(src: &mut &[u8]) -> Result<[u8; N], WireError> {
    take(src, N)?.try_into().map_err(|_| WireError)
}

struct Writer<'a> {
    dst: &'a mut [u8],
    len: usize,
}

impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) -> Result<(), WireError> {
        let (head, tail) = core::mem::take(&mut self.dst)
            .split_at_mut_checked(bytes.len())
            .ok_or(WireError)?;
        head.copy_from_slice(bytes);
        self.dst = tail;
        self.len += bytes.len();
        Ok(())
    }
}

impl Identity {
    fn read(src: &mut &[u8]) -> Result<Self, WireError> {
        Ok(Self {
            dev: u64::from_le_bytes(get(src)?),
            ino: u64::from_le_bytes(get(src)?),
            size: u64::from_le_bytes(get(src)?),
            mtime_ns: i64::from_le_bytes(get(src)?),
        })
    }

    fn write(self, dst: &mut Writer<'_>) -> Result<(), WireError> {
        dst.put(&self.dev.to_le_bytes())?;
        dst.put(&self.ino.to_le_bytes())?;
        dst.put(&self.size.to_le_bytes())?;
        dst.put(&self.mtime_ns.to_le_bytes())
    }
}

fn read_path<'a>(src: &mut &'a [u8]) -> Result<&'a [u8], WireError> {
    let len = u16::from_le_bytes(get(src)?);
    take(src, usize::from(len))
}

fn write_path(dst: &mut Writer<'_>, path: &[u8]) -> Result<(), WireError> {
    let len = u16::try_from(path.len()).map_err(|_| WireError)?;
    dst.put(&len.to_le_bytes())?;
    dst.put(path)
}

pub fn encode_request(request: Request<'_>, dst: &mut [u8]) -> Result<usize, WireError> {
    let mut dst = Writer { dst, len: 0 };
    dst.put(&MAGIC.to_le_bytes())?;
    dst.put(&[VERSION, request.body.kind()])?;
    dst.put(&request.seq.to_le_bytes())?;
    dst.put(&request.tid.to_le_bytes())?;
    match request.body {
        Body::ProcStart { ppid, id, path } => {
            dst.put(&ppid.to_le_bytes())?;
            id.write(&mut dst)?;
            write_path(&mut dst, path)?;
        }
        Body::Image { id, path } => {
            id.write(&mut dst)?;
            write_path(&mut dst, path)?;
        }
        Body::Open { fd, flags, id } => {
            dst.put(&fd.to_le_bytes())?;
            dst.put(&flags.to_le_bytes())?;
            id.write(&mut dst)?;
        }
        Body::CloseWritten { fd, id } => {
            dst.put(&fd.to_le_bytes())?;
            id.write(&mut dst)?;
        }
        Body::Pipe { path } => write_path(&mut dst, path)?,
        Body::Bye { counts } => {
            for count in counts {
                dst.put(&count.to_le_bytes())?;
            }
        }
        Body::Flush | Body::BumpGeneration => {}
    }
    Ok(dst.len)
}

pub fn decode_request(mut src: &[u8]) -> Result<Request<'_>, WireError> {
    if u16::from_le_bytes(get(&mut src)?) != MAGIC || get(&mut src)? != [VERSION] {
        return Err(WireError);
    }
    let [kind] = get(&mut src)?;
    let seq = u32::from_le_bytes(get(&mut src)?);
    let tid = u32::from_le_bytes(get(&mut src)?);
    let body = match kind {
        1 => Body::ProcStart {
            ppid: u32::from_le_bytes(get(&mut src)?),
            id: Identity::read(&mut src)?,
            path: read_path(&mut src)?,
        },
        2 => Body::Image {
            id: Identity::read(&mut src)?,
            path: read_path(&mut src)?,
        },
        3 => Body::Open {
            fd: i32::from_le_bytes(get(&mut src)?),
            flags: u32::from_le_bytes(get(&mut src)?),
            id: Identity::read(&mut src)?,
        },
        4 => Body::CloseWritten {
            fd: i32::from_le_bytes(get(&mut src)?),
            id: Identity::read(&mut src)?,
        },
        5 => Body::Pipe {
            path: read_path(&mut src)?,
        },
        6 => {
            let mut counts = [0; 8];
            for count in &mut counts {
                *count = u64::from_le_bytes(get(&mut src)?);
            }
            Body::Bye { counts }
        }
        16 => Body::Flush,
        17 => Body::BumpGeneration,
        _ => return Err(WireError),
    };
    src.is_empty()
        .then_some(Request { seq, tid, body })
        .ok_or(WireError)
}

pub const RESPONSE_LEN: usize = 14;
pub const MAX_RESPONSE: usize = RESPONSE_LEN + 17;

pub fn encode_response(response: Response, dst: &mut [u8]) -> Result<usize, WireError> {
    let mut dst = Writer { dst, len: 0 };
    dst.put(&response.seq.to_le_bytes())?;
    dst.put(&[response.status.byte(), u8::from(response.hit)])?;
    dst.put(&response.queue_wait_us.to_le_bytes())?;
    dst.put(&response.service_us.to_le_bytes())?;
    if let Some(config) = response.proc_config {
        dst.put(&[config.write_scan.byte()])?;
        dst.put(&config.stat_us.to_le_bytes())?;
        dst.put(&config.rename_us.to_le_bytes())?;
    }
    Ok(dst.len)
}

pub fn decode_response(mut src: &[u8]) -> Result<Response, WireError> {
    let seq = u32::from_le_bytes(get(&mut src)?);
    let status = match get(&mut src)? {
        [0] => Status::Ok,
        [1] => Status::Mismatch,
        [2] => Status::Error,
        _ => return Err(WireError),
    };
    let hit = match get(&mut src)? {
        [0] => false,
        [1] => true,
        _ => return Err(WireError),
    };
    let queue_wait_us = u32::from_le_bytes(get(&mut src)?);
    let service_us = u32::from_le_bytes(get(&mut src)?);
    let proc_config = match src.len() {
        0 => None,
        17 => Some(ProcConfig {
            write_scan: match get(&mut src)? {
                [0] => WriteScan::OnClose,
                [1] => WriteScan::OnNextOpen,
                [2] => WriteScan::Off,
                _ => return Err(WireError),
            },
            stat_us: u64::from_le_bytes(get(&mut src)?),
            rename_us: u64::from_le_bytes(get(&mut src)?),
        }),
        _ => return Err(WireError),
    };
    Ok(Response {
        seq,
        status,
        hit,
        queue_wait_us,
        service_us,
        proc_config,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips_and_rejects_truncation() {
        let id = Identity {
            dev: 1,
            ino: 2,
            size: 3,
            mtime_ns: -4,
        };
        let path = b"/non-utf8/\xff";
        for body in [
            Body::ProcStart { ppid: 1, id, path },
            Body::Image { id, path },
            Body::Open {
                fd: 7,
                flags: 8,
                id,
            },
            Body::CloseWritten { fd: 7, id },
            Body::Pipe { path },
            Body::Bye { counts: [42; 8] },
            Body::Flush,
            Body::BumpGeneration,
        ] {
            let request = Request {
                seq: 123,
                tid: 456,
                body,
            };
            let mut bytes = [0; 128];
            let len = encode_request(request, &mut bytes).unwrap();
            assert_eq!(bytes[..4], [0x54, 0x53, 1, body.kind()]);
            assert_eq!(decode_request(&bytes[..len]), Ok(request));
            assert_eq!(decode_request(&bytes[..len - 1]), Err(WireError));
            assert_eq!(decode_request(&bytes[..=len]), Err(WireError));
            assert_eq!(
                encode_request(request, &mut bytes[..len - 1]),
                Err(WireError)
            );
            bytes[2] = 2;
            assert_eq!(decode_request(&bytes[..len]), Err(WireError));
        }
    }

    #[test]
    fn response_base_layout_and_proc_extension() {
        let mut bytes = [0; MAX_RESPONSE];
        let mut response = Response {
            seq: 0x0403_0201,
            status: Status::Mismatch,
            hit: false,
            queue_wait_us: 0x0807_0605,
            service_us: 0x0c0b_0a09,
            proc_config: None,
        };
        let len = encode_response(response, &mut bytes).unwrap();
        assert_eq!(
            &bytes[..len],
            &[1, 2, 3, 4, 1, 0, 5, 6, 7, 8, 9, 10, 11, 12]
        );
        assert_eq!(decode_response(&bytes[..len]), Ok(response));
        response.proc_config = Some(ProcConfig {
            write_scan: WriteScan::OnNextOpen,
            stat_us: 20,
            rename_us: 30,
        });
        let len = encode_response(response, &mut bytes).unwrap();
        assert_eq!(decode_response(&bytes[..len]), Ok(response));
        assert_eq!(decode_response(&bytes[..len - 1]), Err(WireError));
    }
}
