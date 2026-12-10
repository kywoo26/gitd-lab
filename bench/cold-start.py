"""Compare fresh stdio helpers alternately and record PIDs for process auditing."""
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

NAMES = {"HOME", "XDG_CONFIG_HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH",
         "TZ", "LANG", "LANGUAGE"}


def first_response(binary, repo, env, argv, expected):
    compared = {k: v for k, v in env.items()
                if k in NAMES or k.startswith(("GIT_", "LC_"))}
    request = json.dumps(dict(v=2, cwd=str(repo), argv=argv, env=compared)).encode() + b"\n"
    begin = time.time_ns() // 1_000_000
    started = time.perf_counter_ns()
    with subprocess.Popen([binary, "--stdio"], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as helper:
        helper.stdin.write(request)
        helper.stdin.flush()
        header = helper.stdout.readline()
        assert header == expected.splitlines(keepends=True)[0], header
        frames = header + helper.stdout.read(len(expected) - len(header))
        ms = (time.perf_counter_ns() - started) / 1e6
        extra, stderr = helper.communicate(timeout=10)
        assert (frames, extra, stderr, helper.returncode) == (expected, b"", b"", 0), (
            frames, extra, stderr)
    return dict(ms=ms, pid=helper.pid, begin=begin, end=time.time_ns() // 1_000_000)


def main():
    before, after = map(Path.resolve, map(Path, sys.argv[1:]))
    scratch = Path(".scratch").resolve()
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        repo = Path(tmp)
        env = {k: v for k, v in os.environ.items()
               if not k.upper().startswith(("GIT_", "GITD_", "LC_"))}
        env.update(HOME=tmp, XDG_CONFIG_HOME=tmp, LC_ALL="C",
                   GIT_CONFIG_GLOBAL=str(repo / "empty-config"), GIT_CONFIG_NOSYSTEM="1")

        def git(*argv):
            return subprocess.check_output(["git", *argv], env=env, cwd=repo)

        git("init", "-q")
        git("-c", "user.name=T", "-c", "user.email=t@example.invalid",
            "commit", "--allow-empty", "-qm", "fixture")
        head = git("rev-parse", "HEAD")
        version = git("--version")
        cases = {
            "fallback": (["--version"], b'{"fallback":true}\n'),
            "native": (["rev-parse", "HEAD"], b'{"stream":"stdout","len":%d}\n' % len(head)
                       + head + b'{"exit":0,"route":"native"}\n'),
        }
        samples = []
        for i in range(30):
            started = time.perf_counter_ns()
            assert git("--version") == version
            samples.append(dict(binary="git", case="version",
                                ms=(time.perf_counter_ns() - started) / 1e6))
            binaries = [("before", before), ("after", after)]
            for label, binary in binaries[::1 if i % 2 == 0 else -1]:
                for case, (argv, expected) in cases.items():
                    sample = first_response(binary, repo, env, argv, expected)
                    samples.append(dict(binary=label, case=case, **sample))
        (scratch / "cold-start.json").write_text(json.dumps(samples))
        print(version.decode().strip())
        print("Median ms (30 samples, process launch through first complete reply)")
        groups = [("git", "version")] + [(b, c) for c in cases for b in ("before", "after")]
        for label, case in groups:
            times = [s["ms"] for s in samples if (s["binary"], s["case"]) == (label, case)]
            print(f"{label} {case}: {statistics.median(times):.3f}")


if __name__ == "__main__":
    main()
