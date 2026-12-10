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
    pub(crate) fn command(&self, prefix: &[String], args: &[String]) -> Result<Command> {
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
                .env_remove("LD_PRELOAD")
                .env_remove("LD_AUDIT")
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
        if self.args.profile.is_none() && Self::forced(variant, prefix, scenario) {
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
        let command = self.invocation(variant, prefix, scenario)?;
        self.timed(command, scenario)
    }

    pub(crate) fn profiled_command(
        &self,
        prefix: &[String],
        scenario: &Scenario,
        socket: &std::path::Path,
    ) -> Result<Command> {
        let mut command = self.invocation("", prefix, scenario)?;
        command
            .env_remove("LD_AUDIT")
            .env_remove("GITC_FORCE_DAEMON")
            .env_remove("GITD_DISABLE")
            .env_remove("GITD_RUN_GIT")
            .env("SPAWN_TAX_STAT_US", "0")
            .env("SPAWN_TAX_AGENT", socket)
            .env("SPAWN_TAX_LOG", &self.log)
            .env("GITD_SOCKET", socket.with_extension("gitd"))
            .env("GITD_IDLE_MS", "1000");
        Ok(command)
    }

    pub(crate) fn timed(
        &self,
        mut command: Command,
        scenario: &Scenario,
    ) -> Result<(Output, Sample)> {
        let measured = self.fixture(&scenario.prepare).and_then(|()| {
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
            if shim {
                command.env("SPAWN_TAX_LOG", &self.log);
            } else {
                #[cfg(unix)]
                if forced {
                    self.trace_fallback(&mut command)?;
                } else {
                    command.env("GIT_TRACE2_EVENT", &self.log);
                }
                #[cfg(not(unix))]
                command.env("GIT_TRACE2_EVENT", &self.log);
            }
            let output = command.output()?;
            let log = fs::read(&self.log)?;
            let lines = log.split(|byte| *byte == b'\n');
            let (count, source, fallback) = if shim {
                let count = lines.filter(|line| line.starts_with(b"P ")).count();
                (count, "shim_exec", count > 1)
            } else {
                let events =
                    lines.filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok());
                let started = events.clone().any(|event| event["event"] == "start");
                let children = events
                    .filter(|event| event["event"] == "child_start")
                    .count();
                (1 + children, "trace2_estimate", started)
            };
            let route = forced.then(|| {
                if (cfg!(windows) && !shim)
                    || count == 0
                    || !same_output(&output, reference)
                    || !output.status.success()
                {
                    "unverified"
                } else if fallback {
                    "git"
                } else {
                    "daemon"
                }
            });
            Ok((count.try_into()?, source, route))
        });
        self.fixture(&scenario.restore)?;
        measured
    }
    #[cfg(unix)]
    fn trace_fallback(&self, command: &mut Command) -> Result<()> {
        use std::os::unix::fs::PermissionsExt as _;

        // Trace2 must be absent from the client and daemon environments.
        // Set it when gitc execs git, restoring the original executable search path.
        let path = env::var_os("PATH").ok_or("PATH is required to trace gitc fallback")?;
        let bin = self.log.with_extension("bin");
        fs::create_dir_all(&bin)?;
        let git = bin.join("git");
        fs::write(
            &git,
            "#!/bin/sh\nPATH=\"$GITD_BENCH_ORIGINAL_PATH\" GIT_TRACE2_EVENT=\"$GITD_BENCH_FALLBACK_LOG\" exec git \"$@\"\n",
        )?;
        fs::set_permissions(git, fs::Permissions::from_mode(0o700))?;
        command
            .env(
                "PATH",
                env::join_paths(std::iter::once(bin).chain(env::split_paths(&path)))?,
            )
            .env("GITD_BENCH_ORIGINAL_PATH", path)
            .env("GITD_BENCH_FALLBACK_LOG", &self.log);
        Ok(())
    }
}

pub(crate) fn same_output(left: &Output, right: &Output) -> bool {
    left.status == right.status && left.stdout == right.stdout && left.stderr == right.stderr
}
