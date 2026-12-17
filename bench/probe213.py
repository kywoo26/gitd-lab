"""Measure test-only optimization on separate warm trees in a single job."""
import os
import shutil
import subprocess
import time
from pathlib import Path

def run(*cmd):
    start=time.monotonic()
    subprocess.run(cmd,check=True)
    print("WALL",*cmd,round(time.monotonic()-start,3),flush=True)

roots = Path.cwd()
manifest=Path("Cargo.toml")
source=manifest.read_text(encoding="utf-8")
variants={"A":[],"B":["gitd"],"C":["gitd", "gitd-proto"]}
for label in variants:
    target=roots/(f"target-{label}")
    if (roots/"target").exists():
        shutil.copytree(roots/"target", target, symlinks=True)
for idx, label in enumerate("ABCCBA"):
    print("ROUND",idx,label,variants[label],flush=True)
    os.environ["CARGO_TARGET_DIR"]=str(roots/f"target-{label}")
    manifest.write_text(source+"".join(f'\n[profile.test.package.{pkg}]\nopt-level = 1\n' for pkg in variants[label]), encoding="utf-8")
    run("/usr/bin/time","-f","BUILD %e %U %S","cargo","test","--locked","--workspace","--no-run","--quiet")
    run("/usr/bin/time","-f","EXEC %e %U %S","cargo","nextest","run","--locked","--workspace","--status-level","pass","--show-progress","none","--no-tests","fail","--retries","0")
