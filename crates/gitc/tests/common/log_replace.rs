//! Single-ref log must leave replacements and their diagnostics to Git.

use std::fs;

use testkit::Fixture;

use super::common::{Expect::Fallback, Expect::Native, Harness};

#[test]
fn generated_single_ref_log_replace_routes() {
    let harness = Harness::new(Fixture::Clean);
    let git = |args: &[&str]| {
        let output = harness.git(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["commit", "--allow-empty", "-m", "base"]);
    git(&["branch", "old"]);
    git(&["switch", "-c", "new"]);
    git(&["commit", "--allow-empty", "-m", "new"]);
    git(&["switch", "old"]);

    let check = |label: &str, expect| {
        harness.case.replace(label.into());
        for name in ["HEAD", "old", "refs/heads/old"] {
            for count in [&["-1"][..], &["-n", "1"], &["--max-count=1"]] {
                for format in ["--format=%s", "--format=%H%x00%s%x00%P", "--format=%H"] {
                    let args = [&["log"][..], count, &[format, name, "--"]].concat();
                    harness.assert(&args, expect);
                }
            }
        }
    };
    let subject = || git(&["log", "-n", "1", "--format=%s", "old", "--"]);
    let old = git(&["rev-parse", "old"]);
    let new = git(&["rev-parse", "new"]);
    let refs = harness.cwd.join(".git/refs/replace");
    let replacement = refs.join(old.trim());

    assert_eq!(subject(), "base\n");
    check("absent", Native);
    fs::create_dir(&refs).unwrap();
    check("empty", Native);

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../heads/new", &replacement).unwrap();
        assert_eq!(subject(), "new\n");
        check("symlink", Fallback);
        fs::remove_file(&replacement).unwrap();
    }

    fs::write(&replacement, &new).unwrap();
    assert_eq!(subject(), "new\n");
    check("loose", Fallback);
    git(&["pack-refs", "--all", "--prune"]);
    assert!(!replacement.exists());
    assert_eq!(subject(), "new\n");
    check("packed", Fallback);
    git(&["replace", "-d", old.trim()]);

    fs::create_dir_all(&refs).unwrap();
    fs::write(refs.join("a..b"), new).unwrap();
    check("bad name", Fallback);
}
