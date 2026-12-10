//! Parity for the accepted shape of ignore and attribute files.

use std::fs;
use std::time::{Duration, UNIX_EPOCH};

use super::cases::{Case, DIFF, case, config, git, run, write};
use super::common::{Expect, Harness};

use Expect::{Fallback, Native};

/// A changed file whose content comparison reads the replacement rule.
fn changed_with_rule(harness: &Harness, name: &str, rule: &str) {
    write(harness, ".gitattributes", "* text eol=crlf\n");
    write(harness, name, "abc\r\n");
    git(harness, &["add", "--", name]);
    git(harness, &["commit", "-q", "--no-gpg-sign", "-m", "crlf"]);
    write(harness, ".gitattributes", rule);
    change_tracked_crlf(harness, name);
}

/// Keep the file modified after either the caller or the oracle runs Git.
fn change_tracked_crlf(harness: &Harness, name: &str) {
    write(harness, name, "xyz\r\n");
    fs::File::options()
        .write(true)
        .open(harness.repo.path().join(name))
        .unwrap()
        .set_modified(UNIX_EPOCH + Duration::from_secs(1_600_000_000))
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
            change_tracked_crlf(h, "with space");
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
        |h| changed_with_rule(h, "tracked.txt", "+/v8tracked.txt text eol=crlf\r\n"),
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
                changed_with_rule(h, name, "\" \" text eol=crlf\r\n");
            },
            Fallback,
        )
    },
    #[cfg(unix)]
    case(
        "negated ignore pattern made of a tab alone",
        |h| {
            write(h, ".gitignore", "*\n!\t\n");
            write(h, "\t", "x");
        },
        Fallback,
    ),
    #[cfg(unix)]
    Case {
        args: DIFF,
        ..case(
            "unquoted form feed is the whole attribute pattern",
            |h| changed_with_rule(h, "\x0c", "\x0c text eol=crlf\n"),
            Fallback,
        )
    },
    case(
        "ignore pattern with 64 star backtracks",
        |h| {
            write(h, ".gitignore", &format!("{}\n", "*a".repeat(64)));
            write(h, &"a".repeat(64), "x");
        },
        Fallback,
    ),
    case(
        "mixed-case range in an ignore pattern",
        |h| {
            config(h, "core.ignoreCase", "true");
            write(h, ".gitignore", "[A-z]\n");
            write(h, "_", "x");
        },
        Fallback,
    ),
    Case {
        args: DIFF,
        ..case(
            "descending attribute range",
            |h| {
                config(h, "core.ignoreCase", "true");
                changed_with_rule(h, "b", "[z-a] text eol=crlf\n");
            },
            Fallback,
        )
    },
    case(
        "double star in the middle of a path component",
        |h| {
            write(h, ".gitignore", "a**/b\n");
            write(h, "ab", "x");
        },
        Fallback,
    ),
    Case {
        args: DIFF,
        ..case(
            "attribute double star in the middle of a path component",
            |h| changed_with_rule(h, "a/x/b", "a**/b text eol=crlf\n"),
            Fallback,
        )
    },
    case(
        "unpaired uppercase literal in an ignore class",
        |h| {
            config(h, "core.ignoreCase", "true");
            write(h, ".gitignore", "[A]\n");
            write(h, "a", "x");
        },
        Fallback,
    ),
    Case {
        args: DIFF,
        ..case(
            "attribute double star at the end of a path component",
            |h| changed_with_rule(h, "a/bc/d", "a/b** text eol=crlf\n"),
            Fallback,
        )
    },
    case(
        "paired class literals and whole-component double stars",
        |h| {
            config(h, "core.ignoreCase", "true");
            write(h, ".gitignore", "[Bb]in/\n[Dd]ebug/\n**/x\nx/**\na/**/b\n");
            for path in ["Bin/out", "debug/out", "dir/x", "x/out", "a/sub/b"] {
                write(h, path, "ignored");
            }
        },
        Native,
    ),
];

#[test]
fn rule_file_shapes_match_git() {
    run(STATES, |_| {});
}
