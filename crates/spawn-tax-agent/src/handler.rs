use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use spawn_tax_wire::{Body, Identity, Status};

use crate::cache::Cache;
use crate::log::Observation;
use crate::profile::{ExecPolicy, Profile, WriteMode};
use crate::scan::{self, Cpu};

pub(crate) struct Handler {
    pub(crate) profile: Profile,
    cache: Mutex<Cache>,
    cpu: Cpu,
}

impl Handler {
    pub(crate) fn new(profile: Profile) -> Self {
        Self {
            cache: Mutex::new(Cache::new(profile.cache_entries)),
            profile,
            cpu: Cpu::calibrate(),
        }
    }

    pub(crate) fn handle(&self, pid: i32, body: Body<'_>, obs: &mut Observation) -> (Status, bool) {
        self.cpu.burn(self.profile.req_fixed_us);
        match body {
            Body::ProcStart { id, path, .. } => {
                self.cpu.burn(self.profile.proc_sync_us);
                return self.inspect(&image_path(pid, path), id, true, true, obs);
            }
            Body::Image { id, path } => {
                return self.inspect(&image_path(pid, path), id, true, false, obs);
            }
            Body::Open { fd, id, .. } => {
                return self.inspect(&fd_path(pid, fd), id, false, false, obs);
            }
            Body::CloseWritten { fd, id } => {
                if self.profile.write_scan != WriteMode::Off {
                    self.cache
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .invalidate(id);
                }
                if self.profile.write_scan == WriteMode::OnClose {
                    return self.inspect(&fd_path(pid, fd), id, false, false, obs);
                }
                obs.id = Some(id);
            }
            Body::Pipe { path } => {
                obs.path = Some(Path::new(OsStr::from_bytes(path)).to_owned());
                self.cpu.burn(self.profile.pipe_us);
            }
            Body::Bye { counts } => obs.counts = Some(counts),
            Body::BumpGeneration => self
                .cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .bump_generation(),
            Body::Flush => {}
        }
        (Status::Ok, false)
    }

    fn inspect(
        &self,
        path: &Path,
        id: Identity,
        image: bool,
        launch: bool,
        obs: &mut Observation,
    ) -> (Status, bool) {
        obs.id = Some(id);
        obs.cache_probe = true;
        obs.path = Some(if image {
            path.to_owned()
        } else {
            fs::read_link(path).unwrap_or_else(|_| path.to_owned())
        });
        let cached = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .lookup(id);
        let hit = cached.is_some();
        if !hit {
            let status = scan::scan(path, id, &self.profile, &self.cpu, &mut obs.bytes_read);
            if status != Status::Ok {
                return (status, false);
            }
            self.cpu.burn(if image {
                self.profile.image_fixed_us
            } else {
                self.profile.scan_fixed_us
            });
        }

        let mut trusted = cached.flatten();
        if image && trusted.is_none() {
            let protected = scan::trusted(path);
            trusted = Some(protected);
            if !protected && self.profile.untrusted_image_ms > 0 {
                thread::sleep(Duration::from_millis(self.profile.untrusted_image_ms));
            }
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, trusted);
        } else if !hit {
            self.cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, trusted);
        }
        if hit
            && launch
            && trusted == Some(false)
            && self.profile.untrusted_exec_policy == ExecPolicy::EveryLaunch
        {
            self.cpu.burn(self.profile.image_fixed_us);
        }
        obs.trusted = trusted;
        (Status::Ok, hit)
    }
}

pub(crate) fn file_id(body: Body<'_>) -> Option<Identity> {
    match body {
        Body::ProcStart { id, .. }
        | Body::Image { id, .. }
        | Body::Open { id, .. }
        | Body::CloseWritten { id, .. } => Some(id),
        _ => None,
    }
}

pub(crate) fn kind_name(body: Body<'_>) -> &'static str {
    match body {
        Body::ProcStart { .. } => "PROC_START",
        Body::Image { .. } => "IMAGE",
        Body::Open { .. } => "OPEN",
        Body::CloseWritten { .. } => "CLOSE_WRITTEN",
        Body::Pipe { .. } => "PIPE",
        Body::Bye { .. } => "BYE",
        Body::BumpGeneration => "BUMP_GENERATION",
        Body::Flush => "FLUSH",
    }
}

fn fd_path(pid: i32, fd: i32) -> PathBuf {
    PathBuf::from(format!("/proc/{pid}/fd/{fd}"))
}

fn image_path(pid: i32, path: &[u8]) -> PathBuf {
    let path = Path::new(OsStr::from_bytes(path));
    if path.is_absolute() {
        path.to_owned()
    } else {
        let cwd = PathBuf::from(format!("/proc/{pid}/cwd"));
        fs::read_link(&cwd).unwrap_or(cwd).join(path)
    }
}
