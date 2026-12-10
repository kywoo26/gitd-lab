use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};

use serde_json::{Value, json};

pub(crate) struct Row {
    operation: &'static str,
    first: u128,
    rest: Vec<u128>,
}

impl Row {
    pub(crate) fn new(operation: &'static str, mut samples: Vec<u128>) -> Self {
        let first = samples.remove(0);
        samples.sort_unstable();
        Self {
            operation,
            first,
            rest: samples,
        }
    }

    fn median(&self) -> u128 {
        let middle = self.rest.len() / 2;
        u128::midpoint(self.rest[(self.rest.len() - 1) / 2], self.rest[middle])
    }

    fn p90(&self) -> u128 {
        self.rest[(self.rest.len() * 9).div_ceil(10) - 1]
    }

    fn small(&self) -> bool {
        self.rest.len() < 10
    }

    fn json(&self) -> Value {
        json!({
            "operation": self.operation, "repeat_n": self.rest.len(), "first_ns": self.first,
            "median_ns": self.median(), "p90_ns": self.p90(),
            "max_ns": self.rest.last(), "small_sample": self.small(),
        })
    }
}

pub(crate) fn milliseconds(ns: u128) -> String {
    // Round before inserting the decimal point, preserving the JSON's integer samples.
    let (scale, digits) = if ns < 1_000_000 {
        (1_000, 3)
    } else {
        (10_000, 2)
    };
    let rounded = (ns + scale / 2) / scale;
    let power = 1_000_000 / scale;
    format!("{}.{:0digits$}", rounded / power, rounded % power)
}

pub(crate) fn table(out: &mut impl Write, rows: &[Row]) -> io::Result<()> {
    writeln!(
        out,
        "| operation | repeat n | first ms | median ms | p90 ms | max ms | sample |"
    )?;
    writeln!(out, "|---|---:|---:|---:|---:|---:|---|")?;
    for row in rows {
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} |",
            row.operation,
            row.rest.len(),
            milliseconds(row.first),
            milliseconds(row.median()),
            milliseconds(row.p90()),
            milliseconds(row.rest[row.rest.len() - 1]),
            if row.small() { "small" } else { "" },
        )?;
    }
    Ok(())
}

pub(crate) fn document(started: u64, git: Option<&str>, rows: &[Row]) -> Value {
    let version = if cfg!(windows) {
        crate::process::query(Path::new("cmd.exe"), &["/d", "/c", "ver"])
    } else {
        fs::read_to_string("/proc/sys/kernel/osrelease").ok()
    };
    let version = version.as_deref().and_then(|text| {
        text.split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|part| {
                part.contains('.') && part.as_bytes().first().is_some_and(u8::is_ascii_digit)
            })
    });
    json!({
        "os": env::consts::OS, "os_version": version,
        "cpu_count": std::thread::available_parallelism().ok().map(std::num::NonZeroUsize::get),
        "git_version": git, "unix_time_s": started,
        "measurements": rows.iter().map(Row::json).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_is_excluded_and_p90_uses_nearest_rank() {
        let row = Row::new("test", vec![99, 10, 1, 8, 3, 6, 5, 4, 7, 2, 9]);
        assert_eq!(row.first, 99);
        assert_eq!(row.median(), 5);
        assert_eq!(row.p90(), 9);
        assert!(!row.small());
    }

    #[test]
    fn json_shape() {
        let value = document(123, None, &[Row::new("stat", vec![8, 2, 4])]);
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), 6);
        assert_eq!(value["os"], env::consts::OS);
        assert!(object.contains_key("os_version"));
        assert!(object.contains_key("cpu_count"));
        assert_eq!(value["git_version"], Value::Null);
        assert_eq!(value["unix_time_s"], 123);
        assert_eq!(
            value["measurements"],
            json!([{
                "operation": "stat", "repeat_n": 2, "first_ns": 8,
                "median_ns": 3, "p90_ns": 4, "max_ns": 4, "small_sample": true,
            }])
        );
    }
}
