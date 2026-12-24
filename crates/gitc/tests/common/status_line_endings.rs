//! A tracked file that gets another size, with and without a conversion of
//! its line endings. Before 2.98 git calls it modified by the size alone;
//! since then, if it converts the file, by what the content converts to
//! (`read-cache.c`, `ie_modified`). Where the two differ the call is git's.

use std::fs;

use super::cases::{git, write};
use super::common::{Expect, Harness};

/// `core.autocrlf`, the attributes of every file, and whether git converts
/// line endings with them.
const SETTINGS: &[(&str, &str, bool)] = &[
    ("true", "", true),
    ("input", "", true),
    ("false", "* text", true),
    ("false", "* text eol=crlf", true),
    ("false", "* text=auto", true),
    ("false", "", false),
    ("true", "* -text", false),
];

/// Asks `forms` in turn about `file` in the repository at `dir`, whose
/// indexed content has the line ending LF alone.
pub(crate) fn check(h: &Harness, dir: &str, file: &str, forms: &[&[&str]]) {
    let path = format!("{dir}/{file}");
    let found = h.git(&["-C", dir, "rev-parse", "--absolute-git-dir"]);
    let git_dir = String::from_utf8(found.stdout).unwrap();
    let blob = h.git(&["-C", dir, "cat-file", "blob", &format!(":{file}")]);
    let lf = String::from_utf8(blob.stdout).unwrap() + "two\nthree\n";
    write(h, &path, &lf);
    git(h, &["-C", dir, "config", "core.autocrlf", "false"]);
    git(
        h,
        &["-C", dir, "commit", "-q", "--no-gpg-sign", "-am", "lines"],
    );
    if !dir.is_empty() && dir != "." {
        git(h, &["add", dir]);
    }
    let crlf = lf.replace('\n', "\r\n");
    // The file as the index has its stat data, as it is now, and whether
    // only line endings differ.
    let changes = [
        ("CRLF to LF", &crlf, lf.clone(), true),
        ("LF to CRLF", &lf, crlf.clone(), true),
        ("CRLF to both", &crlf, crlf.replacen("\r\n", "\n", 1), true),
        ("CRLF to LF and a line", &crlf, lf.clone() + "more\n", false),
        (
            "LF to CRLF and a line",
            &lf,
            crlf.clone() + "more\r\n",
            false,
        ),
        ("a line", &crlf, crlf.clone() + "more\r\n", false),
        ("the same size", &lf, lf.replacen("two", "TWO", 1), false),
    ];
    for (i, &(autocrlf, attributes, converted)) in SETTINGS.iter().enumerate() {
        git(h, &["-C", dir, "config", "core.autocrlf", autocrlf]);
        let info = std::path::Path::new(git_dir.trim()).join("info");
        fs::create_dir_all(&info).unwrap();
        fs::write(info.join("attributes"), format!("{attributes}\n")).unwrap();
        for (j, (change, before, now, only_endings)) in changes.iter().enumerate() {
            let args = forms[(i + j) % forms.len()];
            *h.case.borrow_mut() = format!("autocrlf={autocrlf} {attributes:?}: {change}");
            write(h, &path, before);
            git(h, &["-C", dir, "add", file]);
            write(h, &path, now);
            let expect = if converted && *only_endings {
                Expect::Fallback
            } else {
                Expect::Native
            };
            // The daemon first: git may write the index it refreshed.
            h.assert_route(args, expect, None);
        }
    }
}
