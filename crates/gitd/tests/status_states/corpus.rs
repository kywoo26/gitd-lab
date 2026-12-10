//! What the steps choose from: the case's random numbers, and the names,
//! rules, attributes and settings they are spent on.

use super::lab::TRACKED;

/// xorshift: the same cases on every run and platform.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }

    pub(crate) fn pick<'a, T: ?Sized>(&mut self, from: &[&'a T]) -> &'a T {
        from[self.below(from.len())]
    }

    pub(crate) fn tracked(&mut self) -> &'static str {
        TRACKED[self.below(TRACKED.len())].0
    }
}

pub(crate) const UNTRACKED: &[&str] = &[
    "new.txt",
    "dir/new.txt",
    "fresh/one.txt",
    "fresh/deep/two.txt",
    "fresh/.hidden",
    "x.log",
    "dir/sub/y.log",
    "build/out.o",
    "sp dir/f g.txt",
    "\u{c720}\u{b2c8}/\u{cf54}\u{b4dc}.txt",
    "important.txt",
    "zz/only.log",
];
pub(crate) const RULES: &[&str] = &[
    "*.txt",
    "/new.txt",
    "fresh/",
    "!important.txt",
    "dir/sub/",
    "*.o",
    "/dir/*.txt",
    "**/deep",
    "new*",
    "sp*",
    "fresh/*",
    "!fresh/one.txt",
    "\\!important.txt",
    "[a-c].txt",
];
pub(crate) const IGNORE_FILES: &[&str] = &[
    ".gitignore",
    ".git/info/exclude",
    "dir/.gitignore",
    "fresh/.gitignore",
];
pub(crate) const ATTRIBUTES: &[&str] = &[
    "* text=auto",
    "*.txt text",
    "*.txt eol=crlf",
    "*.txt eol=lf",
    "* text=auto eol=lf",
    "*.txt -text",
    "*.dat binary",
    "crlf.txt text",
    "*.txt filter=upper",
    "*.txt ident",
    "*.txt working-tree-encoding=UTF-16",
    "*.txt crlf",
    // A pattern in quotes, with and without something to undo in it.
    "\"crlf.txt\" text",
    "\"sp ace.txt\" -text",
    "\"*.txt\" eol=crlf",
    "\"a\\x2etxt\" text",
    "\"a.txt text",
];
pub(crate) const SETTINGS: &[(&str, &str)] = &[
    ("core.autocrlf", "true"),
    ("core.autocrlf", "input"),
    ("core.eol", "crlf"),
    ("core.safecrlf", "true"),
    ("core.quotePath", "false"),
    ("core.fileMode", "false"),
    ("core.symlinks", "false"),
    ("core.ignoreCase", "true"),
    ("core.trustctime", "false"),
    ("core.checkStat", "minimal"),
    ("core.untrackedCache", "true"),
    ("core.sparseCheckout", "true"),
    ("status.showUntrackedFiles", "no"),
    ("status.showUntrackedFiles", "all"),
    ("status.showStash", "true"),
    ("status.renames", "false"),
    ("status.renames", "copies"),
    ("diff.renames", "copies"),
    ("status.relativePaths", "false"),
    ("status.branch", "true"),
    ("status.short", "true"),
    ("status.aheadBehind", "false"),
    ("branch.main.remote", "."),
    ("branch.main.merge", "refs/heads/side"),
    (
        "remote.origin.fetch",
        "+refs/heads/main:refs/remotes/origin/other",
    ),
    // git reads every remote for the branch lines.
    ("remote.other.fetch", "a b"),
    ("remote.other.push", "+"),
    ("remote.other.url", "https://user:word@example.invalid/x"),
    ("transfer.credentialsInUrl", "warn"),
];
