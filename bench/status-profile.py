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


files = run(git, ["ls-files", "-z"]).stdout.count(b"\0")
config = {key: run(git, ["config", "--get", f"core.{key}"]).stdout.decode().strip()
          for key in ("fscache", "autocrlf", "safecrlf", "preloadindex", "symlinks")}
report = {"entries": files, "cpus": os.cpu_count(), "start_config": config}
local_cache = run(git, ["config", "--local", "--get", "core.fscache"]).stdout.strip()
for args, name in ((["rev-parse", "HEAD"], "rev-parse"), (diff, "diff"), (status, "status")):
    expected, ms = measure(name, args)
    timing = native(name, args, expected)
    report[name] = {"git_ms": ms, **(timing if isinstance(timing, dict) else {"native_ms": timing})}
    if name == "status":
        assert "native_ms" in report[name], report[name]
for cache in ("true", "false"):
    command("config", "core.fscache", cache)
    cached, ms = measure(f"cache-{cache}", status)
    assert same(cached, expected), cache
    report[f"cache-{cache}"] = {"git_ms": ms}
    for name, env in variants(cache):
        sample = native(name, status, cached, **env)
        assert isinstance(sample, float), (name, sample)
        report[f"cache-{cache}"][name] = sample
if local_cache:
    command("config", "core.fscache", local_cache.decode())
else:
    command("config", "--local", "--unset", "core.fscache")
if os.name == "nt":
    report["missing-link-diff"] = missing_link_diff()

# Exercise both metadata sources with a touched entry, modified entries,
# and a same-size rewrite whose mtime still equals the index timestamp.
fixture = tempfile.TemporaryDirectory(prefix="status-fixture-", dir=repo.parent)
repo = Path(fixture.name)
command("init", "--initial-branch=profile")
command("config", "core.autocrlf", "true")
old = time.time_ns() - 10_000_000_000
for name in ("edit", "touch", "racy"):
    path = repo / name
    path.write_bytes(b"before\r\n")
    os.utime(path, ns=(old, old))
command("add", "edit", "touch", "racy")
command("-c", "user.name=Profile", "-c", "user.email=profile@example.invalid", "commit", "-qm", "profile")
args = ["--no-optional-locks", "status", "-z", "-uall"]
stamp = time.time_ns()
os.utime(repo / "racy", ns=(stamp, stamp))
command("update-index", "--refresh", "--force-write-index")
stamp = (repo / "racy").stat().st_mtime_ns
os.utime(repo / ".git/index", ns=(stamp, stamp))
(repo / "racy").write_bytes(b"after!\r\n")
os.utime(repo / "racy", ns=(stamp, stamp))
os.utime(repo / "touch", ns=(stamp + 2_000_000_000, stamp + 2_000_000_000))
(repo / "edit").write_bytes(b"changed\r\nextra\n")

for cache in ("true", "false"):
    command("config", "core.fscache", cache)
    expected = run(git, args)
    assert expected.stdout == b" M edit\0 M racy\0", expected
    assert trace(f"fixture-{cache}", args, expected), cache

# Make the warning check observable, then disable its precondition.
command("reset", "--hard", "HEAD")
command("config", "core.fscache", "true")
(repo / "edit").write_bytes(b"changed\r\nextra\n")
for safe in ("warn", "false"):
    command("config", "core.safecrlf", safe)
    result, ms = repeat(diff, runs)
    expected = run(git, diff)
    trace(f"diff-{safe}", diff, expected)
    assert (expected.returncode, expected.stdout) == (0, b"M\0edit\0"), expected
    if expected.stderr:
        assert result.returncode == 1, (result, expected)
    else:
        assert same(result, expected), (result, expected)
    report[f"fixture-diff-{safe}"] = {
        "decision_ms": ms, "native": result.returncode == 0,
        "git_stderr": expected.stderr.decode(errors="replace"),
    }
(out / "status.json").write_text(json.dumps(report, indent=2) + "\n")
print(json.dumps(report, indent=2))
