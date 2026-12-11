//! Worktree comparisons with a gitoxide-specific stat setting.

use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use super::cases::{DIFF, config, git, write};
use super::common::{
    Expect::{Fallback, Native},
    Harness,
};

#[test]
fn gitoxide_stat_setting_matches_git() {
    let mut h = Harness::new(testkit::Fixture::Clean);
    h.env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    config(&h, "core.trustctime", "false");

    let root = h.repo.path();
    let path = root.join("tracked");
    let index = root.join(".git/index");
    let second = UNIX_EPOCH + Duration::from_secs(1_900_000_000);
    let file_time = second + Duration::from_millis(200);
    let index_time = second + Duration::from_millis(800);
    let set_mtime = |path: &Path, time| {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        assert_eq!(fs::metadata(path).unwrap().modified().unwrap(), time);
    };
    write(&h, "tracked", "old");
    set_mtime(&path, file_time);
    git(&h, &["add", "tracked"]);
    git(&h, &["commit", "-qm", "record the original stat"]);
    let bytes = fs::read(&index).unwrap();
    let restore_index = || {
        fs::write(&index, &bytes).unwrap();
        set_mtime(&index, index_time);
    };

    for (setting, content, route) in [(None, "old", Native), (Some("true"), "new", Fallback)] {
        h.name = format!("gitoxide.core.useNsec={setting:?}");
        if let Some(value) = setting {
            config(&h, "gitoxide.core.useNsec", value);
        }
        write(&h, "tracked", content);
        set_mtime(&path, file_time);
        for args in [
            &["status", "--porcelain=v2"][..],
            DIFF,
            &["diff", "--name-status", "-z", "HEAD", "--"],
        ] {
            restore_index();
            let oracle = h.git(args);
            assert!(oracle.status.success());
            assert_eq!(oracle.stderr, b"");
            if setting.is_none() {
                assert_eq!(oracle.stdout, b"");
            }
            restore_index();
            h.assert_route(args, route, Some(oracle));
        }
    }
}
