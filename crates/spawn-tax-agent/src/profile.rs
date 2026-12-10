use std::io;

use serde::{Deserialize, Serialize};
use spawn_tax_wire::{ProcConfig, WriteScan};
use toml::Value;

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Profile {
    pub workers: usize,
    pub req_fixed_us: u64,
    pub proc_sync_us: u64,
    pub scan_fixed_us: u64,
    pub image_fixed_us: u64,
    pub scan_mbps: f64,
    pub scan_max_bytes: u64,
    pub untrusted_image_ms: u64,
    pub untrusted_exec_policy: ExecPolicy,
    pub write_scan: WriteMode,
    pub cache_entries: usize,
    pub pipe_us: u64,
    pub stat_us: u64,
    pub rename_us: u64,
    #[serde(flatten, skip_serializing)]
    deferred: toml::Table,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecPolicy {
    #[default]
    Cached,
    EveryLaunch,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    #[default]
    OnClose,
    OnNextOpen,
    Off,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            workers: 1,
            req_fixed_us: 0,
            proc_sync_us: 0,
            scan_fixed_us: 0,
            image_fixed_us: 0,
            scan_mbps: 0.0,
            scan_max_bytes: 0,
            untrusted_image_ms: 0,
            untrusted_exec_policy: ExecPolicy::Cached,
            write_scan: WriteMode::OnClose,
            cache_entries: 1024,
            pipe_us: 0,
            stat_us: 0,
            rename_us: 0,
            deferred: toml::Table::new(),
        }
    }
}

impl Profile {
    pub fn parse(input: &str) -> io::Result<Self> {
        let profile: Self =
            toml::from_str(input).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        if profile.workers == 0
            || !profile.scan_mbps.is_finite()
            || profile.scan_mbps.is_sign_negative()
        {
            return Err(invalid(
                "workers must be positive and scan_mbps must be finite and nonnegative",
            ));
        }
        for (name, value) in &profile.deferred {
            let disabled = match name.as_str() {
                "async_prefix" => value.as_str() == Some(""),
                "inject_policy" | "stall_blocks_worker" => value.as_bool() == Some(false),
                "stall_prob" => matches!(value, Value::Integer(0)) || value.as_float() == Some(0.0),
                "telemetry_threads"
                | "proc_event_cpu_us"
                | "file_event_cpu_us"
                | "pipe_event_cpu_us"
                | "telemetry_queue_max"
                | "inject_modules"
                | "inject_module_kb"
                | "inject_init_us"
                | "policy_us"
                | "drm_header_bytes"
                | "drm_open_us"
                | "stall_ms" => value.as_integer() == Some(0),
                _ => return Err(invalid(&format!("unknown profile key {name}"))),
            };
            if !disabled {
                return Err(invalid(&format!(
                    "unsupported profile setting {name} = {value}"
                )));
            }
        }
        Ok(profile)
    }

    pub fn proc_config(&self) -> ProcConfig {
        let write_scan = match self.write_scan {
            WriteMode::OnClose => WriteScan::OnClose,
            WriteMode::OnNextOpen => WriteScan::OnNextOpen,
            WriteMode::Off => WriteScan::Off,
        };
        ProcConfig {
            write_scan,
            stat_us: self.stat_us,
            rename_us: self.rename_us,
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_accepts_p0_and_rejects_unavailable_costs() {
        let p0 = Profile::parse(include_str!("../profiles/p0-prime.toml")).unwrap();
        assert_eq!(p0.scan_mbps.to_bits(), 0.0_f64.to_bits());
        assert_eq!(p0.proc_config().write_scan, WriteScan::OnClose);
        let profile =
            Profile::parse("workers = 2\nscan_mbps = 50\nwrite_scan = 'on_next_open'").unwrap();
        assert_eq!(profile.workers, 2);
        assert_eq!(profile.scan_mbps.to_bits(), 50.0_f64.to_bits());
        assert_eq!(profile.proc_config().write_scan, WriteScan::OnNextOpen);
        for bad in [
            "workers=0",
            "scan_mbps=inf",
            "scan_mbps=-1.5",
            "write_scan='later'",
            "req_fxed_us=0",
            "async_prefix='/tmp'",
            "inject_policy=true",
            "stall_prob=0.1",
            "telemetry_threads=1",
            "drm_header_bytes=1",
            "inject_modules=1",
            "stall_ms=1",
        ] {
            assert!(Profile::parse(bad).is_err(), "{bad}");
        }
        assert!(
            Profile::parse(
                "async_prefix=''\ninject_policy=false\nstall_prob=0.0\ntelemetry_threads=0"
            )
            .is_ok()
        );
    }
}
