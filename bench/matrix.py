"""Run one settled-checkout experiment. Each replica gets a dedicated runner."""
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys

os_name = "windows" if os.name == "nt" else "ubuntu"
kind, repo_name, condition = sys.argv[1:]
parallel = json.loads(os.getenv("MATRIX_PARALLEL", "[[1,1]]"))
repo, out, scratch = map(lambda path: Path(path).resolve(), (".scratch/cargo", "out", ".scratch"))
out.mkdir(exist_ok=True)
release = Path("target/release").resolve()
ext = ".exe" if os.name == "nt" else ""
preload = release / "libspawn_tax.so"
git = os.environ.get("GITD_BENCH_GIT") or shutil.which("git")
wrapper = os.environ.get("GITD_BENCH_GITW")
env = {**os.environ, "GITD_BENCH_GITC": str(release / f"gitc{ext}"), "GIT_OPTIONAL_LOCKS": "0",
       "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z",
       "PATH": str(Path(git).parent) + os.pathsep + os.environ["PATH"]}
env["GITD_SOCKET"] = (r"\\.\pipe\gitd-matrix" if os.name == "nt" else str(scratch / "matrix.sock"))


def run(*args, **kwargs):
    return subprocess.run(args, env=kwargs.pop("env", env), check=True, **kwargs)


def git_output(*args, **kwargs):
    return run(git, "-C", repo, *args, stdout=subprocess.PIPE, **kwargs).stdout.decode("utf-8").strip()


def save(path, value):
    path.write_text(json.dumps(value) + "\n", encoding="utf-8")


