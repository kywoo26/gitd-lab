"""Validate and reduce the M4 replay artifacts for the report."""
from collections import Counter
from hashlib import sha256
from itertools import product
from math import isfinite
from pathlib import Path

VERSIONS = ("2.44.0", "2.56.0")
OS = {"ubuntu": "linux", "windows": "win32"}
INPUTS = {
    "calls-agent-loop.json": (48, "dd508e501699a86fe8785ab7e44f9bfe75b1bff7927d9fe9f01d0ef203b23522"),
    "calls-r8-holdout.json": (24, "64077cf5f03a8e71775498c1fa0f909583c5fdc9edffe469cd868e689ea69c44"),
}
SCENARIOS = {"best": 22, "typical": 28}
PHASES = ("git spawn", "cold", "warm")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def index(rows, key, expected):
    by_key = {key(row): row for row in rows}
    require(len(rows) == len(by_key) and by_key.keys() == set(expected),
            "Missing, duplicate or unexpected measurement rows")
    return by_key


def version_string(os_name, version):
    return "git version " + version + (".windows.1" if os_name == "windows" else "")


def coverage(data, os_name, version):
    require(data["schemaVersion"] == 1 and data["platform"] == OS[os_name] and
            data["gitVersion"] == version_string(os_name, version) and data["fixture"] == "app-typical",
            "Unexpected coverage schema or Git environment")
    suites = index(data["suites"], lambda row: row["file"], INPUTS)
    result = []
    for file, (denominator, checksum) in INPUTS.items():
        suite = suites[file]
        require((suite["denominator"], suite["sha256"]) == (denominator, checksum),
                f"Unexpected coverage inputs: {file}")
        counts = dict(native=0, fallback=0, stdinBypass=0, mismatches=0, missing=0,
                      invalidRoutes=0, gitFailures=0)
        if "calls" not in suite:
            counts["missing"] = denominator
        else:
            calls = index(suite["calls"], lambda row: row["row"], range(1, denominator + 1))
            for row in calls.values():
                git, helper = row["git"], row["helper"]
                counts["gitFailures"] += "code" in git and git["code"] != 0
                if "error" in git or "error" in helper:
                    counts["missing"] += 1
                    continue
                equal = all(git[key] == helper[key] for key in ("stdoutBase64", "stderrBase64", "code"))
                counts["mismatches"] += not equal
                stdin = "input" in row
                route = helper["route"]
                route_valid = (route == "fallback" and helper["daemon"] is False if stdin else
                               route in ("native", "fallback") and helper["daemon"] is True)
                counts["invalidRoutes"] += not route_valid
                counts["stdinBypass"] += stdin and route_valid
                if equal and route_valid:
                    counts[route] += 1
        result.append(dict(file=file, denominator=denominator, sha256=checksum, counts=counts,
                           valid=data["valid"] and suite["valid"],
                           reason=suite.get("error") or data.get("error")))
    return result


def valid_ms(ms):
    return type(ms) in (int, float) and isfinite(ms) and ms >= 0


def app_cost(data, version):
    require(data["processScope"] == "shim images" and data["gitVersion"] == version_string("ubuntu", version),
            "Unexpected app cost process scope or Git version")
    sessions = index(data["rows"], lambda r: (r["scenario"], r["delayMs"], r["phase"]),
                     product(SCENARIOS, (0, 300, 1000), PHASES))
    rows = []
    for (scenario, _, phase), row in sessions.items():
        images = Counter(Path(line.split(maxsplit=2)[2]).name
                         for line in row["shimLog"].splitlines() if line.startswith("P "))
        routes = Counter(call["route"] for call in row["calls"])
        mismatches = sum(call["equal"] is not True for call in row["calls"])
        bypasses = sum(call["bypass"] is not False for call in row["calls"])
        expected_git = routes["spawn"] + routes["fallback"] + sum(
            call["argv"][0] == "stash" and call["route"] != "native" for call in row["calls"])
        phases = {"spawn"} if phase == "git spawn" else {"native", "fallback"}
        valid = (len(row["calls"]) == SCENARIOS[scenario] and routes.keys() <= phases and
                 all(routes[route] == count for route, count in row["routes"].items()) and
                 not (mismatches or bypasses or row["processError"] or row["mismatches"] or row["bypasses"]) and
                 sum(images.values()) == row["processes"] and images["gitd"] == (phase == "cold") and
                 (images["git"] >= expected_git if phase == "cold" else images["git"] == expected_git) and
                 valid_ms(row["ms"]))
        rows.append({**{key: row[key] for key in ("scenario", "delayMs", "phase", "processError")},
                     "n_calls": SCENARIOS[scenario], "routes": row["routes"], "mismatches": mismatches,
                     "bypasses": bypasses, "valid": valid, "ms": row["ms"] if valid else None,
                     "processes": row["processes"] if valid else None, "by_image": dict(images) if valid else None})
    commands = {scenario: [tuple(call["argv"]) for call in sessions[scenario, 0, "git spawn"]["calls"]
                           if call["argv"][0] == "status"] for scenario in SCENARIOS}
    require(all(len(set(argv)) == 2 for argv in commands.values()), "Expected two status forms per scenario")
    expected = {(scenario, argv, *cost, phase) for scenario, forms in commands.items() for argv in forms
                for cost in ((0, 0), (1000, 100)) for phase in ("git spawn", "warm")}
    status = index(data["status"],
                   lambda r: (r["scenario"], tuple(r["argv"]), r["openUs"], r["statUs"], r["phase"]),
                   expected)
    status_rows = []
    for row in status.values():
        route = "native" if row["phase"] == "warm" else "spawn"
        counts = row["counts"]
        valid = (row["delayMs"] == 0 and row["equal"] is True and row["primed"] is True and
                 row["route"] == route and isinstance(counts, dict) and counts.keys() == {"open", "stat"} and
                 all(type(count) is int and count >= 0 for count in counts.values()) and valid_ms(row["ms"]))
        status_rows.append({**{key: value for key, value in row.items()
                               if key not in ("shimLog", "beforeLog", "counts", "ms")},
                            "valid": valid, "ms": row["ms"] if valid else None,
                            "counts": counts if valid else None})
    return dict(process_scope=data["processScope"], rows=rows, status=status_rows)


def app_baseline(data, scenario, os_name):
    runs = index(data["rounds"][0], lambda row: row["id"], ("C0", "C2"))
    result = {}
    for mode, run in runs.items():
        counts = data["counts"][mode]
        calls = run["calls"]
        paths = {"spawn"} if mode == "C0" else {"native", "fallback"}
        routes = Counter(call["route"] for call in calls)
        valid = (data["valid"] and len(data["rounds"]) == 1 and len(calls) == SCENARIOS[scenario] and
                 routes.keys() <= paths and all(routes[route] == counts[route] for route in paths) and
                 not (counts["mismatches"] or counts["bypasses"]) and
                 all(call["equal"] is True for call in calls))
        images = (run.get("agent") or {}).get("started")
        result[mode] = dict(valid=valid, n_calls=SCENARIOS[scenario], counts=counts,
                            by_image=images if valid and os_name == "ubuntu" else None)
    return result
