use std::process::Output;

/// Compares all three parts of a Git result. Byte offsets are zero-based.
#[track_caller]
pub fn assert_git_eq(fixture: &str, args: &[&str], expected: &Output, actual: &Output) {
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
