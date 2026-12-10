"""Run R11 T8/T9/T13 on Linux. Use release binaries and a read-only cargo checkout."""
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys

repo, out = sys.argv[1:]
out = Path(out)
out.mkdir(parents=True, exist_ok=True)
env = {key: value for key, value in os.environ.items()
       if key not in {"LD_PRELOAD", "LD_AUDIT"} and not key.startswith("SPAWN_TAX_")}
env["SPAWN_TAX_JITTER_PCT"] = "0"
preload = ["--preload", "target/release/libspawn_tax.so"]


def run(name, options, scenarios="bench/scenarios.toml"):
    dest = out / name
    subprocess.run(["target/release/gitd-bench", "--repo", repo, "--out", dest,
                    "--variants", "a0", "--scenarios", scenarios, *options],
                   env=env, check=True)
    cells = json.loads((dest / "results.json").read_text())
    if any(cell["mismatch"] or cell["repeat_median_ms"] is None for cell in cells):
        raise RuntimeError(f"{name}: invalid timing")
    return {cell["scenario"]: cell for cell in cells}


subset = out / "equivalence.toml"
subset.write_text('[[scenario]]\nname = "rev-parse"\nargs = ["rev-parse", "HEAD"]\n')
plain = run("p0", [])
p0x = run("p0x", [*preload, "--profile", "bench/profiles/p0x.toml"])
v1 = run("v1-equivalent", [*preload, "--proc-tax-ms", "100", "--open-tax-us", "100"], subset)
v2 = run("v2-equivalent", [*preload, "--profile", "bench/profiles/t9.toml"], subset)


def median(cells, scenario):
    return cells[scenario]["repeat_median_ms"]


lines = ["| T8 scenario | P0 ms | P0′ ms | Δ ms | Within R11 target |",
         "| --- | ---: | ---: | ---: | --- |"]
for scenario in ["rev-parse", "status", "submodule"]:
    base, measured = median(plain, scenario), median(p0x, scenario)
    delta = measured - base
    limit = {"rev-parse": 1, "status": base * .05}.get(scenario)
    verdict = "—" if limit is None else str(delta <= limit)
    lines.append(f"| {scenario} | {base:.3f} | {measured:.3f} | {delta:+.3f} | {verdict} |")

rev = "rev-parse"
base = median(plain, rev)
v1_delta, v2_delta = median(v1, rev) - base, median(v2, rev) - base
accounted = statistics.median((s["wait_us"] + s["service_us"]) / 1000
                              for s in v2[rev]["agent"]["shim"][1:])
lines += ["", "| Test | Reference ms | Observed ms | Relative error | Within target |",
          "| --- | ---: | ---: | ---: | --- |"]
for test, expected, actual, limit in [
    ("T9 (v1 vs v2 Δ)", v1_delta, v2_delta, .1),
    ("T13 (wall Δ vs shim wait + service)", v2_delta, accounted, .15),
]:
    error = abs(actual / expected - 1)
    lines.append(f"| {test} | {expected:.3f} | {actual:.3f} | {error:.1%} | {error <= limit} |")
(out / "checks.md").write_text("\n".join(lines) + "\n")
