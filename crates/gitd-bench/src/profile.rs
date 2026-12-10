use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use serde::Serialize;
use serde_json::Value;

use crate::{
    Result,
    config::Scenario,
    measure::{Bench, same_output},
    report::Cell,
};

#[derive(Default, Serialize)]
struct Shim {
    starts: u32,
    open: u64,
    stat: u64,
    wait_us: u64,
    service_us: u64,
    agent_unavailable: u64,
}

impl Shim {
    fn from_log(log: &str) -> Result<Self> {
        let mut totals = Self::default();
        for line in log.lines() {
            if line.starts_with("P ") {
                totals.starts += 1;
            } else if line.starts_with("O ") {
                let values = line
                    .split_whitespace()
                    .skip(2)
                    .map(str::parse)
                    .collect::<std::result::Result<Vec<u64>, _>>()?;
                let [open, stat, _, _, _, wait, service, _, unavailable] = values.as_slice() else {
                    return Err("expected v2 shim counters".into());
                };
                totals.open += open;
                totals.stat += stat;
                totals.wait_us += wait;
                totals.service_us += service;
                totals.agent_unavailable += unavailable;
            }
        }
        Ok(totals)
    }
}

#[derive(Serialize)]
pub(crate) struct AgentReport {
    pub profile: String,
    summary: Value,
    shim: Vec<Shim>,
    agent_unavailable: u64,
    missing_proc_start: u64,
}

impl AgentReport {
    pub(crate) fn valid(&self) -> bool {
        self.agent_unavailable == 0
            && self.missing_proc_start == 0
            && self.shim.iter().all(|sample| sample.starts > 0)
    }
}

struct Agent {
    child: Child,
    exe: PathBuf,
    socket: PathBuf,
}

impl Agent {
    fn command(exe: &Path) -> Command {
        let mut command = Command::new(exe);
        command.env_remove("LD_PRELOAD").env_remove("LD_AUDIT");
        command
    }

    fn start(socket: PathBuf, profile: &Path, log: &Path) -> Result<Self> {
        let exe = env::current_exe()?.with_file_name("spawn-tax-agent");
        let child = Self::command(&exe)
            .arg(&socket)
            .arg(profile)
            .arg(log)
            .stdout(Stdio::piped())
            .spawn()?;
        let mut agent = Self { child, exe, socket };
        let stdout = agent.child.stdout.take().ok_or("missing agent stdout")?;
        let mut ready = String::new();
        BufReader::new(stdout).read_line(&mut ready)?;
        if !ready.starts_with("ready ") {
            return Err("spawn-tax-agent failed before ready".into());
        }
        Ok(agent)
    }

    fn finish(mut self) -> Result<()> {
        let daemon_socket = self.socket.with_extension("gitd");
        let deadline = Instant::now() + Duration::from_secs(5);
        while daemon_socket.exists() {
            if Instant::now() >= deadline {
                return Err("benchmark daemon did not exit after its idle timeout".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
        if !Self::command(&self.exe)
            .arg("--flush")
            .arg(&self.socket)
            .status()?
            .success()
            || !self.child.wait()?.success()
        {
            return Err("spawn-tax-agent flush failed".into());
        }
        Ok(())
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn measure(
    bench: &Bench<'_>,
    profile: &Path,
    scratch: &Path,
    scenario: &Scenario,
    selected: &[&Vec<String>],
    row: &mut [Cell<'_>],
) -> Result<()> {
    let mut reference = bench.command(bench.git, &scenario.args)?;
    reference.env_remove("LD_PRELOAD").env_remove("LD_AUDIT");
    let (reference, _) = bench.timed(reference, scenario)?;
    let name = profile.file_stem().ok_or("profile needs a file name")?;
    for (cell, prefix) in row.iter_mut().zip(selected).take(bench.args.variants.len()) {
        fs::write(&bench.log, [])?;
        let agent_log = scratch.join("agent.jsonl");
        let agent = Agent::start(scratch.join("a"), profile, &agent_log)?;
        let mut shim = Vec::new();
        let mut previous = 0;
        for _ in 0..bench.args.runs.get() {
            let command = bench.profiled_command(prefix, scenario, &agent.socket)?;
            let (output, mut sample) = bench.timed(command, scenario)?;
            sample.matches_a0 = same_output(&output, &reference);
            cell.mismatch |= !sample.matches_a0;
            cell.runs.push(sample);
            let log = fs::read(&bench.log)?;
            shim.push(Shim::from_log(&String::from_utf8_lossy(&log[previous..]))?);
            previous = log.len();
        }
        agent.finish()?;
        let log = fs::read_to_string(&agent_log)?;
        let summary: Value = serde_json::from_str(log.lines().last().ok_or("empty agent log")?)?;
        let starts = summary["counts_by_kind"]["PROC_START"]["requests"]
            .as_u64()
            .unwrap_or(0);
        let shim_total = Shim::from_log(&fs::read_to_string(&bench.log)?)?;
        let agent = AgentReport {
            profile: name.to_string_lossy().into_owned(),
            summary,
            shim,
            agent_unavailable: shim_total.agent_unavailable,
            missing_proc_start: u64::from(shim_total.starts).saturating_sub(starts),
        };
        cell.proc_count = agent.shim.last().map_or(0, |sample| sample.starts);
        cell.proc_count_source = "shim_exec_last";
        if !cell.mismatch && agent.valid() {
            cell.first_ms = cell.runs.first().map(|sample| sample.seconds * 1000.0);
            cell.summarize();
        } else {
            cell.runs.clear();
        }
        cell.agent = Some(agent);
    }
    Ok(())
}
