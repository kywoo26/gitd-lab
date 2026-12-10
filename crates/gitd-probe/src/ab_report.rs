use std::io::{self, Write};

use serde_json::{Value, json};

use crate::{ab_transport::Reply, report::milliseconds};

pub(crate) const LOOPS: usize = 4;

const NAMES: [&str; 12] = [
    "status -z -uall",
    "for-each-ref (upstream)",
    "config --get",
    "for-each-ref (objects)",
    "status --porcelain=v2 -b",
    "rev-parse HEAD",
    "diff --name-status",
    "log (VS Code)",
    "ls-files --stage",
    "cat-file -s",
    "show --textconv",
    "status (porcelain v2, all)",
];

pub(crate) struct Sample {
    pub ns: u128,
    pub route: &'static str,
    pub reply: Reply,
}

pub(crate) fn report(
    out: &mut impl Write,
    method: &str,
    forms: &[usize],
    samples: &[Sample],
    baseline: &[Sample],
) -> io::Result<Value> {
    let matched = |index: usize| samples[index].reply == baseline[index].reply;
    let mut rows = Vec::new();
    for form in 0..forms.iter().copied().max().map_or(0, |last| last + 1) {
        let indices = (0..samples.len()).filter(|i| forms[i % forms.len()] == form);
        let mut times = Vec::new();
        let mut routes = std::collections::BTreeSet::new();
        let mut outcomes = Vec::new();
        for i in indices {
            let sample = &samples[i];
            let equal = matched(i);
            routes.insert(sample.route);
            outcomes.push(json!({
                "matches": equal, "route": sample.route,
                "stdout_bytes": sample.reply.1.len(), "stderr_bytes": sample.reply.2.len(),
            }));
            times.push(equal.then_some(sample.ns));
        }
        let first = times.first().copied().flatten();
        let mut rest: Vec<_> = times.iter().skip(1).filter_map(|&ns| ns).collect();
        rest.sort_unstable();
        let (median, p90) = if rest.is_empty() {
            (None, None)
        } else {
            let n = rest.len();
            (
                Some(u128::midpoint(rest[(n - 1) / 2], rest[n / 2])),
                Some(rest[(n * 9).div_ceil(10) - 1]),
            )
        };
        let bad = times.iter().filter(|n| n.is_none()).count();
        let routes = routes.into_iter().collect::<Vec<_>>().join(", ");
        let status = if bad == 0 {
            "일치".to_owned()
        } else {
            format!("불일치 {bad}/{}", times.len())
        };
        writeln!(
            out,
            "| {method} | {}. {} | {routes} | {status} | {} | {} | {} |",
            form + 1,
            NAMES.get(form).copied().unwrap_or("—"),
            number(first),
            number(median),
            number(p90)
        )?;
        rows.push(json!({"form": form + 1, "first_ns": first, "median_ns": median, "p90_ns": p90, "calls": outcomes}));
    }
    let totals: Vec<_> = (0..LOOPS)
        .map(|cycle| {
            let mut valid = (cycle * forms.len()..(cycle + 1) * forms.len())
                .filter(|&i| matched(i))
                .peekable();
            valid.peek()?;
            Some(valid.map(|i| samples[i].ns).sum::<u128>())
        })
        .collect();
    Ok(json!({"method": method, "forms": rows, "loop_totals_ns": totals}))
}

pub(crate) fn number(ns: Option<u128>) -> String {
    ns.map_or_else(|| "—".to_owned(), milliseconds)
}

pub(crate) fn table(
    out_table: &mut impl Write,
    metadata: &Value,
    forms: &[usize],
    baseline: &[Sample],
    names: [&str; 4],
    series: [Option<&[Sample]>; 4],
) -> io::Result<Vec<Value>> {
    writeln!(out_table, "| 환경 | 값 |\n|---|---|")?;
    for key in [
        "git_version",
        "tracked_files",
        "packs",
        "commit_graph",
        "git_settings",
        "fsmonitor_disabled_for_reads",
    ] {
        writeln!(out_table, "| {key} | `{}` |", metadata[key])?;
    }
    writeln!(
        out_table,
        "\n| 방식 | 호출 | 경로 | 결과 | 첫 회 ms | 중앙값 ms | p90 ms |\n|---|---:|---|---|---:|---:|---:|"
    )?;
    let mut methods = Vec::new();
    for (method, samples) in names.into_iter().zip(series) {
        let value = if let Some(samples) = samples {
            report(out_table, method, forms, samples, baseline)?
        } else {
            writeln!(out_table, "| {method} | — | — | 건너뜀 | — | — | — |")?;
            json!({"method": method, "skipped": true})
        };
        methods.push(value);
    }
    writeln!(
        out_table,
        "\n| 방식 | 1바퀴 ms | 2바퀴 ms | 3바퀴 ms | 4바퀴 ms |\n|---|---:|---:|---:|---:|"
    )?;
    for method in &methods {
        write!(
            out_table,
            "| {} |",
            method["method"].as_str().unwrap_or_default()
        )?;
        for i in 0..LOOPS {
            let value = &method["loop_totals_ns"][i];
            write!(out_table, " {} |", number(value.as_u64().map(u128::from)))?;
        }
        writeln!(out_table)?;
    }
    super::ab_summary::write(out_table, names, series, baseline, forms.len())?;
    Ok(methods)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_output_is_visible_and_excluded_from_the_total() {
        let sample = |ns, byte| Sample {
            ns,
            route: "git",
            reply: Reply(Some(0), vec![byte], vec![]),
        };
        let baseline: Vec<_> = (0..LOOPS)
            .flat_map(|_| [sample(10, 1), sample(20, 2)])
            .collect();
        let measured: Vec<_> = (0..LOOPS)
            .flat_map(|_| [sample(10, 3), sample(20, 2)])
            .collect();
        let mut table = Vec::new();
        let result = report(&mut table, "gitc", &[0, 1], &measured, &baseline).unwrap();
        assert!(
            String::from_utf8(table)
                .unwrap()
                .contains("| gitc | 1. status -z -uall | git | 불일치 4/4 | — | — | — |")
        );
        assert_eq!(result["forms"][0]["calls"][0]["matches"], false);
        assert_eq!(result["loop_totals_ns"], json!([20, 20, 20, 20]));
    }
}
