use std::fmt::Debug;
use std::io::Write as _;
use std::process::Output;
use std::sync::{LazyLock, Mutex};

/// Opt-in inventory of actual comparisons. Keep every occurrence, including
/// repeated argv. A separate file per process also works under nextest.
#[expect(
    clippy::unwrap_used,
    reason = "an incomplete inventory must fail the run"
)]
pub fn record_comparison(target: impl Debug, state: impl Debug, args: &[&str]) {
    static LOG: LazyLock<Option<(String, Mutex<std::fs::File>)>> = LazyLock::new(|| {
        let dir = std::env::var_os("GITD_COMPARISONS")?;
        let exe = std::env::current_exe().unwrap();
        let stem = exe.file_stem().unwrap().to_str().unwrap();
        let binary = stem.rsplit_once('-').map_or(stem, |(name, _)| name);
        let file = tempfile::NamedTempFile::new_in(dir)
            .unwrap()
            .keep()
            .unwrap()
            .0;
        Some((binary.to_owned(), Mutex::new(file)))
    });
    if let Some((binary, file)) = &*LOG {
        // nextest passes the test name even to binaries using unnamed workers.
        let thread = std::thread::current();
        let test = std::env::args().skip(1).find(|arg| !arg.starts_with('-'));
        let name = thread
            .name()
            .filter(|n| *n != "main")
            .or(test.as_deref())
            .unwrap_or("worker");
        let row = format!("{binary}\t{name}\t{target:?}\t{state:?}\t{args:?}\n");
        file.lock().unwrap().write_all(row.as_bytes()).unwrap();
    }
}

/// Compares all three parts of a Git result. Byte offsets are zero-based.
#[track_caller]
pub fn assert_git_eq(
    target: impl Debug,
    fixture: &str,
    args: &[&str],
    expected: &Output,
    actual: &Output,
) {
    record_comparison(target, fixture, args);
    for (stream, expected, actual) in [
        ("stdout", &expected.stdout, &actual.stdout),
        ("stderr", &expected.stderr, &actual.stderr),
    ] {
        if expected != actual {
            let offset = expected
                .iter()
                .zip(actual)
                .position(|(left, right)| left != right)
                .unwrap_or(expected.len().min(actual.len()));
            let start = offset.saturating_sub(8);
            let expected_context = expected.get(start..).unwrap_or_default();
            let actual_context = actual.get(start..).unwrap_or_default();
            assert_eq!(
                expected.get(offset),
                actual.get(offset),
                "{fixture} git {args:?}: {stream} differs at byte {offset}\n\
                 expected from byte {start}: {:02x?} ({} bytes total)\n\
                 actual from byte {start}:   {:02x?} ({} bytes total)",
                &expected_context[..expected_context.len().min(17)],
                expected.len(),
                &actual_context[..actual_context.len().min(17)],
                actual.len(),
            );
        }
    }
    assert_eq!(
        expected.status, actual.status,
        "{fixture} git {args:?}: exit status differs"
    );
}
