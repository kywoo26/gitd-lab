use std::{collections::BTreeMap, fs, path::Path};

use serde::Deserialize;

use crate::Result;

pub(crate) type Variants = BTreeMap<String, Vec<String>>;
pub(crate) type ProcCounts = BTreeMap<String, BTreeMap<String, u32>>;

#[derive(Deserialize)]
pub(crate) struct Scenarios {
    pub scenario: Vec<Scenario>,
}

#[derive(Deserialize)]
pub(crate) struct Scenario {
    pub name: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub prepare: Vec<Vec<String>>,
    #[serde(default)]
    pub restore: Vec<Vec<String>>,
}

pub(crate) fn read(
    scenarios: &Path,
    proc_counts: Option<&Path>,
) -> Result<(Variants, Scenarios, Option<ProcCounts>)> {
    let variants = toml::from_str(&fs::read_to_string("bench/variants.toml")?)?;
    let scenarios = toml::from_str(&fs::read_to_string(scenarios)?)?;
    let proc_counts = proc_counts
        .map(|path| -> Result<_> { Ok(serde_json::from_slice(&fs::read(path)?)?) })
        .transpose()?;
    Ok((variants, scenarios, proc_counts))
}
