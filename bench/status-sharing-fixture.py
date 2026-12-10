"""Disposable Windows runner probe for #83."""
import json
import os
from pathlib import Path
import subprocess
import sys

root = Path(".scratch/sharing-fixture").resolve()
root.mkdir(exist_ok=True)
git = os.environ["GITD_BENCH_GIT"]
env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
env.update(GIT_CONFIG_NOSYSTEM="1", GIT_OPTIONAL_LOCKS="0", HOME=str(root.parent / "empty-home"))
Path(env["HOME"]).mkdir(exist_ok=True)


def run(*args, check=True):
    return subprocess.run([git, *args], cwd=root, env=env, capture_output=True, check=check)


def prep():
    run("init", "-q", "-b", "main", "--template=")
    (root / "docs").mkdir()
    paths = [root / "docs/readme"]
    for i in range(1600):
        directory = root / f"d{i // 100:02}/s{i % 100:02}"
        directory.mkdir(parents=True)
        if i < 199:
            paths.append(directory / "file.txt")
    for path in paths:
        path.write_bytes(b"before\n")
        os.utime(path, (1704067200, 1704067200))
    run("add", ".")
    run("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-qm", "fixture")


def parity():
    daemon = Path("target/release/gitd.exe").resolve()
    proc = subprocess.Popen([daemon, "--stdio"], cwd=root, env=env,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    request_env = {k: v for k, v in env.items() if k.startswith(("GIT_", "LC_")) or
                   k in ("HOME", "XDG_CONFIG_HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "TZ", "LANG", "LANGUAGE")}

    def ask(name, must_warn=False):
        for args in (["status", "-z", "-uall"], ["status", "--porcelain=v2", "-z", "-uall"]):
            reference = run(*args)
            if must_warn:
                assert reference.stderr, (name, reference)
            frame = dict(v=2, cwd=str(root), argv=args, env=request_env)
            proc.stdin.write(json.dumps(frame).encode() + b"\n")
            proc.stdin.flush()
            chunks = {"stdout": b"", "stderr": b""}
            while True:
                reply = json.loads(proc.stdout.readline())
                if "stream" not in reply:
                    break
                chunks[reply["stream"]] += proc.stdout.read(reply["len"])
            if reply.get("fallback"):
                assert not any(chunks.values())
            else:
                assert reply == {"route": "native", "exit": reference.returncode}
                assert (chunks["stdout"], chunks["stderr"]) == (reference.stdout, reference.stderr)
            print(name, args, reply, flush=True)

    try:
        ask("clean")
        file = root / "d00/s00/file.txt"
        stamp = file.stat().st_mtime_ns
        file.write_bytes(b"after!\n")
        os.utime(file, ns=(stamp, stamp))
        os.utime(root / ".git/index", ns=(stamp, stamp))
        ask("same-size racy")
        file.unlink()
        ask("delete")
        file.mkdir()
        (file / "new").touch()
        ask("replace with directory")
        (root / ".gitignore").write_bytes(b"new\n")
        ask("add ignore")
        (root / ".gitignore").write_bytes(b"other\n")
        ask("replace ignore")
        # Refuse enumeration while preserving access to the repo and its index.
        path = root / "denied"
        path.mkdir()
        (path / "hidden").touch()
        who = subprocess.check_output(["whoami"], text=True).strip()
        subprocess.run(["icacls", str(path), "/deny", f"{who}:(RD)"], check=True)
        try:
            ask("unreadable directory", must_warn=True)
        finally:
            subprocess.run(["icacls", str(path), "/remove:d", who], check=True)
        ask("read restored")
    finally:
        proc.stdin.close()
        assert proc.wait(timeout=15) == 0


if sys.argv[1] == "prepare":
    prep()
else:
    parity()
