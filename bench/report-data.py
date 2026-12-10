#!/usr/bin/env python3
"""Build the Pages data from GitHub Actions measurement artifacts."""
import argparse
from collections import Counter
import json
import math
import re
from pathlib import Path
import statistics
import subprocess
import tempfile
from zipfile import ZipFile

from report_audit import WindowsAudit, sample_window
import report_m4

REPO = "kywoo26/gitd-lab"
OUTPUT = Path("docs/report/data")
VARIANTS = {"a0": "git", "a0w": "wrapper", "b": "gitc", "helper": "helper"}


def load(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def save(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")) + "\n", encoding="utf-8")


def stats(values):
    values = sorted(v for v in values if v is not None)
    n = len(values)
    if not n:
        return dict(median=None, p10=None, p90=None, n=0)
    return dict(median=statistics.median(values), p10=values[math.ceil(0.1 * n) - 1],
                p90=values[math.ceil(0.9 * n) - 1], n=n)


def route(value):
    return {"spawn": "git", "daemon git": "fallback"}.get(value, value)


def routes(samples):
    values = {route(sample.get("route")) for sample in samples}
    return next(iter(values)) if len(values) == 1 else "mixed" if values else None


def windows_audit(directory):
    path = directory / "audit-4688.json"
    if not path.is_file():
        return None
    try:
        data = load(path)
        # Older artifacts are raw arrays. Both formats require the C0 checks below.
        events = data if isinstance(data, list) else data["events"] if data["collected"] is True else []
        return WindowsAudit(events) if events else None
    except (ValueError, KeyError, TypeError):
        return None


def node_audit(directory, windows=None):
    by_mode = {}
    spans = directory / "modes.jsonl"
    if not spans.exists():
        return by_mode
    trace = directory / "shim.log"
    raw = trace.read_bytes() if trace.exists() else None
    for span in map(json.loads, spans.read_text(encoding="utf-8").splitlines()):
        if raw is not None:
            images = Counter(line.split(maxsplit=2)[2].rsplit(b"/", 1)[-1].decode("utf-8", "replace")
                             for line in raw[span["from"]:span["to"]].splitlines() if line.startswith(b"P "))
        elif windows is not None:
            root = windows.root(span["pid"], 0, span["start"], "node")
            # Mode spans are half-open: the next mode can start in the millisecond this one ends,
            # and a process created then (its helper or daemon) belongs to that next mode.
            images = windows.window({root}, span["start"], span["end"] - 1) if root is not None else None
        else:
            images = None
        by_mode.setdefault((span.get("subject"), span["mode"]), []).append(images)
    return by_mode


def form_samples(cell, helper=False):
    return ([dict(ms=row["ms"], route=row.get("route"), equal=row["equal"]) for row in cell["samples"]]
            if helper else [dict(ms=row["seconds"]*1000, route=row.get("route"), equal=row["matches_a0"])
                            for row in cell["runs"]])


def form_rows(directory, context, windows, process_rows, state=None):
    helpers_path = directory / "helper"
    helpers = load(helpers_path / "results.json") if helpers_path.exists() else []
    grouped = {row["name"]: (row, {}) for row in load(directory / "scenarios.json")}
    for cell in load(directory / "results.json"):
        grouped[cell["scenario"]][1][cell["variant"]] = cell
    for helper in helpers:
        grouped[helper["name"]][1]["helper"] = helper
    baselines = [sample for _, cells in grouped.values() for sample in cells["a0"]["runs"]]
    harness = windows.harness(baselines) if windows is not None else None
    daemons = windows.descendant_roots(harness, "gitd") if harness is not None else set()
    audit = node_audit(directory / "helper-audit" if context["os"] == "ubuntu" else helpers_path,
                       windows if harness is not None else None)
    for name, (scenario, cells) in grouped.items():
        pack = {VARIANTS[tag]: None for tag in VARIANTS}
        samples = {tag: form_samples(cell, tag == "helper") for tag, cell in cells.items()}
        mismatches = sum(max(sum(not v["equal"] for v in samples[tag]), int(cell.get("mismatch", False)))
                         for tag, cell in cells.items())
        for tag, cell in cells.items():
            rows = samples[tag]
            images = None
            if tag == "helper":
                audited_calls = audit.get((name, "C2"), [])
                observed_start = audited_calls and audited_calls[0] and audited_calls[0]["gitd"] > 0
                if audited_calls and (context["os"] == "ubuntu" or observed_start):
                    images = audited_calls[min(1, len(audited_calls)-1)]
            elif harness is not None and cell["runs"]:
                sample = cell["runs"][min(1, len(cell["runs"])-1)]
                root = windows.sample_root(sample, "gitc" if tag == "b" else "git")
                if root is not None:
                    roots = {root} | daemons if tag == "b" and sample["route"] != "git" else {root}
                    images = windows.window(roots, *sample_window(sample), include_roots=True)
            elif cell.get("proc_count_source", "").startswith("shim"):
                images = cell.get("proc_images") or None
            count = sum(images.values()) if images is not None else (
                cell.get("proc_count") if cell.get("proc_count_source", "").startswith("shim") else None)
            valid = rows if not mismatches else []
            series = stats([row["ms"] for row in valid[1:]])
            pack[VARIANTS[tag]] = dict(median_ms=series["median"], p10_ms=series["p10"], p90_ms=series["p90"],
                                       n=series["n"], first_ms=valid[0]["ms"] if valid else None,
                                       processes=count if valid else None)
            if tag in ("b", "helper"):
                pack[VARIANTS[tag]]["route"] = routes(rows)
            if count is not None and valid:
                process_rows.append(dict(os=context["os"], source="audit_4688" if context["os"] == "windows" else "shim",
                    subject=dict(kind="form", form=name, repo=context["repo"], defender=context["defender"], state=state),
                    mode=VARIANTS[tag], n_calls=1, total=count, by_image=images))
        yield {**context, "form": name, "argv": scenario["args"], "expect": scenario["expect"],
               "variants": pack, "mismatches": mismatches, **({"state": state} if state else {})}


def session_rows(directory, context, kind):
    data = load(directory / "results.json")
    for mode, counts in data["counts"].items():
        runs = [run for group in data["rounds"] for run in group if run["id"] == mode]
        first = stats(run["calls"][0].get("ms") for run in runs)
        later = stats(call.get("ms") for run in runs for call in run["calls"][1:])
        yield {**context, "cell": directory.parent.name, "calls": kind, "n_calls": len(runs[0]["calls"]),
               "concurrency": data["concurrency"], "helpers": data.get("maxConnections") or 1, "mode": mode,
               "session_ms": stats([run.get("ms") for run in runs]), "first_call_ms": first["median"],
               "later_call_ms": {k: later[k] for k in ("median", "p90")},
               "routes": dict(native=counts["native"], fallback=counts["fallback"], git=counts["git"]+counts["spawn"]),
               "mismatches": counts["mismatches"]}


def convert_probe(value):
    if isinstance(value, list):
        return [convert_probe(item) for item in value]
    if isinstance(value, dict):
        return {(key[:-3]+"_ms" if key.endswith("_ns") else key):
                ([v/1e6 if v is not None else None for v in item] if isinstance(item, list) else
                 item/1e6 if item is not None else None) if key.endswith("_ns") else convert_probe(item)
                for key, item in value.items()}
    return value


def probe_ab(path):
    data = convert_probe(load(path))
    for method in data["methods"]:
        for row in method["forms"]:
            row["mismatches"] = sum(not call["matches"] for call in row["calls"])
            if row["mismatches"]:
                for key in ("first_ms", "median_ms", "p90_ms"):
                    row[key] = None
        if any(row["mismatches"] for row in method["forms"]):
            method["loop_totals_ms"] = [None] * len(method["loop_totals_ms"])
    return data


def session_directories(directory):
    return (path for path in sorted(directory.glob("node*"))
            if not path.name.endswith("-audit") and (path/"results.json").is_file())


def session_subject(row):
    return dict(kind="session", calls=row["calls"], repo=row["repo"])


def session_images(samples):
    if not samples or any(counts is None for counts in samples):
        return None
    ranked = sorted(samples, key=lambda counts: sum(counts.values()))
    n = len(ranked)
    middle = ranked[(n - 1)//2:n//2 + 1]
    if len(middle) == 1:
        return middle[0]
    return {image: count / 2 for image, count in (middle[0] + middle[1]).items()}


def session_process(row, source, images):
    return dict(os=row["os"], source=source, subject=session_subject(row), mode=row["mode"],
                defender=row["defender"], cell=row["cell"], n_calls=row["n_calls"],
                total=sum(images.values()) if images is not None else None, by_image=images)


def simulations(directory, context, *, strict=False):
    condition = load(directory / "matrix.json")["condition"]
    delay = int(condition[6:-2]) if condition.startswith("delay-") else None
    profile = condition if delay is not None else {"p0x": "P0′", "p1": "P1", "p1b": "P1b", "p2": "P2"}[condition]
    spec = dict(model="v1" if delay is not None else "v2", profile=profile, delay_ms=delay,
                gitd_build="default", cell=directory.name)
    baseline = {(cell["scenario"], cell["variant"]): cell for cell in load(directory/"baseline-forms/results.json")}
    names = {r["name"]: r for r in load(directory/"forms/scenarios.json")}
    for cell in load(directory/"forms/results.json"):
        key = (cell["scenario"], cell["variant"])
        ref = baseline[key]
        rows = form_samples(cell) if not cell["mismatch"] and not ref["mismatch"] else []
        yield dict(**spec, subject=dict(kind="form", form=names[key[0]]["name"], repo=context["repo"],
                                       variant=VARIANTS[key[1]]), route=routes(rows),
                   first_ms=cell["first_ms"] if rows else None, ms=stats([row["ms"] for row in rows[1:]]),
                   baseline_ms=ref["repeat_median_ms"] if not ref["mismatch"] else None,
                   processes=cell["proc_count"] if rows else None,
                   mismatches=cell.get("mismatch_count", int(cell["mismatch"])))
    node = directory/"node"
    base = {row["mode"]: row["session_ms"]["median"]
            for row in session_rows(directory/"baseline-node", context, "read-loop")}
    if strict and not load(directory/"baseline-node/results.json")["valid"]:
        base = dict.fromkeys(base)
    counts = node_audit(node)
    data = load(node/"results.json")
    for row in session_rows(node, context, "read-loop"):
        mode = row["mode"]
        images = session_images(counts.get((None, mode), []))
        starts = [run["agent"]["summary"]["counts_by_kind"].get("PROC_START", {}).get("requests", 0)
                  for group in data["rounds"] for run in group if run["id"] == mode and run.get("agent")]
        total = sum(images.values()) if images is not None else (statistics.median(starts) if starts else None)
        valid = data["valid"] and base[mode] is not None
        yield dict(**spec, subject={**session_subject(row), "mode": mode},
                   ms=row["session_ms"] if valid else stats([]), baseline_ms=base[mode],
                   processes=total if valid else None, first_ms=row["first_call_ms"] if valid else None,
                   route=row["routes"], mismatches=row["mismatches"])


def baseline_sessions(directory, context, kind, windows, data, *, strict=False):
    os_name = context["os"]
    for node in session_directories(directory):
        rows = list(session_rows(node, context, kind))
        valid = load(node/"results.json")["valid"]
        if strict and not valid:
            for row in rows:
                row.update(session_ms=stats([]), first_call_ms=None, later_call_ms=dict(median=None, p90=None))
        data["sessions"].extend(rows)
        if node.name != "node" or not valid:
            continue
        audit = node_audit(node.with_name(node.name+"-audit") if os_name == "ubuntu" else node, windows)
        c0 = next(row for row in rows if row["mode"] == "C0")
        baseline = audit.get((None, "C0"), [])
        covered = len(baseline) == c0["session_ms"]["n"] and all(counts and counts["git"] >= c0["n_calls"] for counts in baseline)
        for row in rows:
            samples = audit.get((None, row["mode"]), [])
            if os_name == "windows" and (not covered or len(samples) != row["session_ms"]["n"]):
                samples = []
            images = session_images(samples)
            source = "audit_4688" if os_name == "windows" else "shim"
            data["processes"].append(session_process(row, source, images))


def build(run, artifacts, missing=(), *, strict=False):
    meta = dict(commit=run["head_sha"], run_url=run["html_url"], date=run["created_at"], runners={}, repos={},
                cells={}, missing=sorted(missing))
    data = dict(meta=meta, forms=[], sessions=[], simulator=[], processes=[], submodules=[], probe={})
    directories = sorted(artifacts.glob("matrix-*"), key=lambda path: ("-forms-" not in path.name, path.name))
    if not directories:
        raise ValueError("No M3 matrix artifacts found")
    for directory in directories:
        if directory.name in missing:
            continue
        spec = load(directory/"matrix.json")
        context = {key: spec[key] for key in ("os", "defender", "repo")}
        os_name, repo, kind = spec["os"], spec["repo"], spec["kind"]
        meta["repos"].setdefault(repo, spec["checkout"])
        fields = ("image", "git", "cpu", "defender_platform") if os_name == "windows" else ("image", "git", "cpu")
        runner = {key: spec[key] for key in fields}
        runner["git"] = runner["git"].removeprefix("git version ")
        cpu = runner["cpu"]
        runner["cpu"] = f"{cpu['model']} ({cpu['logical']} logical)"
        meta["runners"].setdefault(os_name, runner)
        verified = spec["verified"]
        if os_name == "windows":
            protection_path = directory/"protection.json"
            protection = load(protection_path) if protection_path.is_file() else {}
            if context["defender"] == "off":
                verified = verified and protection.get("realtime") is False
            else:
                verified = verified and protection.get("realtime") is True and protection.get("exclusions") == []
        meta["cells"][directory.name] = {**runner, **context, "kind": kind, "condition": spec["condition"],
                                        "settle": spec["checkout"]["settle"], "verified": verified}
        if not verified or spec["checkout"]["settle"]["racy_after"]:
            print(f"Omitting unverified cell {directory.name}")
            continue
        audit = windows_audit(directory) if os_name == "windows" else None
        if kind in ("forms", "submodules"):
            rows = list(form_rows(directory/"forms", context, audit, data["processes"]))
            data["forms"].extend(rows)
            if kind == "forms":
                data["forms"].extend(form_rows(directory/"writes", context, audit, data["processes"]))
            if (directory/"dirty-one").exists():
                data["submodules"].extend({**row, "state": "clean"} for row in rows if "status" in row["argv"])
                data["submodules"].extend(form_rows(directory/"dirty-one", context, audit, data["processes"], "dirty-one"))
            if (directory/"probe-probe.json").exists():
                data["probe"][os_name] = {key: convert_probe(load(directory/f"probe-{key}.json"))
                                           for key in ("probe", "calibrate")}
                data["probe"][os_name]["ab"] = probe_ab(directory/"probe-ab.json")
        elif kind == "sim":
            data["simulator"].extend(simulations(directory, context, strict=strict))
        else:
            baseline_sessions(directory, context, "read-loop" if kind.startswith("read-loop") else kind,
                              audit, data, strict=strict)
    return data


def measurement_ready(job):
    if job["status"] != "completed":
        return False
    if job["conclusion"] == "success":
        return True
    measured = uploaded = False
    for step in job["steps"]:
        name, result = step["name"], step["conclusion"]
        if name.startswith("Run py=") and result == "success":
            measured = True
        if name.startswith("Run actions/upload-artifact@") and result == "success":
            uploaded = True
        if result not in ("success", "skipped") and not (uploaded and name.startswith("Post Run ")):
            return False
    return measured and uploaded


def required_cells(jobs, missing):
    cells = {"matrix-" + job["name"].removeprefix("m3 / ").replace(" / ", "-"): measurement_ready(job)
             for job in jobs if job["name"].startswith(("m3 / ubuntu / ", "m3 / windows / "))}
    if unknown := missing - cells.keys():
        raise ValueError(f"Unknown matrix cells: {', '.join(sorted(unknown))}")
    required = cells.keys() - missing
    if incomplete := {name for name in required if not cells[name]}:
        raise ValueError(f"Incomplete matrix cells: {', '.join(sorted(incomplete))}")
    if not required:
        raise ValueError("No completed matrix cells to convert")
    return required


def download_artifacts(run_id, expected, root):
    catalog = json.loads(subprocess.check_output([
        "gh", "api", "-X", "GET", f"repos/{REPO}/actions/runs/{run_id}/artifacts?per_page=100",
    ]))["artifacts"]
    by_name = {name: [] for name in expected}
    for artifact in catalog:
        if not artifact["expired"] and artifact["name"] in by_name:
            by_name[artifact["name"]].append(artifact)
    if unavailable := {name for name, matches in by_name.items() if not matches}:
        raise ValueError(f"Missing matrix artifacts: {', '.join(sorted(unavailable))}")
    unique = sorted(name for name, matches in by_name.items() if len(matches) == 1)
    if unique:
        names = [arg for name in unique for arg in ("--name", name)]
        target = root if len(unique) > 1 else root/unique[0]
        subprocess.run(["gh", "run", "download", str(run_id), "-R", REPO, "--dir", str(target), *names], check=True)
    for name, matches in by_name.items():
        if len(matches) > 1:
            # A retry can upload a complete artifact alongside the earlier partial one.
            artifact = max(matches, key=lambda item: (item["created_at"], item["id"]))
            archive = root/f"{artifact['id']}.zip"
            with archive.open("wb") as output:
                subprocess.run(["gh", "api", "--allow-escape-sequences", "-X", "GET",
                                f"repos/{REPO}/actions/artifacts/{artifact['id']}/zip"], stdout=output, check=True)
            with ZipFile(archive) as files:
                files.extractall(root/name)
    if unavailable := expected - {path.name for path in root.iterdir() if path.is_dir()}:
        raise ValueError(f"Missing matrix artifacts: {', '.join(sorted(unavailable))}")
    return {name: max(matches, key=lambda item: (item["created_at"], item["id"]))["id"]
            for name, matches in sorted(by_name.items())}


def run_metadata(run_id):
    base = f"repos/{REPO}/actions/runs/{run_id}"
    def get(path):
        return json.loads(subprocess.check_output(["gh", "api", "-X", "GET", path]))
    return get(base), get(base + "/jobs?filter=latest&per_page=100")["jobs"]


def build_m4(args, root):
    require = report_m4.require
    require(args.git_run and args.app_run and not args.allow_missing,
            "M4 requires --git-run and --app-run. Use --missing-reason for omissions.")
    missing = {name: reason.strip() for name, _, reason in
               (item.partition("=") for item in args.missing_reason)}
    require(all(missing.values()) and len(missing) == len(args.missing_reason),
            "Each omitted artifact requires one nonempty reason")
    sources = {}
    git_data, app_data = {}, {}
    known = set()
    git_cells = {f"git-version-{os_name}-latest-{version}": (os_name, version)
                 for os_name in report_m4.OS for version in report_m4.VERSIONS}
    app_cells = {f"app-cost-linux-git-{version}": version for version in report_m4.VERSIONS}
    for kind, run_id in (("matrix", args.run), ("git", args.git_run), ("app", args.app_run)):
        directory = root/kind
        snapshot = directory/"source.json"
        if args.from_raw:
            raw = load(snapshot)
            run, jobs = raw["run"], raw["jobs"]
            require(run["id"] == run_id, f"Unexpected run in {snapshot}")
        else:
            run, jobs = run_metadata(run_id)
        require(run["head_sha"] == args.m4 and run["status"] == "completed",
                f"Run {run_id} must be completed at the selected SHA {args.m4}")
        if kind == "matrix":
            omitted = {name for name in missing if name.startswith("matrix-")}
            expected = set(required_cells(jobs, omitted)) | omitted
            require(len(expected) == 36, "Expected the 36 full matrix cells")
        else:
            expected = set(git_cells if kind == "git" else app_cells)
        known.update(expected)
        present = expected - missing.keys()
        if args.from_raw:
            ids = raw["artifacts"]
            require(ids.keys() == present and all((directory/name).is_dir() for name in present),
                    f"Selected artifacts differ from {snapshot}")
        else:
            directory.mkdir(exist_ok=True)
            ids = download_artifacts(run_id, present, directory) if present else {}
            save(snapshot, dict(run=run, jobs=jobs, artifacts=ids))
        sources[kind] = dict(run_url=run["html_url"], attempt=run["run_attempt"], date=run["created_at"],
                             jobs={job["name"]: dict(url=job["html_url"], conclusion=job["conclusion"])
                                   for job in jobs if job["conclusion"] != "skipped"},
                             artifacts={name: dict(id=ids[name], files={
                                 path.relative_to(directory/name).as_posix(): report_m4.digest(path)
                                 for path in sorted((directory/name).rglob("*")) if path.is_file()
                             }) for name in sorted(present)})
        if kind == "matrix":
            data = build(run, directory, omitted, strict=True)
        elif kind == "git":
            for name, (os_name, version) in git_cells.items():
                if name not in present:
                    continue
                path = directory/name
                meta = (path/"git-version.txt").read_text(encoding="utf-8-sig").splitlines()
                expected_version = report_m4.version_string(os_name, version)
                require(f"commit={args.m4}" in meta and expected_version in meta, f"{name}: wrong SHA/Git")
                log = (path/"engines.log").read_text(encoding="utf-8-sig")
                job = next(job for job in jobs if job["name"] == f"git-versions / {os_name}-latest / Git {version}")
                engine_passed = any(step["name"] == "Run generated engine parity and route tests"
                                    and step["conclusion"] == "success" for step in job["steps"])
                git_data[name] = dict(os=os_name, git=expected_version, fixture="app-typical",
                                      engine_check=engine_passed and "test result: ok" in log,
                                      suites=report_m4.coverage(load(path/"coverage.json"), os_name, version),
                                      app_baseline={scenario: report_m4.app_baseline(
                                          load(path/scenario/"results.json"), scenario, os_name)
                                          for scenario in report_m4.SCENARIOS})
        else:
            for name, version in app_cells.items():
                if name not in present:
                    continue
                path = directory/name
                meta = (path/"metadata.txt").read_text(encoding="utf-8-sig").splitlines()
                require(meta[0] == args.m4 and report_m4.version_string("ubuntu", version) in meta,
                        f"{name}: wrong SHA/Git")
                app_data[name] = dict(os="ubuntu", git=version,
                                      **report_m4.app_cost(load(path/"field-replay.json"), version))
    require(missing.keys() <= known, "Unknown omitted artifact")
    data["meta"].update(schema=1, sources=sources, missing=missing)
    data.update(coverage=git_data, app=app_data)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=int)
    parser.add_argument("--allow-missing", action="append", default=[], metavar="ARTIFACT",
                        help="omit this named matrix cell and record it in meta.missing (repeatable)")
    parser.add_argument("--m4", metavar="SHA", help="write M4 data for this exact measurement commit")
    parser.add_argument("--git-run", type=int, help="two-OS Git version and coverage run")
    parser.add_argument("--app-run", type=int, help="Linux app cost run")
    parser.add_argument("--missing-reason", action="append", default=[], metavar="ARTIFACT=REASON")
    parser.add_argument("--from-raw", type=Path, help="rebuild M4 from a preserved raw artifact directory")
    parser.add_argument("--output", type=Path, help="M4 data destination")
    args = parser.parse_args()
    if args.m4:
        if re.fullmatch(r"[0-9a-f]{40}", args.m4) is None:
            parser.error("--m4 requires a full commit SHA")
        output = args.output or OUTPUT/"m4"
        if output.resolve() == OUTPUT.resolve():
            parser.error("M4 output must be separate from the historical data directory")
        Path(".scratch").mkdir(exist_ok=True)
        root = args.from_raw or Path(tempfile.mkdtemp(prefix=f"m4-{args.m4[:12]}-", dir=".scratch"))
        print(f"Raw artifacts: {root}")
        data = build_m4(args, root)
        output.mkdir(parents=True, exist_ok=True)
        for name, value in data.items():
            save(output/f"{name}.json", value)
        return
    if args.git_run or args.app_run or args.missing_reason or args.output or args.from_raw:
        parser.error("M4 options require --m4")
    missing = set(args.allow_missing)
    run, jobs = run_metadata(args.run)
    if run["status"] != "completed" and not missing:
        raise ValueError("A completed matrix run is required")
    expected = required_cells(jobs, missing)
    scratch = Path(".scratch")
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f"report-{args.run}-", dir=scratch) as artifacts:
        root = Path(artifacts)
        download_artifacts(args.run, expected, root)
        data = build(run, root, missing)
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, value in data.items():
        save(OUTPUT/f"{name}.json", value)
    bundle = json.dumps(data, ensure_ascii=True, separators=(",", ":"))
    (OUTPUT/"bundle.js").write_text("window.GITD_REPORT_DATA = "+bundle.replace("</","<\\/")+";\n", encoding="utf-8")


if __name__ == "__main__":
    main()
