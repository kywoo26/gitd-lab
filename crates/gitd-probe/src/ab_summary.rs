use std::io::{self, Write};

use crate::{ab_report::Sample, report::milliseconds};

pub(crate) fn write(
    out: &mut impl Write,
    names: [&str; 4],
    series: [Option<&[Sample]>; 4],
    baseline: &[Sample],
    calls: usize,
) -> io::Result<()> {
    let (mut loops, mut counts, mut native) = (Vec::new(), Vec::new(), Vec::new());
    for (name, samples) in names.into_iter().zip(series) {
        let Some(samples) = samples else {
            loops.push(format!("{name} 건너뜀"));
            counts.push(format!("{name} 건너뜀"));
            native.push(format!("{name} 건너뜀"));
            continue;
        };
        let mut passed_loops = Vec::new();
        let mut path_loops = Vec::new();
        let (mut native_ns, mut path_ns) = (0, 0);
        let (mut direct, mut fallback, mut git, mut unknown, mut mismatches) = (0, 0, 0, 0, 0);
        for (measured, reference) in samples
            .chunks_exact(calls)
            .zip(baseline.chunks_exact(calls))
        {
            let (mut elapsed, mut path, mut matched) = (0, 0, false);
            for (sample, reference) in measured.iter().zip(reference) {
                match sample.route {
                    "native" => direct += 1,
                    "fallback" => fallback += 1,
                    "git" => git += 1,
                    _ => unknown += 1,
                }
                if sample.reply != reference.reply {
                    mismatches += 1;
                    continue;
                }
                matched = true;
                elapsed += sample.ns;
                path += reference.ns;
                if sample.route == "native" {
                    native_ns += sample.ns;
                    path_ns += reference.ns;
                }
            }
            if matched {
                passed_loops.push(elapsed);
                path_loops.push(path);
            }
        }
        let comparison = median(&mut passed_loops)
            .zip(median(&mut path_loops))
            .map_or_else(
                || "—".to_owned(),
                |(ns, path)| format!("{} ms ({})", milliseconds(ns), ratio(ns, path)),
            );
        loops.push(format!("{name} {comparison}"));
        let extra = if unknown == 0 {
            String::new()
        } else {
            format!("/미확인 {unknown}")
        };
        counts.push(format!(
            "{name} {direct}/{fallback}/{git}/{mismatches}{extra}"
        ));
        let comparison = if path_ns == 0 {
            "—".to_owned()
        } else {
            format!(
                "{} ms / PATH {} ms ({})",
                milliseconds(native_ns),
                milliseconds(path_ns),
                ratio(native_ns, path_ns)
            )
        };
        native.push(format!("{name} {comparison}"));
    }
    writeln!(
        out,
        "\n- 한 바퀴 중앙값 (PATH git 대비) · {}",
        loops.join(" · ")
    )?;
    writeln!(
        out,
        "- 건수 (직접/fallback/git/불일치) · {}",
        counts.join(" · ")
    )?;
    writeln!(
        out,
        "- 직접 처리 합계 (동일 호출의 PATH git 대비) · {}",
        native.join(" · ")
    )
}

fn median(times: &mut [u128]) -> Option<u128> {
    times.sort_unstable();
    let last = times.len().checked_sub(1)?;
    Some(u128::midpoint(times[last / 2], times[times.len() / 2]))
}

fn ratio(ns: u128, path: u128) -> String {
    if path == 0 {
        return "—".to_owned();
    }
    let hundredths = (ns * 100 + path / 2) / path;
    format!("{}.{:02}×", hundredths / 100, hundredths % 100)
}
