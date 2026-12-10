#!/usr/bin/env python3
"""Build the Pages data from GitHub Actions M3 artifacts."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile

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


def audited(events, pid, start, end, include_root):
    """Follow creator PIDs in 4688 record order within each measurement interval."""
    tree = {pid}
    images = Counter()
    for event in events:
        if event["time"] < start or event["time"] > end:
            continue
        child = event["pid"]
        if (include_root and child == pid) or event["parent"] in tree:
            tree.add(child)
            images[event["image"]] += 1
        elif child != pid:
            tree.discard(child)
    return images


def node_audit(directory, events):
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
        else:
            images = audited(events, span["pid"], span["start"], span["end"], False)
        by_mode.setdefault((span.get("subject"), span["mode"]), []).append(images)
    return by_mode


def form_samples(cell, helper=False):
    return ([dict(ms=row["ms"], route=row.get("route"), equal=row["equal"]) for row in cell["samples"]]
            if helper else [dict(ms=row["seconds"]*1000, route=row.get("route"), equal=row["matches_a0"])
                            for row in cell["runs"]])


def form_rows(directory, context, events, process_rows, state=None):
    helpers_path = directory / "helper"
    audit = node_audit(directory / "helper-audit" if context["os"] == "ubuntu" else helpers_path, events)
    helpers = load(helpers_path / "results.json") if helpers_path.exists() else []
    grouped = {row["name"]: (row, {}) for row in load(directory / "scenarios.json")}
    for cell in load(directory / "results.json"):
        grouped[cell["scenario"]][1][cell["variant"]] = cell
    for helper in helpers:
        grouped[helper["name"]][1]["helper"] = helper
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
                if audited_calls:
                    images = audited_calls[min(1, len(audited_calls)-1)]
            elif context["os"] == "windows" and events and cell["runs"]:
                sample = cell["runs"][min(1, len(cell["runs"])-1)]
                start = sample["started_ms"]
                images = audited(events, sample["pid"], start, start+math.ceil(sample["seconds"]*1000), True)
                if not images:
                    images = None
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
        yield {**context, "calls": kind, "n_calls": len(runs[0]["calls"]),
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
    ranked = sorted(samples, key=lambda counts: sum(counts.values()))
    if not ranked or not any(ranked):
        return None
    n = len(ranked)
    middle = ranked[(n - 1)//2:n//2 + 1]
    if len(middle) == 1:
        return middle[0]
    return {image: count / 2 for image, count in (middle[0] + middle[1]).items()}


def session_process(row, source, total, images, **conditions):
    return dict(os=row["os"], source=source, subject=session_subject(row), mode=row["mode"],
                defender=row["defender"], n_calls=row["n_calls"], total=total, by_image=images,
                concurrency=row["concurrency"], helpers=row["helpers"], **conditions)


def simulations(directory, context, process_rows):
    condition = load(directory / "matrix.json")["condition"]
    delay = int(condition[6:-2]) if condition.startswith("delay-") else None
    profile = condition if delay is not None else {"p0x": "P0′", "p1": "P1", "p1b": "P1b", "p2": "P2"}[condition]
    spec = dict(model="v1" if delay is not None else "v2", profile=profile, delay_ms=delay, gitd_build="default")
    baseline = {(cell["scenario"], cell["variant"]): cell for cell in load(directory/"baseline-forms/results.json")}
    names = {r["name"]: r for r in load(directory/"forms/scenarios.json")}
    for cell in load(directory/"forms/results.json"):
        key = (cell["scenario"], cell["variant"])
        ref = baseline[key]
        rows = form_samples(cell) if not cell["mismatch"] and not ref["mismatch"] else []
        yield dict(**spec, subject=dict(kind="form", form=names[key[0]]["name"], repo=context["repo"],
                                       variant=VARIANTS[key[1]]), route=routes(rows),
                   first_ms=cell["first_ms"] if rows else None, ms=stats([row["ms"] for row in rows[1:]]),
                   baseline_ms=ref["repeat_median_ms"] if rows else None, processes=cell["proc_count"] if rows else None,
                   mismatches=cell.get("mismatch_count", int(cell["mismatch"])))
    node = directory/"node"
    base = {row["mode"]: row["session_ms"]["median"]
            for row in session_rows(directory/"baseline-node", context, "read-loop")}
    counts = node_audit(node, [])
    data = load(node/"results.json")
    for row in session_rows(node, context, "read-loop"):
        mode = row["mode"]
        images = session_images(counts.get((None, mode), []))
        starts = [run["agent"]["summary"]["counts_by_kind"].get("PROC_START", {}).get("requests", 0)
                  for group in data["rounds"] for run in group if run["id"] == mode and run.get("agent")]
        total = sum(images.values()) if images is not None else (statistics.median(starts) if starts else None)
        yield dict(**spec, subject={**session_subject(row), "mode": mode}, ms=row["session_ms"],
                   baseline_ms=base[mode], processes=total if data["valid"] else None,
                   first_ms=row["first_call_ms"], route=row["routes"], mismatches=row["mismatches"])
        if data["valid"] and total is not None:
            process_rows.append(session_process(row, "shim", total, images, profile=profile))


def baseline_sessions(directory, context, kind, events, data):
    os_name = context["os"]
    for node in session_directories(directory):
        rows = list(session_rows(node, context, kind))
        data["sessions"].extend(rows)
        if not load(node/"results.json")["valid"]:
            continue
        audit = node_audit(node.with_name(node.name+"-audit") if os_name == "ubuntu" else node, events)
        for row in rows:
            images = session_images(audit.get((None, row["mode"]), []))
            if images is not None:
                source = "audit_4688" if os_name == "windows" else "shim"
                data["processes"].append(session_process(row, source, sum(images.values()), images))


def build(run, artifacts):
    meta = dict(commit=run["head_sha"], run_url=run["html_url"], date=run["created_at"], runners={}, repos={}, cells={})
    data = dict(meta=meta, forms=[], sessions=[], simulator=[], processes=[], submodules=[], probe={})
    directories = sorted(artifacts.glob("matrix-*"), key=lambda path: ("-forms-" not in path.name, path.name))
    if not directories:
        raise ValueError("No M3 matrix artifacts found")
    for directory in directories:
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
        meta["cells"][directory.name] = {**runner, **context, "kind": kind, "condition": spec["condition"],
                                        "settle": spec["checkout"]["settle"], "verified": spec["verified"]}
        if not spec["verified"] or spec["checkout"]["settle"]["racy_after"]:
            print(f"Omitting unverified cell {directory.name}")
            continue
        events = load(directory/"audit-4688.json") if (directory/"audit-4688.json").exists() else []
        if kind in ("forms", "submodules"):
            rows = list(form_rows(directory/"forms", context, events, data["processes"]))
            data["forms"].extend(rows)
            if kind == "forms":
                data["forms"].extend(form_rows(directory/"writes", context, events, data["processes"]))
            if (directory/"dirty-one").exists():
                data["submodules"].extend({**row, "state": "clean"} for row in rows if "status" in row["argv"])
                data["submodules"].extend(form_rows(directory/"dirty-one", context, events, data["processes"], "dirty-one"))
            if (directory/"probe-probe.json").exists():
                data["probe"][os_name] = {key: convert_probe(load(directory/f"probe-{key}.json"))
                                           for key in ("probe", "calibrate")}
                data["probe"][os_name]["ab"] = probe_ab(directory/"probe-ab.json")
        elif kind == "sim":
            data["simulator"].extend(simulations(directory, context, data["processes"]))
        else:
            baseline_sessions(directory, context, "read-loop" if kind.startswith("read-loop") else kind, events, data)
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", required=True, type=int)
    args = parser.parse_args()
    run = json.loads(subprocess.check_output(["gh", "api", "-X", "GET", f"repos/{REPO}/actions/runs/{args.run}"]))
    if run["conclusion"] != "success":
        raise ValueError("A successful matrix run is required")
    jobs = json.loads(subprocess.check_output([
        "gh", "api", "-X", "GET", f"repos/{REPO}/actions/runs/{args.run}/jobs?per_page=100",
    ]))["jobs"]
    expected = {"matrix-" + name.removeprefix("m3 / ").replace(" / ", "-")
                for job in jobs if (name := job["name"]).startswith(("m3 / ubuntu / ", "m3 / windows / "))}
    scratch = Path(".scratch")
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=f"report-{args.run}-", dir=scratch) as artifacts:
        subprocess.run(["gh", "run", "download", str(args.run), "-R", REPO, "--pattern", "matrix-*", "--dir", artifacts], check=True)
        root = Path(artifacts)
        if missing := expected - {path.name for path in root.glob("matrix-*")}:
            raise ValueError(f"Missing matrix artifacts: {', '.join(sorted(missing))}")
        data = build(run, root)
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, value in data.items():
        save(OUTPUT/f"{name}.json", value)
    bundle = json.dumps(data, ensure_ascii=True, separators=(",", ":"))
    (OUTPUT/"bundle.js").write_text("window.GITD_REPORT_DATA = "+bundle.replace("</","<\\/")+";\n", encoding="utf-8")


if __name__ == "__main__":
    main()
