use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::num::NonZeroUsize;
use std::path::{self, PathBuf};
use std::process::{Command, ExitCode, Output, Stdio};
use std::time::Instant;
use std::{env, fs};

use clap::Parser;
use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
type Variants = BTreeMap<String, Vec<String>>;

#[derive(Parser)]
#[command(about = "Benchmark Git commands using the bench/*.toml files in the current directory.")]
struct Args {
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    out: PathBuf,
    #[arg(long, value_delimiter = ',', default_value = "a0,b")]
    variants: Vec<String>,
    #[arg(long, default_value = "5")]
    runs: NonZeroUsize,
    #[arg(long)]
    preload: Option<PathBuf>,
    #[arg(long, requires = "preload")]
    proc_tax_ms: Option<u64>,
    #[arg(long, requires = "preload")]
    open_tax_us: Option<u64>,
}

#[derive(Deserialize)]
struct Scenarios {
    scenario: Vec<Scenario>,
}

#[derive(Deserialize)]
struct Scenario {
    name: String,
    args: Vec<String>,
    #[serde(default)]
    prepare: Vec<Vec<String>>,
    #[serde(default)]
    restore: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Serialize)]
struct Sample {
    seconds: f64,
    processes: u32,
    matches_a0: bool,
}

#[derive(Serialize)]
struct Cell<'a> {
    variant: &'a str,
    scenario: &'a str,
    mismatch: bool,
    runs: Vec<Sample>,
}

struct Bench<'a> {
    args: &'a Args,
    config: PathBuf,
    log: PathBuf,
    git: &'a [String],
}

impl Bench<'_> {
    fn command(&self, prefix: &[String], args: &[String]) -> Result<Command> {
        let (program, flags) = prefix.split_first().ok_or("empty variant command")?;
        let override_path = match program.as_str() {
            "git" => env::var_os("GITD_BENCH_GIT"),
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
            .env("GIT_CONFIG_NOSYSTEM", "1")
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

    fn measure(&self, prefix: &[String], scenario: &Scenario) -> Result<(Output, Sample)> {
        let measured = self.fixture(&scenario.prepare).and_then(|()| {
            fs::write(&self.log, [])?;
            let mut command = self.command(prefix, &scenario.args)?;
            if let Some(preload) = &self.args.preload {
                command
                    .env("LD_PRELOAD", preload)
                    .env("SPAWN_TAX_LOG", &self.log)
                    .env(
                        "SPAWN_TAX_PROC_MS",
                        self.args.proc_tax_ms.unwrap_or(0).to_string(),
                    )
                    .env(
                        "SPAWN_TAX_OPEN_US",
                        self.args.open_tax_us.unwrap_or(0).to_string(),
                    );
            } else {
                command.env("GIT_TRACE2_EVENT", &self.log);
            }
            let start = Instant::now();
            let output = command.output()?;
            let seconds = start.elapsed().as_secs_f64();
            let log = fs::read(&self.log)?;
            let events = log.split(|byte| *byte == b'\n');
            let processes = if self.args.preload.is_some() {
                events.filter(|line| line.starts_with(b"P ")).count()
            } else {
                1 + events
                    .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
                    .filter(|event| event["event"] == "child_start")
                    .count()
            };
            Ok((
                output,
                Sample {
                    seconds,
                    processes: processes.try_into()?,
                    matches_a0: true,
                },
            ))
        });
        self.fixture(&scenario.restore)?;
        measured
    }
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    f64::midpoint(values[middle], values[(values.len() - 1) / 2])
}

fn report(args: &Args, cells: &[Cell<'_>]) -> Result<()> {
    let columns = args.variants.join(" | ");
    let dividers = " --- |".repeat(args.variants.len());
    let mut summary = format!("| Scenario | {columns} |\n| --- |{dividers}\n");
    for row in cells.chunks(args.variants.len()) {
        write!(summary, "| {} |", row[0].scenario)?;
        for cell in row {
            if cell.mismatch {
                write!(summary, " mismatch |")?;
            } else {
                let ms = median(cell.runs.iter().map(|run| run.seconds * 1000.0).collect());
                let processes = median(
                    cell.runs
                        .iter()
                        .map(|run| f64::from(run.processes))
                        .collect(),
                );
                write!(summary, " {ms:.3} ms / {processes} proc |")?;
            }
        }
        summary.push('\n');
    }
    fs::write(args.out.join("summary.md"), summary)?;
    serde_json::to_writer_pretty(fs::File::create(args.out.join("results.json"))?, cells)?;
    Ok(())
}

fn run(mut args: Args) -> Result<()> {
    if let Some(preload) = &mut args.preload {
        if !cfg!(target_os = "linux") {
            return Err("--preload is Linux-only".into());
        }
        *preload = fs::canonicalize(&*preload)?;
    }
    let variants: Variants = toml::from_str(&fs::read_to_string("bench/variants.toml")?)?;
    let scenarios: Scenarios = toml::from_str(&fs::read_to_string("bench/scenarios.toml")?)?;
    let git = variants.get("a0").ok_or("missing a0 variant")?;
    let selected = args
        .variants
        .iter()
        .map(|name| {
            variants
                .get(name)
                .ok_or_else(|| format!("unknown variant {name:?}"))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;

    fs::create_dir_all(&args.out)?;
    let scratch = tempfile::tempdir_in(path::absolute(&args.out)?)?;
    let bench = Bench {
        args: &args,
        config: scratch.path().join("gitconfig"),
        log: scratch.path().join("process.log"),
        git,
    };
    fs::write(&bench.config, [])?;

    let mut cells = Vec::new();
    for scenario in &scenarios.scenario {
        let mut row: Vec<_> = args
            .variants
            .iter()
            .map(|variant| Cell {
                variant,
                scenario: &scenario.name,
                mismatch: false,
                runs: Vec::new(),
            })
            .collect();
        for _ in 0..args.runs.get() {
            let (reference, baseline) = bench.measure(git, scenario)?;
            for (cell, prefix) in row.iter_mut().zip(&selected) {
                let sample = if cell.variant == "a0" {
                    baseline
                } else {
                    let (output, mut sample) = bench.measure(prefix, scenario)?;
                    sample.matches_a0 =
                        output.status == reference.status && output.stdout == reference.stdout;
                    sample
                };
                cell.mismatch |= !sample.matches_a0;
                cell.runs.push(sample);
            }
        }
        cells.extend(row);
    }
    report(&args, &cells)
}

fn main() -> ExitCode {
    if let Err(error) = run(Args::parse()) {
        let _ = writeln!(io::stderr().lock(), "gitd-bench: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
