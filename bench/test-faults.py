"""Check that the expected test detects each known fault.

    python3 bench/test-faults.py <commit>

Run from the repository root on Linux before and after the change, using the same Git.
In a temporary copy under .scratch, this script introduces one fault at a
time, checks the failing test and its diagnostic, then restores the source
and checks that the same test passes. A test can cover several faults.
Check that both runs succeeded before comparing the results for every fault.

Use test-inventory.py to record every Git comparison, including repeats.
Measure test time separately with GITD_COMPARISONS unset.
"""

import os
from pathlib import Path
import subprocess
import sys
import tempfile


NATIVE = "gitd/src/native/"
SUBMODULE = "gitc", "native_status_submodule", "submodule_states_match_git"
PACK = "gitc", "pack_index", "pack_indexes_match_git_at_load_time"
MATRIX = "gitd", "config_values", "every_checked_key_and_value_matches_git_or_falls_back"

# Test, source, unique anchor, replacement and the required failure diagnostics.
FAULTS = [
    (SUBMODULE, NATIVE + "status/v1.rs", "for (path, entry) in &changes.tracked {",
     """for (path, entry) in &changes.tracked {
        if staged(entry) == b'M' && entry.index.is_some_and(|(m, _)|
            m == gix::index::entry::Mode::COMMIT) { continue; }""",
     ["new commit, staged", '"status", "-z", "-uall"', "stdout differs at byte 0"]),
    (SUBMODULE, NATIVE + "status/collect.rs", "Worktree::Deleted => Some((path, b'D')),",
     """Worktree::Deleted if mode == Mode::COMMIT => None,
        Worktree::Deleted => Some((path, b'D')),""",
     ["directory gone", '"diff", "--name-status"', "stdout differs at byte 0"]),
    (PACK, NATIVE + "ls_tree.rs", "Some(out)",
     """if repo.common_dir().join("objects/pack/multi-pack-index").is_file() {
            out.push(b'!');
        }
        Some(out)""",
     ["single pack with MIDX", "ls-tree", "stdout differs at byte 12"]),
    (PACK, NATIVE + "show/mod.rs", "if show.textconv {",
     """if show.textconv && repo.common_dir().join("objects/pack").read_dir().ok()?
            .flatten().filter(|e| e.path().extension().is_some_and(|x| x == "pack"))
            .count() > 1 { return Some(Vec::new()); }
        if show.textconv {""",
     ["multiple packs after repack -d --write-midx", "--textconv", "stdout differs at byte 0"]),
    # Reproduce the outstanding writer at the exact point of use (#199, #203).
    (("spawn-tax", "v2_agent", "t2_rewrite_touch_miss_rename_hit"),
     "spawn-tax/tests/v2_agent.rs", '.expect("set mtime");',
     """.expect("set mtime");
        let _writer = fs::File::options().write(true).open(&exe).unwrap();""",
     ["run exe", "code: 26"]),
    (("gitd", "status_states", "submodule_init::child_status_never_executes_configured_programs"),
     "gitd/tests/status_states/submodule_init.rs", 'lab.git_asked(&["status", "--porcelain=v2"]);',
     """let _writer = fsmonitor.then(|| fs::File::options().write(true)
            .open(lab.path("module/monitor")).unwrap());
        lab.git_asked(&["status", "--porcelain=v2"]);""",
     ["fsmonitor=true"]),
    (("gitc", "native_objects", "cat_file::the_size_of_a_path_matches_git_in_every_fixture"),
     NATIVE + "cat_file.rs", "header.size()).into_bytes()", "(header.size() + 1)).into_bytes()",
     ["cat-file", "stdout differs at byte 0"]),
    (("gitc", "native", "every_form_is_answered_in_process"),
     "gitc/src/main.rs", "return Ok(code);", "return Ok(code + 1);",
     ["exit status differs"]),
    (("gitd", "status_states", "common_states_are_answered_in_process"),
     NATIVE + "status/v2.rs", '"# branch.oid {head}', '"# branch.oid !{head}',
     ["clean, seed 0", "branch.oid !"]),
    (("gitd", "config_get", "every_value_in_every_place_matches_git_or_falls_back"),
     NATIVE + "config_get.rs", "code: 1,", "code: 0,", ["sect.missing", "daemon"]),
    (MATRIX, NATIVE + "config/value.rs", "Date => date(value),",
     'Date => value == "isox" || date(value),',
     ['[log] date = Some("isox")', "git log", "--textconv", "native code 0, Git code Some(128)"]),
]


def run(test, expected=None):
    package, binary, name = test
    env = os.environ.copy()
    if test == MATRIX:
        env["GITD_CONFIG_VALUES_FULL"] = "1"
    if package == "gitc":
        # cargo test -p gitc alone could pick up the previous daemon.
        subprocess.run(["cargo", "build", "--locked", "-p", "gitd"], check=True)
    result = subprocess.run(
        ["cargo", "test", "--locked", "-p", package, "--test", binary, "--", "--exact", name],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace",
    )
    signs = ["test result: ok. 1 passed"] if expected is None else [
        "test result: FAILED. 0 passed; 1 failed", f"test {name} ... FAILED", *expected,
    ]
    if (result.returncode == 0) != (expected is None) or not all(s in result.stdout for s in signs):
        sys.exit(result.stdout + f"\nExpected {signs!r}")
    print(binary, name, "clean" if expected is None else expected, flush=True)


def main(rev):
    scratch = Path(".scratch").resolve()
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=scratch) as copy:
        archive = subprocess.check_output(["git", "archive", rev])
        subprocess.run(["tar", "-xf", "-", "-C", copy], input=archive, check=True)
        os.environ["TMPDIR"] = str(scratch)
        os.environ.pop("CARGO_TARGET_DIR", None)
        os.environ.pop("GITD_COMPARISONS", None)
        os.environ.pop("GITD_CONFIG_VALUES_FULL", None)
        os.chdir(copy)
        for test, filename, old, new, expected in FAULTS:
            path = Path("crates", filename)
            source = path.read_text()
            if source.count(old) != 1:
                sys.exit(f"{path}: expected one occurrence of {old!r}")
            path.write_text(source.replace(old, new))
            run(test, expected)
            path.write_text(source)
            run(test)


if __name__ == "__main__":
    if len(sys.argv) == 1 or sys.argv[1] in ("-h", "--help"):
        print(__doc__, end="")
        sys.exit(0)
    main(sys.argv[1])
