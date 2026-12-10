use std::path::{self, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Instant;
use std::{env, fs};

use crate::{Args, Result, config::Scenario, report::Sample};

pub(crate) struct Bench<'a> {
    pub args: &'a Args,
    pub config: PathBuf,
    pub log: PathBuf,
    pub git: &'a [String],
}

impl Bench<'_> {
    fn command(&self, prefix: &[String], args: &[String]) -> Result<Command> {
        let (program, flags) = prefix.split_first().ok_or("empty variant command")?;
        let override_path = match program.as_str() {
            "git" => env::var_os("GITD_BENCH_GIT"),
            "gitw" => env::var_os("GITD_BENCH_GITW"),
            "gitc" => env::var_os("GITD_BENCH_GITC"),
            _ => None,
        };
        let executable = PathBuf::from(override_path.unwrap_or_else(|| program.into()));
        let executable = if executable.components().count() > 1 {
            path::absolute(executable)?
        } else {
            executable
        };
        let mut command = Command::new(executable);
        command
            .args(flags)
            .args(args)
            .current_dir(&self.args.repo)
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env("GIT_PAGER", "cat")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_TRACE2_EVENT");
        Ok(command)
    }

    fn fixture(&self, commands: &[Vec<String>]) -> Result<()> {
        for args in commands {
            let status = self
                .command(self.git, args)?
                .stdin(Stdio::null())
                .status()?;
            if !status.success() {
                return Err(format!("fixture git {args:?}: {status}").into());
            }
        }
        Ok(())
    }

    fn forced(variant: &str, prefix: &[String], scenario: &Scenario) -> bool {
        // PR #25 handles these forms. The subject-format log in scenarios.toml stays with git.
        variant == "b"
            && prefix == ["gitc"]
            && (scenario.args == ["rev-parse", "HEAD"]
                || matches!(scenario.args.as_slice(), [log, n, _, format]
                    if log == "log" && n == "-n" && format == "--format=%H"))
    }

    fn invocation(&self, variant: &str, prefix: &[String], scenario: &Scenario) -> Result<Command> {
        let mut command = self.command(prefix, &scenario.args)?;
        command.env_remove("SPAWN_TAX_LOG");
        if Self::forced(variant, prefix, scenario) {
            command
                .env("GITC_FORCE_DAEMON", "1")
                .env_remove("GITD_DISABLE")
                .env_remove("GITD_RUN_GIT");
        }
        if let Some(preload) = &self.args.preload {
            command
                .env("LD_PRELOAD", preload)
                .env(
                    "SPAWN_TAX_PROC_MS",
                    self.args.proc_tax_ms.unwrap_or(0).to_string(),
                )
                .env(
                    "SPAWN_TAX_OPEN_US",
                    self.args.open_tax_us.unwrap_or(0).to_string(),
                );
        }
        Ok(command)
    }

    pub(crate) fn measure(
        &self,
        variant: &str,
        prefix: &[String],
        scenario: &Scenario,
    ) -> Result<(Output, Sample)> {
        let measured = self.fixture(&scenario.prepare).and_then(|()| {
            let mut command = self.invocation(variant, prefix, scenario)?;
            let start = Instant::now();
            let output = command.output()?;
            Ok((
                output,
                Sample {
                    seconds: start.elapsed().as_secs_f64(),
                    matches_a0: true,
                },
            ))
        });
        self.fixture(&scenario.restore)?;
        measured
    }

    pub(crate) fn count(
        &self,
        variant: &str,
        prefix: &[String],
        scenario: &Scenario,
        audited: Option<u32>,
        reference: &Output,
    ) -> Result<(u32, &'static str, Option<&'static str>)> {
        let forced = Self::forced(variant, prefix, scenario);
        if let Some(count) = audited {
            // The workflow audits an already started daemon for forced calls.
            let route = forced.then_some(if count == 1 { "daemon" } else { "git" });
            return Ok((count, "audit_4688", route));
        }
        let measured = self.fixture(&scenario.prepare).and_then(|()| {
            fs::write(&self.log, [])?;
            let mut command = self.invocation(variant, prefix, scenario)?;
            let shim = self.args.preload.is_some();
            let trace = self.log.with_extension("trace");
            if shim {
                command.env("SPAWN_TAX_LOG", &self.log);
            }
            if forced {
                // The daemon compares GIT_* environments. Set the trace target in
                // the shared config so this probe keeps the timed request's environment.
                fs::write(&trace, [])?;
                let target = trace.to_str().ok_or("non-Unicode trace path")?;
                let quoted = target.replace('\\', "\\\\").replace('"', "\\\"");
                fs::write(
                    &self.config,
                    format!("[trace2]\n\teventTarget = \"{quoted}\"\n"),
                )?;
            } else if !shim {
                command.env("GIT_TRACE2_EVENT", &self.log);
            }
            let output = command.output();
            if forced {
                fs::write(&self.config, [])?;
            }
            let output = output?;
            let trace_events = if !shim || forced {
                fs::read(if forced { &trace } else { &self.log })?
            } else {
                Vec::new()
            };
            let events = trace_events
                .split(|byte| *byte == b'\n')
                .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok());
            let route = forced.then(|| {
                if events.clone().any(|event| event["event"] == "start") {
                    "git"
                } else if output.status.success() && same_output(&output, reference) {
                    "daemon"
                } else {
                    "unverified"
                }
            });
            if shim {
                let count = fs::read(&self.log)?
                    .split(|byte| *byte == b'\n')
                    .filter(|line| line.starts_with(b"P "))
                    .count();
                Ok((count.try_into()?, "shim_exec", route))
            } else {
                let count = 1 + events
                    .filter(|event| event["event"] == "child_start")
                    .count();
                Ok((count.try_into()?, "trace2_estimate", route))
            }
        });
        self.fixture(&scenario.restore)?;
        measured
    }
}

pub(crate) fn same_output(left: &Output, right: &Output) -> bool {
    left.status == right.status && left.stdout == right.stdout && left.stderr == right.stderr
}
