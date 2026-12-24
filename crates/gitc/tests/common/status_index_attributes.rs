//! Attributes git takes from the index because the work tree has no
//! `.gitattributes`. It does so whatever the entry's mode (`attr.c`,
//! `read_attr_from_index`), where gix passes over one that is not a plain
//! file, so such a call is git's. The other calls stay where they were.

use std::fs;

use super::cases::{DESKTOP, DIFF, QUIET, V1, V2_BRANCH, config, git, write};
use super::common::{Expect, Harness};

const DIFF_HEAD: &[&str] = &["diff", "--name-only", "HEAD", "--"];

/// The attributes of the file `f`, and a content that they convert to the
/// one the index has.
const ATTRIBUTES: &[(&str, &str)] = &[
    ("text", "one $Id$\r\ntwo\r\n"),
    ("eol=lf", "one $Id$\r\ntwo\r\n"),
    ("filter=lower", "ONE $Id$\ntwo\n"),
    ("ident", "one $Id: 0123 $\ntwo\n"),
];

/// Asks about the file `f` in `dir`, with the attributes in that directory.
pub(crate) fn check(h: &Harness, dir: &str) {
    config(h, "core.autocrlf", "false");
    // `text` alone asks for the line endings of the system.
    config(h, "core.eol", "lf");
    config(h, "filter.lower.clean", "sed s/ONE/one/");
    let [file, rules] = ["f", ".gitattributes"].map(|name| format!("{dir}{name}"));
    for (attributes, same) in ATTRIBUTES {
        let endings = ["text", "eol=lf"].contains(attributes);
        for mode in ["-x", "+x"] {
            write(h, &file, "one $Id$\ntwo\n");
            write(h, &rules, &format!("f {attributes}\n"));
            git(h, &["add", &file, &rules]);
            git(h, &["update-index", &format!("--chmod={mode}"), &rules]);
            git(h, &["commit", "-q", "--no-gpg-sign", "-m", "state"]);
            // git writes the index it refreshed when it can, and would then
            // no longer warn about the file.
            let lock = h.repo.path().join(".git/index.lock");
            fs::write(&lock, "").unwrap();
            for there in [true, false] {
                if !there {
                    fs::remove_file(h.repo.path().join(&rules)).unwrap();
                }
                let status = [V1, V2_BRANCH, DESKTOP, QUIET];
                let status = status[usize::from(there) * 2 + usize::from(mode == "+x")];
                for (content, now) in [("same", *same), ("other", "one $Id$\ntwo\nmore\n")] {
                    write(h, &file, now);
                    let seen = there || mode == "-x";
                    let expect = if seen && endings && content == "other" {
                        Expect::Native
                    } else {
                        Expect::Fallback
                    };
                    *h.case.borrow_mut() =
                        format!("{rules} {mode} {attributes}, there: {there}, {content}");
                    for args in [status, DIFF, DIFF_HEAD] {
                        h.assert(args, expect);
                    }
                }
            }
            fs::remove_file(&lock).unwrap();
        }
    }
}
