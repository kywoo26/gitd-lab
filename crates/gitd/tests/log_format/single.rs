#![expect(
    clippy::as_conversions,
    reason = "The remainder modulo four is a valid atom index"
)]
use super::{AUTHOR, Worker};

fn call(format: &str, name: &str) -> Vec<String> {
    ["log", "-1", &format!("--format={format}"), name, "--"]
        .map(str::to_owned)
        .into()
}

#[test]
fn ordered_pairs_on_a_named_merge() {
    let mut worker = Worker::new();
    let base = worker.base.clone();
    let other = worker.commit(AUTHOR, b"", b"second", &[]);
    let merge = worker.commit(
        AUTHOR,
        b"",
        b" \t\r\n  title\t\r\n line two  \n\nbody",
        &[&other, &base],
    );
    worker.reset(&base);
    worker.set_ref("refs/heads/topic", &merge);
    let atoms = ["%H", "%s", "%P", "%x00"];
    for a in atoms {
        for b in atoms {
            for prefix in ["", "format:"] {
                let format = format!("{prefix}{a}{b}{a}");
                assert!(worker.check(&format, &call(&format, "topic")));
            }
        }
    }
    // Fixed xorshift32 seed. Exercise longer runs and repeated fields as
    // well as every ordered pair above; the format is the failure label.
    let mut seed = 0x1190_abcd_u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..64 {
        let len = 1 + next() % 24;
        let mut format = String::new();
        for _ in 0..len {
            format.push_str(atoms[(next() % 4) as usize]);
        }
        assert!(worker.check(&format, &call(&format, "topic")), "{format}");
    }
    assert!(worker.git(&["pack-refs", "--all"], None).status.success());
    assert!(worker.check("packed", &call("%H%x00%s%x00%P", "refs/heads/topic")));
    worker.set_ref("refs/tags/topic", &other);
    assert!(worker.ask(&call("%s", "topic")).is_none());
    worker.report();
}

#[test]
fn message_bytes_and_fallback() {
    let mut worker = Worker::new();
    for msg in [
        b"".as_slice(),
        b" \n\r\n",
        b"\xff\x0b\x0c",
        "한글\r\n".as_bytes(),
    ] {
        let id = worker.commit(AUTHOR, b"", msg, &[]);
        worker.reset(&id);
        assert!(worker.check("root", &call("%H%x00%s%x00%P", "HEAD")));
    }
    let id = worker.commit(AUTHOR, b"encoding ISO-8859-1\n", b"caf\xe9", &[]);
    worker.reset(&id);
    assert!(worker.ask(&call("%H%x00%s", "main")).is_none());
    assert!(worker.check("empty range", &call("%s", "main..HEAD")));
    for (template, name) in [("%H%h", "main"), ("%H", "missing"), ("%s", "main...HEAD")] {
        assert!(worker.ask(&call(template, name)).is_none());
    }
    worker.report();
}
