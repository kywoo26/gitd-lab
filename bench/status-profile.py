"""Profile a disposable, settled checkout. See R12 for interpretation."""
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

repo, daemon, out = (Path(arg).resolve() for arg in sys.argv[1:])
out.mkdir(parents=True, exist_ok=True)
git = os.environ.get("GITD_BENCH_GIT", "git")
status = ["status", "--porcelain=v2", "-b"]
diff = ["diff", "--name-status", "-z", "--diff-filter=ADMR", "--"]
runs = 21


def run(exe, args, **env):
    return subprocess.run([exe, *args], cwd=repo, capture_output=True, timeout=60, env={**os.environ, "GIT_OPTIONAL_LOCKS": "0", **env})


def command(*args):
    run(git, args, GIT_OPTIONAL_LOCKS="1").check_returncode()


def repeat(args, count, **env):
    result = run(daemon, [str(count), *args], **env)
    lines = result.stderr.decode(errors="replace").splitlines()
    summary = json.loads(lines[-1])
    assert summary["calls"] == count and summary["native"] in (0, count), summary
    assert result.returncode == int(summary["native"] == 0), result
    return result, summary["elapsed_ns"] / count / 1e6


def same(result, expected):
    return (result.returncode, result.stdout) == (expected.returncode, expected.stdout) and not expected.stderr


def variants(cache):
    yield cache, {}
    yield cache + "-1", {"GITD_STATUS_THREADS": "1"}
    yield cache + "-2", {"GITD_STATUS_THREADS": "2"}
    yield cache + "-4", {"GITD_STATUS_THREADS": "4"}


def trace(name, args, expected, **env):
    result, _ = repeat(args, 5, GITD_STATUS_TRACE=str(out / f"{name}.gitd.log"), **env)
    return same(result, expected)


def measure(name, args):
    expected = run(git, args)
    expected.check_returncode()
    if expected.stderr:
        raise RuntimeError(expected.stderr)
    times = []
    for _ in range(runs):
        start = time.perf_counter_ns()
        result = run(git, args)
        times.append((time.perf_counter_ns() - start) / 1e6)
        assert same(result, expected), result
    trace2 = str(out / f"{name}.git.perf")
    for _ in range(5):
        assert same(run(git, args, GIT_TRACE2_PERF=trace2), expected)
    return expected, statistics.median(times)


def native(name, args, expected, **env):
    result, _ = repeat(args, 3, **env)
    samples = [repeat(args, 7, **env) for _ in range(7)]
    traced = trace(name, args, expected, **env)
    if same(result, expected) and all(same(item, expected) for item, _ in samples) and traced:
        return statistics.median(ms for _, ms in samples)
    if result.returncode == 0 or any(item.returncode == 0 for item, _ in samples):
        raise RuntimeError(f"{name}: native output differed from Git")
    return {"fallback_decision_ms": statistics.median(ms for _, ms in samples)}


def missing_link_diff():
    # Remove the last actual link after the clean runs. This exercises a
    # failed precheck after the other links have already been validated.
    entries = run(git, ["ls-files", "--stage", "-z"]).stdout.split(b"\0")
    links = [repo / item.split(b"\t", 1)[1].decode() for item in entries if item.startswith(b"120000 ")]
    path = next((path for path in reversed(links) if path.is_symlink()), None)
    if path is None:
        return None
    with tempfile.TemporaryDirectory(prefix="profile-link-", dir=repo.parent) as parked:
        saved = Path(parked) / path.name
        path.rename(saved)
        try:
            expected = run(git, diff)
            relative = path.relative_to(repo).as_posix().encode()
            assert expected.returncode == 0 and not expected.stderr, expected
            assert expected.stdout == b"D\0" + relative + b"\0", expected
            return native("missing-link-diff", diff, expected)
        finally:
            saved.rename(path)


report = {}
for name, args in (("status", status), ("all", ["status", "--porcelain=v2", "-z", "-uall"])):
    expected, ms = measure(name, args)
    plain = run(git, ["status", "--porcelain=v2", "-z", "-uall"])
    assert (plain.returncode, plain.stdout, plain.stderr) == (0, b"", b""), plain
    sample = native(name, args, expected)
    assert isinstance(sample, float), sample
    report[name] = {"git_ms": ms, "native_ms": sample}
(out / "status.json").write_text(json.dumps(report, indent=2))
print(json.dumps(report))