def load(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def cpu_model():
    if os_name == "windows":
        return platform.processor()
    for line in Path("/proc/cpuinfo").read_text().splitlines():
        field, _, value = line.partition(":")
        if field.strip() == "model name":
            return value.strip()
    return platform.machine()


prep = load(out / "repo-preparation.json")
protection = load(out / "protection.json") if (out / "protection.json").exists() else {}
modules = git_output("submodule", "status").splitlines() if repo_name == "rust" else []
metadata = dict(os=os_name, repo=repo_name, kind=kind, condition=condition,
                defender=condition if os_name == "windows" else None, verified=protection.get("verified", True),
                git=git_output("--version"), image=" / ".join(filter(None, (os.getenv("ImageOS"), os.getenv("ImageVersion")))) or None,
                cpu=dict(model=cpu_model(), logical=os.cpu_count()), defender_platform=protection.get("platform"),
                checkout=dict(commit=git_output("rev-parse", "HEAD"), tracked_files=prep["after"]["entries"],
                              submodules=len(modules), settle=dict(racy_before=prep["before"]["potentially_racy"],
                                                                  racy_after=prep["after"]["potentially_racy"])))
save(out / "matrix.json", metadata)
if not metadata["verified"]:
    print("Requested Defender condition was not verified; skipping this cell")
    sys.exit(0)
assert prep["after"]["potentially_racy"] == 0
assert not any(line.startswith(("-", "+", "U")) for line in modules)
config = scratch / "matrix.gitconfig"
config.touch()
env["GIT_CONFIG_GLOBAL"] = str(config)
env["GITD_IDLE_MS"] = "300000"
env["SPAWN_TAX_JITTER_PCT"] = "0"
env["SPAWN_TAX_STAT_US"] = "0"
git_output("config", "user.name", "Matrix")
git_output("config", "user.email", "matrix@example.invalid")
rev = metadata["checkout"]["commit"]
reads = load(Path("bench/node/calls-agent-loop.json"))
exe = {name: release / (name + ext) for name in ("gitd", "gitd-bench", "gitd-probe")}


def replay(directory, *, counting=False, **options):
    directory.mkdir(parents=True, exist_ok=True)
    override = {**env, "GITD_BENCH_MODE_LOG": str(directory / "modes.jsonl")}
    if counting:
        override.update(LD_PRELOAD=str(preload), SPAWN_TAX_LOG=str(directory / "shim.log"))
    result = directory / "results.json" if "forms" in options else directory
    spec = dict(cwd=str(repo), gitd=str(exe["gitd"]), out=str(result), **options)
    spec.setdefault("concurrency", 1)
    spec.setdefault("maxConnections", 1)
    spec.setdefault("gits", [git, wrapper] if wrapper else [git])
    path = scratch / "node-spec.json"
    save(path, spec)
    run("node", "bench/node/matrix.mjs", path, env=override)


def rust(directory, rows, samples, *flags):
    directory.mkdir(parents=True, exist_ok=True)
    save(directory / "scenarios.json", rows)
    scenarios = scratch / "matrix.toml"
    scenarios.write_text("\n".join("[[scenario]]\n" + "\n".join(f"{k} = {json.dumps(v)}"
                         for k, v in row.items() if k != "expect") for row in rows), encoding="utf-8")
    socket = rf"\\.\pipe\gitd-matrix-{directory.name}" if os.name == "nt" else str(scratch / f"{directory.name}.sock")
    run(exe["gitd-bench"], "--repo", repo, "--out", directory, "--scenarios", scenarios, "--route-audit",
        "--runs", str(samples), "--variants", "a0,a0w,b" if wrapper else "a0,b", *flags,
        env={**env, "GITD_SOCKET": socket})


def rows_for(argv, expect="native"):
    return [dict(name=" ".join(args), args=args, expect=expect) for args in argv]


def fixture_branches():
    git_output("switch", "-C", "matrix-main", rev)
    git_output("branch", "-f", "matrix-other", rev)


def write_forms():
    fixture_branches()
    name = "gitd-matrix-add.txt"
    (repo / name).write_text("matrix fixture\n", encoding="utf-8")
    git_output("add", "--", name)
    tree = git_output("write-tree")
    commit = git_output("commit-tree", tree, "-p", rev, "-m", "matrix fixture")
    git_output("reset", "--hard", rev)
    restore = [["reset", "--hard", rev], ["clean", "-f", "--", name]]
    stage = [["checkout", commit, "--", name]]
    add, record, switch = rows_for([["add", "--", name], ["commit", "-m", "matrix fixture"],
                                    ["switch", "matrix-other"]], "fallback")
    add.update(prepare=stage + [["reset", "--", name]], restore=restore)
    record.update(prepare=stage, restore=restore)
    switch.update(restore=[["switch", "matrix-main"]])
    return [add, record, switch]


examples = json.loads(run(exe["gitd-bench"], "--list-forms", stdout=subprocess.PIPE).stdout)
forms = rows_for([[arg.replace("tracked.txt", "README.md") for arg in args] for args in examples])
status = [row for row in forms if "status" in row["args"]]


def compare_forms(directory, rows, n):
    flags = ["--count-preload", preload] if os_name == "ubuntu" else []
    rust(directory, rows, n, *flags)
    replay(directory / "helper", forms=rows, sessions=n)
    if os_name == "ubuntu":
        replay(directory / "helper-audit", forms=rows, sessions=2, counting=True)


def session_conditions(prefix):
    for concurrency, helpers in parallel:
        name = prefix if (concurrency, helpers) == (1, 1) else f"{prefix}-{concurrency}-{helpers}"
        yield name, dict(concurrency=concurrency, maxConnections=helpers)


def dirty_submodule():
    child = repo / "library/backtrace"
    dirty = child / Path(git_output("-C", child, "ls-files").splitlines()[0])
    original = dirty.read_bytes()
    try:
        dirty.write_bytes(original + b"\n# Matrix fixture\n")
        compare_forms(out / "dirty-one", status, 3)
    finally:
        dirty.write_bytes(original)


if kind == "forms":
    clean = [row for row in forms if row not in status] if modules and os_name == "windows" else forms
    compare_forms(out / "forms", clean + rows_for([["diff", "HEAD~1"], ["blame", "README.md"]], "fallback"), 4 if modules else 9)
    compare_forms(out / "writes", write_forms(), 3 if modules else 7)
    if modules and os_name == "ubuntu":
        dirty_submodule()
    if repo_name == "cargo" and condition != "on":
        for command in ("probe", "calibrate", "ab"):
            args = [] if command == "probe" else [command]
            args += ["--repo", repo] if command == "ab" else ["--quick"]
            run(exe["gitd-probe"], *args, "--dir", scratch, "--out", out / f"probe-{command}.json")
        repeats = []
        vscode = next(args for args in reads if "log" in args)
        for label, args in (
            ("hash-only", ["log", "-n", "20", "--format=%H"]),
            ("without-decorations", [arg.replace("%D", "") for arg in vscode]),
            ("vscode", vscode),
        ):
            result = subprocess.run([exe["gitd"], "repeat", "21", *args], env=env, cwd=repo, capture_output=True)
            reference = run(git, *args, cwd=repo, capture_output=True)
            repeats.append(dict(label=label, argv=args, equal=result.returncode == reference.returncode == 0
                                and result.stdout == reference.stdout and not reference.stderr,
                                **json.loads(result.stderr)))
        save(out / "native-log.json", repeats)
elif kind == "submodules":
    compare_forms(out / "forms", status, 4)
    dirty_submodule()
elif kind.startswith("read-loop") or kind == "dev-loop":
    options = dict(calls=reads, sessions=2 if modules else 3)
    if kind == "dev-loop":
        name = "gitd-matrix-add.txt"
        stash = "gitd-matrix-stash.txt"
        (repo / stash).write_bytes(b"matrix stash fixture\n")
        # Materialize the untracked input with the same Git filters as stash pop.
        git_output("add", "--", stash)
        git_output("checkout-index", "--force", "--", stash)
        git_output("reset", "--", stash)
        rows = write_forms()
        prepare = [["switch", "matrix-main"], ["reset", "--hard", rev], ["stash", "clear"], *rows[0]["prepare"]]
        options.update(calls=[["status", "--porcelain=v2", "-b"], rows[0]["args"], rows[1]["args"],
                              ["log", "-1", "--format=%H"], rows[2]["args"], ["switch", "matrix-main"],
                              ["stash", "push", "--include-untracked", "-m", "matrix fixture"], ["stash", "pop"]],
                       prepare=prepare, restore=[["reset", "--hard", rev], ["clean", "-f", "--", name]])
        # The stash input remains for the separate process-count pass.
    for name, settings in session_conditions("node"):
        replay(out / name, **options, **settings)
        if os_name == "ubuntu":
            replay(out / (name + "-audit"), counting=True, **{**options, "sessions": 1}, **settings)
elif kind == "sim":
    subset = [row for row in forms if any(command in row["args"] for command in ("status", "rev-parse", "log"))]
    rust(out / "baseline-forms", subset, 7)
    for name, settings in session_conditions("baseline-node"):
        replay(out / name, calls=reads, sessions=3, **settings)
    if condition.startswith("delay-"):
        delay = condition.removeprefix("delay-").removesuffix("ms")
        rust(out / "forms", subset, 5, "--preload", preload, "--proc-tax-ms", delay)
        env["SPAWN_TAX_PROC_MS"] = delay
        for name, settings in session_conditions("node"):
            replay(out / name, counting=True, calls=reads, sessions=2, **settings)
    else:
        profile = str(Path(f"bench/profiles/{condition}.toml").resolve())
        rust(out / "forms", subset, 7, "--preload", preload, "--profile", profile)
        for name, settings in session_conditions("node"):
            replay(out / name, profile=profile, preload=str(preload), calls=reads, sessions=3, **settings)
else:
    sys.exit(f"Unknown matrix experiment: {kind}")
