"""Print the test list and the sorted multiset of actual Git comparisons on Linux."""

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


# Only in the audit copy. Git's index stat checks can change the native/fallback
# split if an edit crosses a whole second. Exercise both schedules explicitly.
SCHEDULE = """    fn next_second() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        std::thread::sleep(Duration::from_nanos(1_005_000_000 - u64::from(now.subsec_nanos())));
    }
    next_second();
    lab.fresh();
    if std::env::var_os("CROSS_SECOND").is_some() {
        next_second();
    }"""

# attr.tree can change the route when Git would read a racy file's contents.
# A previous Git status may have refreshed the index. Set this before each request.
INDEX_TIME = """        let tracked = self.repo.join("tracked.txt").metadata().unwrap().modified().unwrap();
        let seconds = u64::from(std::env::var_os("CROSS_SECOND").is_some());
        std::fs::File::open(self.repo.join(".git/index")).unwrap()
            .set_modified(tracked + std::time::Duration::from_secs(seconds)).unwrap();
"""


def inventory(root):
    os.chdir(root)
    path = Path("crates/gitd/tests/status_states.rs")
    source = path.read_text()
    anchor = "    let mut rng = Rng::new(seed);\n    lab.fresh();"
    if source.count(anchor) != 1:
        sys.exit("cannot find the generated status setup")
    path.write_text(source.replace(anchor, anchor.splitlines()[0] + "\n" + SCHEDULE))
    path = Path("crates/gitd/tests/config_values.rs")
    source = path.read_text()
    anchor = "        let request = Request {"
    if source.count(anchor) != 1:
        sys.exit("cannot find the config_values request")
    path.write_text(source.replace(anchor, INDEX_TIME + anchor))
    command = ["cargo", "nextest"]
    data = subprocess.check_output(command + ["list", "--locked", "--workspace", "--message-format=json"])
    for binary, suite in sorted(json.loads(data)["rust-suites"].items()):
        for name, case in sorted(suite["testcases"].items()):
            print("test", binary, name, case["ignored"], sep="\t")

    config = ["-p", "gitd", "--test", "config_values"]
    for label, scope, extra in [
        ("default", ["--workspace"], {}),
        ("cross", ["-p", "gitd", "generated_states_match_git_or_fall_back"], {"CROSS_SECOND": "1"}),
        ("config-cross", config, {"CROSS_SECOND": "1"}),
        ("full", config, {"GITD_CONFIG_VALUES_FULL": "1"}),
        ("full-cross", config, {"GITD_CONFIG_VALUES_FULL": "1", "CROSS_SECOND": "1"}),
    ]:
        records = root / label
        records.mkdir()
        subprocess.run(command + ["run", "--locked", "--retries", "0", "--no-tests", "fail",
                                  "--status-level", "fail", "--show-progress", "none", *scope],
                       env=dict(os.environ, GITD_COMPARISONS=str(records), **extra),
                       stdout=sys.stderr, check=True)
        rows = []
        for file in records.iterdir():
            for row in file.read_text().splitlines():
                for parent in (root / ".scratch", Path(os.environ["TMPDIR"])):
                    row = re.sub(re.escape(str(parent)) + r"/\.tmp[A-Za-z0-9]{6}\b", "<temp>", row)
                rows.append(row)
        if not rows:
            sys.exit(f"no comparisons for {label}")
        for row in sorted(rows):
            print(label, row, sep="\t")


if __name__ == "__main__":
    scratch = Path(".scratch").resolve()
    scratch.mkdir(exist_ok=True)
    os.environ["TMPDIR"] = str(scratch)
    for var in ("CROSS_SECOND", "GITD_CONFIG_VALUES_FULL", "CARGO_TARGET_DIR"):
        os.environ.pop(var, None)
    with tempfile.TemporaryDirectory(dir=scratch) as copy:
        rev = sys.argv[1] if len(sys.argv) > 1 else "HEAD"
        archive = subprocess.check_output(["git", "archive", rev])
        subprocess.run(["tar", "-xf", "-", "-C", copy], input=archive, check=True)
        inventory(Path(copy))
