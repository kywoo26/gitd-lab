"""Drive a private gitd through startup and three native requests for the 4688 audit."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import uuid


def exchange(stream_in, stream_out, request):
    stream_in.write(json.dumps(request).encode() + b"\n")
    stream_in.flush()
    stdout = bytearray()
    while True:
        header = json.loads(stream_out.readline())
        if "stream" not in header:
            return header, bytes(stdout)
        assert header["stream"] == "stdout", header
        remaining = header["len"]
        while remaining:
            chunk = stream_out.read(remaining)
            assert chunk
            stdout.extend(chunk)
            remaining -= len(chunk)


def pipe_connection(path, daemon):
    deadline = time.monotonic() + 10
    while daemon.poll() is None and time.monotonic() < deadline:
        try:
            return open(path, "r+b", buffering=0)
        except (FileNotFoundError, PermissionError):
            time.sleep(0.02)
    raise RuntimeError("private audit pipe did not open")


def session(transport, layout, env, repos, heads, binary):
    pipe = rf"\\.\pipe\gitd-audit-{uuid.uuid4()}"
    child_env = {**env, "GITD_SOCKET": pipe}
    compared = {k: v for k, v in env.items() if k.startswith(("GIT_", "LC_"))
                or k in ("HOME", "USERPROFILE", "HOMEDRIVE", "HOMEPATH", "XDG_CONFIG_HOME",
                         "LANG", "LANGUAGE", "TZ")}
    cmd = [binary] + (["--stdio"] if transport == "stdio" else [])
    phases = []
    with subprocess.Popen(cmd, env=child_env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as daemon:
        conn = None
        try:
            if transport == "pipe":
                conn = pipe_connection(pipe, daemon)
            writer, reader = (conn, conn) if conn else (daemon.stdin, daemon.stdout)
            def ask(repo, args):
                return exchange(writer, reader, dict(v=2, cwd=str(repo), argv=args, env=compared))

            # Wait for one-time preparation without opening either audited repository.
            assert ask(repos[0] / "missing", ["rev-parse", "HEAD"]) == ({"fallback": True}, b"")
            for label, i in [("first", 0), ("repeat", 0), ("other", 1)]:
                # Separate the audit log's timestamps at the phase boundaries.
                time.sleep(0.15)
                phases.append((label, time.time_ns() // 1_000_000))
                time.sleep(0.15)
                assert ask(repos[i], ["rev-parse", "HEAD"]) == (
                    {"exit": 0, "route": "native"}, heads[i])
                # Exercise system attributes as well as the configuration locations.
                assert ask(repos[i], ["status", "--porcelain=v2"]) == (
                    {"exit": 0, "route": "native"}, b"")
        finally:
            if conn:
                conn.close()
            if transport == "pipe":
                daemon.kill()
            daemon.stdin.close()
            daemon.wait(timeout=10)
    return dict(transport=transport, layout=layout, pid=daemon.pid, phases=phases)


def main():
    binary, report = map(Path, sys.argv[1:])
    scratch = Path(".scratch").resolve()
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        root = Path(tmp)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GIT_", "GITD_"))
               and k != "EXEPATH"}
        for name in ["GLOBAL", "SYSTEM"]:
            path = root / name
            path.touch()
            env["GIT_CONFIG_" + name] = str(path)
        repos = [root / "a", root / "b"]
        heads = []
        for repo in repos:
            subprocess.run(["git", "init", "-q", "-b", "main", repo], env=env, check=True)
            subprocess.run(["git", "-c", "user.name=T", "-c", "user.email=t@example.invalid",
                            "commit", "--allow-empty", "-qm", repo.name], cwd=repo, env=env, check=True)
            heads.append(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, env=env))
        alternate = root / "alternate"
        core = Path(subprocess.check_output(["git", "--exec-path"], env=env, text=True).strip())
        # Keep Git and its DLLs together but present a layout unknown to gix-path.
        subprocess.run(["cmd", "/d", "/c", "mklink", "/J", alternate, core.parent.parent / "bin"],
                       check=True, stdout=subprocess.DEVNULL)
        sessions = []
        for layout in ["installed", "alternate"]:
            if layout == "alternate":
                env["PATH"] = str(alternate) + os.pathsep + env["PATH"]
                assert (alternate / "git.exe").is_file()
            for transport in ["stdio", "pipe"]:
                sessions.append(session(transport, layout, env, repos, heads, binary.resolve()))
        report.write_text(json.dumps(sessions))


if __name__ == "__main__":
    main()
