mod args;
mod config;
mod measure;
mod profile;
mod report;
mod stats;

use std::error::Error;
use std::{fs, path};

pub use args::Args;
use config::ProcCounts;
use measure::{Bench, same_output};
use report::{Cell, report};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub fn list_forms() -> Result<()> {
    let examples = gitd_proto::form::examples();
    serde_json::to_writer(
        std::io::stdout().lock(),
        &examples.iter().map(|(_, args)| args).collect::<Vec<_>>(),
    )?;
    Ok(())
}

pub fn run(mut args: Args) -> Result<()> {
    if let Some(preload) = &mut args.preload {
        if !cfg!(target_os = "linux") {
            return Err("--preload is Linux-only".into());
        }
        *preload = fs::canonicalize(&*preload)?;
    }
    if let Some(preload) = &mut args.count_preload {
        *preload = fs::canonicalize(&*preload)?;
    }
    let (variants, scenarios, counts) = config::read(&args.scenarios, args.proc_counts.as_deref())?;
    let git = variants.get("a0").ok_or("missing a0 variant")?;
    let mut names: Vec<_> = args.variants.iter().map(String::as_str).collect();
    let baseline = names
        .iter()
        .position(|name| *name == "a0")
        .unwrap_or(names.len());
    if baseline == names.len() {
        names.push("a0");
    }
    let selected = names
        .iter()
        .map(|name| {
            variants
                .get(*name)
                .ok_or_else(|| format!("unknown variant {name:?}"))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;

    fs::create_dir_all(&args.out)?;
    fs::create_dir_all(".scratch")?;
    let scratch = tempfile::Builder::new()
        .prefix("gb-")
        .tempdir_in(path::absolute(".scratch")?)?;
    let bench = Bench {
        args: &args,
        config: scratch.path().join("gitconfig"),
        log: scratch.path().join("process.log"),
        git,
    };
    fs::write(&bench.config, [])?;

    let mut cells = Vec::new();
    for scenario in &scenarios.scenario {
        let mut row: Vec<_> = names
            .iter()
            .map(|variant| Cell::new(variant, &scenario.name))
            .collect();
        if let Some(path) = &args.profile {
            profile::measure(&bench, path, scratch.path(), scenario, &selected, &mut row)?;
            cells.extend(row.into_iter().take(args.variants.len()));
            continue;
        }
        let mut verified = None;
        for round in 0..args.runs.get() {
            let start = (baseline + round % row.len()) % row.len();
            let order = (start..row.len()).chain(0..start);
            let (outputs, samples): (Vec<_>, Vec<_>) = order
                .clone()
                .map(|index| bench.measure(names[index], selected[index], scenario))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .unzip();
            let reference = &outputs[(baseline + row.len() - start) % row.len()];
            for (index, (output, mut sample)) in order.zip(outputs.iter().zip(samples)) {
                sample.matches_a0 = same_output(output, reference);
                let cell = &mut row[index];
                cell.mismatch |= !sample.matches_a0;
                if round == 0 {
                    cell.first_ms = Some(sample.seconds * 1000.0);
                }
                cell.runs.push(sample);
            }
            verified = outputs
                .into_iter()
                .nth((baseline + row.len() - start) % row.len());
        }
        for (cell, prefix) in row.iter_mut().zip(&selected).take(args.variants.len()) {
            let audited = audit_count(counts.as_ref(), cell)?;
            let (count, source, route, images) = bench.count(
                cell.variant,
                prefix,
                scenario,
                audited,
                verified.as_ref().ok_or("missing reference output")?,
            )?;
            cell.proc_count = count;
            cell.proc_images = images;
            cell.proc_count_source = source;
            cell.route = if cell.mismatch && route.is_some() {
                Some("unverified")
            } else {
                route
            };
            cell.summarize();
        }
        cells.extend(row.into_iter().take(args.variants.len()));
    }
    report(&args, &cells)
}

fn audit_count(
    counts: Option<&ProcCounts>,
    cell: &Cell<'_>,
) -> std::result::Result<Option<u32>, String> {
    counts
        .map(|counts| {
            counts
                .get(cell.scenario)
                .and_then(|row| row.get(cell.variant))
                .copied()
                .filter(|count| *count > 0)
                .ok_or_else(|| {
                    format!(
                        "missing positive audit count for {}/{}",
                        cell.scenario, cell.variant
                    )
                })
        })
        .transpose()
}
