"""Settle a disposable Git checkout and record possible racily clean entries."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

repo, report = map(Path, sys.argv[1:])
env = {**os.environ, "GIT_OPTIONAL_LOCKS": "1"}


def git(*args):
    return subprocess.check_output(["git", *args], cwd=repo, env=env)


index = Path(os.fsdecode(git("rev-parse", "--path-format=absolute", "--git-path", "index").rstrip(b"\r\n")))


def index_state():
    # --debug -z emits a NUL after each name and a stat block after that.
    raw = git("ls-files", "--debug", "-z").replace(b"\r\n", b"\n")
    mtimes = [int(match) for match in re.findall(rb"\0  ctime: [^\n]+\n  mtime: ([0-9]+):", raw)]
    if not mtimes or len(mtimes) != raw.count(b"\0"):
        raise RuntimeError("cannot read the target index entry mtimes")
    second = index.stat().st_mtime_ns // 1_000_000_000
    # Compare seconds so the check works even when Git uses coarse timestamps.
    return {"index_mtime_s": second, "newest_entry_mtime_s": max(mtimes),
            "entries": len(mtimes), "potentially_racy": sum(mtime >= second for mtime in mtimes)}


before = index_state()
next_second = max(before["index_mtime_s"], before["newest_entry_mtime_s"]) + 1
time.sleep(max(0, next_second - time.time()))
git("update-index", "--refresh", "--force-write-index")
after = index_state()
report.parent.mkdir(parents=True, exist_ok=True)
report.write_text(json.dumps({"before": before, "after": after}, indent=2) + "\n")
message = f"Potentially racy index entries: {before['potentially_racy']} -> {after['potentially_racy']} of {after['entries']}"
print(message)
if os.environ.get("GITHUB_STEP_SUMMARY"):
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf-8") as summary:
        summary.write(f"\n{message}\n")
if after["potentially_racy"]:
    raise RuntimeError("target checkout did not settle")
