//! Parity for the accepted shape of ignore and attribute files.

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use super::cases::{Case, DIFF, case, config, git, run, write};
use super::common::{Expect, Harness};

use Expect::{Fallback, Native};

/// Keep the worktree file racily clean so both engines compare its
/// CRLF content with the normalized blob using the replacement rule.
fn racy_crlf(harness: &Harness, name: &str, rule: &str) {
    config(harness, "core.trustctime", "false");
    write(harness, ".gitattributes", "* text eol=crlf\n");
    write(harness, name, "abc\r\n");
    let time = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    fs::File::options()
        .write(true)
        .open(harness.repo.path().join(name))
        .unwrap()
        .set_modified(time)
        .unwrap();
    git(harness, &["add", "--", name]);
    git(harness, &["commit", "-q", "--no-gpg-sign", "-m", "crlf"]);
    write(harness, ".gitattributes", rule);
    fs::File::options()
        .write(true)
        .open(harness.repo.path().join(".git/index"))
        .unwrap()
        .set_modified(time)
        .unwrap();
}

const STATES: &[Case] = &[
    // Rule files of an uncommon shape, which git and gix read apart.
    case(
        "attributes with a byte order mark, in the index only",
        |h| {
            write(h, "with space", "abc\r\n");
            write(
                h,
                ".gitattributes",
                "\u{feff}\"with space\" text eol=crlf\n",
            );
            git(h, &["add", "."]);
            git(h, &["commit", "-q", "--no-gpg-sign", "-m", "bom"]);
            fs::remove_file(h.repo.path().join(".gitattributes")).unwrap();
        },
        Fallback,
    ),
    case(
        "attributes whose last line ends in a carriage return",
        |h| {
            write(h, ".gitattributes", &format!("* {}\r", "x".repeat(2045)));
            write(h, "tracked.txt", "ORIGINAL\n");
        },
        Fallback,
    ),
    case(
        "ignore file with a byte order mark",
        |h| {
            write(h, ".gitignore", "\u{feff}visible\n");
            write(h, "visible", "x\n");
        },
        Fallback,
    ),
    case(
        "rule files with CRLF and no end on the last line",
        |h| {
            write(h, ".gitignore", "*.log\r\nbuild/");
            write(h, ".gitattributes", "*.txt -text\r\n*.bin binary");
            write(h, "x.log", "x\n");
            write(h, "tracked.txt", "ORIGINAL\n");
        },
        Native,
    ),
    case(
        "ASCII ignore pattern mistaken for a byte order mark",
        |h| {
            write(h, ".gitignore", "+/v8visible\r\n");
            write(h, "+/v8visible", "x");
            write(h, "visible", "x");
        },
        Fallback,
    ),
    case(
        "ASCII attribute pattern mistaken for a byte order mark",
        |h| racy_crlf(h, "tracked.txt", "+/v8tracked.txt text eol=crlf\r\n"),
        Fallback,
    ),
    #[cfg(unix)]
    case(
        "ignore pattern made of a tab alone",
        |h| {
            write(h, ".gitignore", "\t\r\n");
            write(h, "\t", "x");
        },
        Fallback,
    ),
    Case {
        args: DIFF,
        ..case(
            "quoted attribute pattern made of a space alone",
            |h| {
                // Windows cannot create a filename ending in a space.
                let name = if cfg!(unix) { " " } else { "tracked.txt" };
                racy_crlf(h, name, "\" \" text eol=crlf\r\n");
            },
            Fallback,
        )
    },
];

#[test]
fn rule_file_shapes_match_git() {
    run(STATES, |_| {});
}
