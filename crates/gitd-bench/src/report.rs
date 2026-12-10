use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;

use serde::Serialize;

use crate::{Args, Result};

#[derive(Serialize)]
pub(crate) struct Sample {
    pub seconds: f64,
    pub pid: u32,
    pub started_ms: u128,
    pub route: Option<&'static str>,
    pub matches_a0: bool,
}

#[derive(Serialize)]
pub(crate) struct Cell<'a> {
    pub variant: &'a str,
    pub scenario: &'a str,
    pub mismatch: bool,
    pub first_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<crate::profile::AgentReport>,
    pub repeat_median_ms: Option<f64>,
    pub repeat_p90_ms: Option<f64>,
    pub proc_count: u32,
    pub proc_images: BTreeMap<String, u32>,
    pub proc_count_source: &'static str,
    pub route: Option<&'static str>,
    pub runs: Vec<Sample>,
}

impl<'a> Cell<'a> {
    pub(crate) fn new(variant: &'a str, scenario: &'a str) -> Self {
        Self {
            variant,
            scenario,
            mismatch: false,
            first_ms: None,
            agent: None,
            runs: Vec::new(),
            repeat_median_ms: None,
            repeat_p90_ms: None,
            proc_count: 0,
            proc_images: BTreeMap::new(),
            proc_count_source: "",
            route: None,
        }
    }

    pub(crate) fn summarize(&mut self) {
        let repeats = self
            .runs
            .iter()
            .skip(1)
            .map(|run| run.seconds * 1000.0)
            .collect();
        (self.repeat_median_ms, self.repeat_p90_ms) = crate::stats::repeats(repeats);
    }
}

fn summary(variants: &[String], cells: &[Cell<'_>]) -> Result<String> {
    let columns = variants.join(" | ");
    let dividers = " --- |".repeat(variants.len());
    let mut summary = format!("| Scenario | {columns} |\n| --- |{dividers}\n");
    for row in cells.chunks(variants.len()) {
        write!(summary, "| {} |", row[0].scenario)?;
        for cell in row {
            if cell.mismatch {
                write!(summary, " mismatch /")?;
            } else if cell.agent.as_ref().is_some_and(|agent| !agent.valid()) {
                write!(summary, " invalid agent run /")?;
            } else if let Some(first) = cell.first_ms {
                write!(summary, " first_ms {first:.3} /")?;
                if let (Some(median), Some(p90)) = (cell.repeat_median_ms, cell.repeat_p90_ms) {
                    write!(summary, " repeat median {median:.3} ms, p90 {p90:.3} ms /")?;
                }
            }
            write!(
                summary,
                " {} proc ({})",
                cell.proc_count, cell.proc_count_source
            )?;
            if let Some(route) = cell.route {
                write!(summary, " / {route}")?;
            }
            write!(summary, " |")?;
        }
        summary.push('\n');
    }
    summary.push_str("\n| Variant | Matches | Mismatches |\n| --- | --- | --- |\n");
    for variant in variants {
        let relevant = cells.iter().filter(|cell| cell.variant == variant);
        let mismatches = relevant.clone().filter(|cell| cell.mismatch).count();
        let matches = relevant.count() - mismatches;
        writeln!(summary, "| {variant} | {matches} | {mismatches} |")?;
    }
    if let Some(agent) = cells.iter().find_map(|cell| cell.agent.as_ref()) {
        writeln!(
            summary,
            "\nProfile: {}. Fresh agent and daemon socket per scenario/variant. First call is cold; later calls reuse the cache.",
            agent.profile
        )?;
    }
    Ok(summary)
}

pub(crate) fn report(args: &Args, cells: &[Cell<'_>]) -> Result<()> {
    fs::write(args.out.join("summary.md"), summary(&args.variants, cells)?)?;
    serde_json::to_writer_pretty(fs::File::create(args.out.join("results.json"))?, cells)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_distinguishes_first_repeats_and_count_source() {
        let mut cell = Cell {
            variant: "b",
            scenario: "rev-parse",
            mismatch: false,
            first_ms: Some(10.0),
            agent: None,
            repeat_median_ms: Some(2.0),
            repeat_p90_ms: Some(3.0),
            proc_count: 1,
            proc_images: BTreeMap::new(),
            proc_count_source: "audit_4688",
            route: Some("daemon"),
            runs: vec![],
        };
        let variants = ["b".into()];
        assert!(summary(&variants, std::slice::from_ref(&cell)).unwrap().contains(
            "first_ms 10.000 / repeat median 2.000 ms, p90 3.000 ms / 1 proc (audit_4688) / daemon"
        ));
        cell.mismatch = true;
        let invalid = summary(&variants, &[cell]).unwrap();
        assert!(invalid.contains("mismatch / 1 proc"));
        assert!(!invalid.contains("10.000"));
    }
}
