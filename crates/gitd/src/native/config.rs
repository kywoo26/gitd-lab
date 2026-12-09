//! Whether the configuration is one under which the in-process answers are
//! git's answers.
//!
//! git parses configuration as it reads it and dies on a value it rejects,
//! even one a later file overrides. So every value in every file, included
//! ones too, is checked, not just the effective ones. The check is a list of
//! what is known to be safe, not of what is known to be unsafe:
//!
//! - Sections that `rev-parse` and `log` parse (git's default config, the
//!   log, diff and grep callbacks, repository settings, the commit-graph and
//!   repository format; git 2.56 `environment.c`, `builtin/log.c`, `diff.c`,
//!   `grep.c`, `repo-settings.c`, `setup.c`) are `Strict`: each key must be
//!   listed and its value pass the same check git makes, or a stricter one.
//! - Sections another command owns, from which these paths read a key or
//!   two, are `Partial`: those keys are checked, the rest pass.
//! - Every other section passes. git does not parse it on these paths.
//!
//! The checks may refuse what git accepts (a fallback), never the reverse.

/// How a section is checked.
enum Section {
    Strict(&'static [(&'static str, Value)]),
    /// Strict, with every key taking the same kind of value.
    Every(Value),
    Partial(&'static [(&'static str, Value)]),
    /// Always a fallback.
    Refused,
}

/// What a value must look like. gix reads a key without `=`, which git
/// takes as true and as missing for anything but a boolean, as an empty
/// value; so an empty value counts as missing.
#[derive(Clone, Copy)]
enum Value {
    /// Anything: git does not parse it on these paths.
    Any,
    Bool,
    /// A boolean or one of these words (case-insensitive).
    BoolOr(&'static [&'static str]),
    /// One of these words (case-insensitive).
    OneOf(&'static [&'static str]),
    /// A decimal number in this range, with an optional k, m or g.
    Int(i64, i64),
    /// Text that has to be there.
    Text,
    /// A path that has to be there and need not be expanded from `~user`.
    Path,
    /// `never`, `always`, `auto` or a boolean.
    ColorBool,
    /// A color as `color.diff.<slot>` takes it.
    Color,
    /// `core.abbrev`: `auto`, a boolean word, or 4 to 40.
    Abbrev,
}

use Value::{Abbrev, Any, Bool, BoolOr, Color, ColorBool, Int, OneOf, Path, Text};

const INT: Value = Int(i32::MIN as i64, i32::MAX as i64);
const COUNT: Value = Int(0, i32::MAX as i64);
const SIZE: Value = Int(0, i64::MAX);

const CORE: &[(&str, Value)] = &[
    ("repositoryformatversion", Int(0, 1)),
    ("filemode", Bool),
    ("bare", Bool),
    ("logallrefupdates", BoolOr(&["always"])),
    ("ignorecase", Bool),
    ("precomposeunicode", Bool),
    ("symlinks", Bool),
    ("autocrlf", BoolOr(&["input"])),
    ("safecrlf", BoolOr(&["warn"])),
    ("eol", OneOf(&["lf", "crlf", "native"])),
    ("quotepath", Bool),
    ("trustctime", Bool),
    ("checkstat", OneOf(&["default", "minimal"])),
    ("ignorestat", Bool),
    ("abbrev", Abbrev),
    ("compression", Int(-1, 9)),
    ("loosecompression", Int(-1, 9)),
    ("editor", Text),
    ("pager", Text),
    ("askpass", Text),
    ("excludesfile", Path),
    ("attributesfile", Path),
    ("worktree", Text),
    ("warnambiguousrefs", Bool),
    ("commitgraph", Bool),
    ("multipackindex", Bool),
    ("usereplacerefs", Bool),
    ("untrackedcache", BoolOr(&["keep"])),
    ("splitindex", Bool),
    ("preloadindex", Bool),
    ("sparsecheckout", Bool),
    ("sparsecheckoutcone", Bool),
    ("protecthfs", Bool),
    ("protectntfs", Bool),
    ("fsyncobjectfiles", Bool),
    ("maxtreedepth", COUNT),
    ("packedgitlimit", SIZE),
    ("packedgitwindowsize", SIZE),
    ("deltabasecachelimit", SIZE),
    ("bigfilethreshold", SIZE),
    ("packedrefstimeout", INT),
    ("filesreflocktimeout", INT),
    // Read by commands that use the index, hooks or the network.
    ("fsmonitor", Any),
    ("hookspath", Any),
    ("sshcommand", Any),
    ("gitproxy", Any),
    // Git for Windows.
    ("fscache", Bool),
    ("longpaths", Bool),
    ("hidedotfiles", BoolOr(&["dotgitonly"])),
    ("restrictinheritedhandles", BoolOr(&["auto"])),
    ("unsetenvvars", Text),
];

const IDENT: &[(&str, Value)] = &[("name", Text), ("email", Text)];
const USER: &[(&str, Value)] = &[
    ("name", Text),
    ("email", Text),
    ("useconfigonly", Bool),
    // Read by signing commands only.
    ("signingkey", Any),
];

const LOG: &[(&str, Value)] = &[
    ("abbrevcommit", Bool),
    ("date", Text),
    ("decorate", Any),
    (
        "diffmerges",
        OneOf(&[
            "off",
            "none",
            "on",
            "m",
            "first-parent",
            "1",
            "separate",
            "c",
            "combined",
            "cc",
            "dense-combined",
            "r",
            "remerge",
        ]),
    ),
    ("showroot", Bool),
    ("follow", Bool),
    ("mailmap", Bool),
    ("showsignature", Bool),
    ("excludedecoration", Text),
    ("initialdecorationset", Text),
    // Read with --graph only.
    ("graphcolors", Any),
];

const DIFF: &[(&str, Value)] = &[
    ("color", ColorBool),
    (
        "colormoved",
        BoolOr(&[
            "no",
            "default",
            "plain",
            "blocks",
            "zebra",
            "dimmed-zebra",
            "dimmed_zebra",
        ]),
    ),
    ("context", COUNT),
    ("interhunkcontext", COUNT),
    ("renames", BoolOr(&["copy", "copies"])),
    ("autorefreshindex", Bool),
    ("mnemonicprefix", Bool),
    ("noprefix", Bool),
    ("relative", Bool),
    ("trustexitcode", Bool),
    ("suppressblankempty", Bool),
    ("indentheuristic", Bool),
    ("srcprefix", Text),
    ("dstprefix", Text),
    ("external", Text),
    ("wordregex", Text),
    ("orderfile", Path),
    ("statnamewidth", INT),
    ("statgraphwidth", INT),
    ("renamelimit", INT),
    (
        "ignoresubmodules",
        OneOf(&["none", "untracked", "dirty", "all"]),
    ),
    ("submodule", OneOf(&["short", "log", "diff"])),
    (
        "algorithm",
        OneOf(&["myers", "default", "minimal", "patience", "histogram"]),
    ),
    // Read by difftool only.
    ("tool", Any),
    ("guitool", Any),
];

/// `[diff "<driver>"]`, read by `userdiff.c`.
const DIFF_DRIVER: &[(&str, Value)] = &[
    ("command", Text),
    ("textconv", Text),
    ("funcname", Text),
    ("xfuncname", Text),
    ("wordregex", Text),
    ("binary", Bool),
    ("cachetextconv", Bool),
    (
        "algorithm",
        OneOf(&["myers", "default", "minimal", "patience", "histogram"]),
    ),
];

/// `[color]`: what `rev-parse` and `log` parse, and what only other
/// commands read.
const COLOR: &[(&str, Value)] = &[
    ("ui", ColorBool),
    ("diff", ColorBool),
    ("grep", ColorBool),
    ("advice", ColorBool),
    ("pager", Bool),
    ("branch", Any),
    ("status", Any),
    ("interactive", Any),
    ("showbranch", Any),
    ("remote", Any),
    ("transport", Any),
    ("push", Any),
    ("decorate", Any),
    ("blame", Any),
];

const GREP: &[(&str, Value)] = &[
    ("extendedregexp", Bool),
    ("linenumber", Bool),
    ("column", Bool),
    ("fullname", Bool),
    ("fallbacktonoregex", Bool),
    (
        "patterntype",
        OneOf(&["basic", "extended", "fixed", "perl", "default"]),
    ),
    // Read by `git grep` only.
    ("threads", Any),
];

const FORMAT: &[(&str, Value)] = &[
    ("pretty", Text),
    ("subjectprefix", Text),
    ("filenamemaxlength", INT),
    ("encodeemailheaders", Bool),
    // Read by format-patch only.
    ("signoff", Any),
    ("thread", Any),
    ("numbered", Any),
    ("coverletter", Any),
    ("outputdirectory", Any),
    ("suffix", Any),
    ("to", Any),
    ("cc", Any),
    ("headers", Any),
    ("signature", Any),
    ("attach", Any),
    ("from", Any),
];

const NOTES: &[(&str, Value)] = &[
    ("displayref", Text),
    ("rewriteref", Text),
    ("rewritemode", Text),
    ("mergestrategy", Text),
];

const EXTENSIONS: &[(&str, Value)] = &[
    ("objectformat", OneOf(&["sha1"])),
    ("refstorage", OneOf(&["files"])),
    ("worktreeconfig", Bool),
    ("preciousobjects", Bool),
    ("noop", Any),
];

/// The section rules. Names are lower case; a subsection, where it
/// matters, is matched after the name (`diff.<driver>`).
fn section(name: &str, subsection: Option<&str>) -> Option<Section> {
    use Section::{Every, Partial, Refused, Strict};
    Some(match (name, subsection) {
        ("core", None) => Strict(CORE),
        ("user", None) => Strict(USER),
        ("author" | "committer", None) => Strict(IDENT),
        ("i18n", None) => Strict(&[("commitencoding", Text), ("logoutputencoding", Text)]),
        // Every key is a boolean to git (`advice.c`).
        ("advice", None) => Every(Bool),
        ("log", None) => Strict(LOG),
        ("diff", None) => Strict(DIFF),
        ("diff", Some("color")) | ("color", Some("diff" | "decorate" | "grep" | "advice")) => {
            Every(Color)
        }
        ("diff", Some(_)) => Strict(DIFF_DRIVER),
        ("color", None) => Strict(COLOR),
        // Slots of other commands' colors.
        ("color", Some(_)) => Partial(&[]),
        ("grep", None) => Strict(GREP),
        ("format", None) => Strict(FORMAT),
        // `pretty.<name>` aliases: text, read only for a format without `%`.
        ("pretty", None) => Every(Text),
        ("notes", _) => Strict(NOTES),
        ("mailmap", None) => Strict(&[("file", Path), ("blob", Text)]),
        ("extensions", None) => Strict(EXTENSIONS),
        ("commitgraph", None) => Strict(&[
            ("generationversion", Int(1, 2)),
            ("readchangedpaths", Bool),
            ("changedpathsversion", Int(-1, 2)),
            ("maxnewfilters", INT),
        ]),
        ("feature", None) => Strict(&[("manyfiles", Bool), ("experimental", Bool)]),
        ("include", None) => Strict(&[("path", Path)]),
        // gix and git disagree on `hasconfig:`; the others are the same.
        ("includeif", Some(condition))
            if ["gitdir:", "gitdir/i:", "onbranch:"]
                .iter()
                .any(|prefix| condition.starts_with(prefix)) =>
        {
            Strict(&[("path", Path)])
        }
        // `hasconfig:` conditions; and trace2, which can make git write to
        // stdout or stderr.
        ("includeif" | "trace2", _) => Refused,
        ("branch", None) => Partial(&[
            ("autosetupmerge", BoolOr(&["always", "inherit", "simple"])),
            (
                "autosetuprebase",
                OneOf(&["never", "local", "remote", "always"]),
            ),
        ]),
        ("push", None) => Partial(&[(
            "default",
            OneOf(&[
                "nothing", "matching", "simple", "upstream", "tracking", "current",
            ]),
        )]),
        ("attr", None) => Partial(&[("tree", Text)]),
        ("sparse", None) => Partial(&[("expectfilesoutsideofpatterns", Bool)]),
        ("pager", None) => Partial(&[("color", Bool)]),
        ("pack", None) => Partial(&[
            ("packsizelimit", SIZE),
            ("compression", Int(-1, 9)),
            ("usesparse", Bool),
            ("usepathwalk", Bool),
            ("readreverseindex", Bool),
            ("usebitmapboundarytraversal", Bool),
        ]),
        ("gc", None) => Partial(&[("writecommitgraph", Bool)]),
        ("fetch", None) => Partial(&[
            ("writecommitgraph", Bool),
            (
                "negotiationalgorithm",
                OneOf(&["consecutive", "skipping", "noop", "default"]),
            ),
        ]),
        ("index", None) => Partial(&[("sparse", Bool), ("skiphash", Bool), ("version", Int(2, 4))]),
        ("safe", None) => Partial(&[("barerepository", OneOf(&["all", "explicit"]))]),
        _ => return None,
    })
}

/// Whether every value in `config` passes.
pub(super) fn supported(config: &gix::config::File) -> bool {
    config.sections().all(|section| {
        let header = section.header();
        let name = header.name().to_string().to_ascii_lowercase();
        let subsection = header.subsection_name().map(ToString::to_string);
        let Some(rules) = self::section(&name, subsection.as_deref()) else {
            return true;
        };
        let body = section.body();
        let mut keys: Vec<String> = body
            .value_names()
            .map(|key| key.to_ascii_lowercase())
            .collect();
        keys.sort_unstable();
        keys.dedup();
        keys.iter().all(|key| {
            let values = body.values(key);
            values
                .iter()
                .all(|value| allowed(&rules, key, &value.to_string()))
        })
    })
}

fn allowed(rules: &Section, key: &str, value: &str) -> bool {
    let listed = |keys: &[(&str, Value)]| {
        let rule = keys.iter().find(|(known, _)| *known == key);
        rule.map(|&(_, rule)| rule)
    };
    let rule = match rules {
        Section::Refused => return false,
        Section::Strict(keys) => listed(keys),
        Section::Every(rule) => Some(*rule),
        Section::Partial(keys) => Some(listed(keys).unwrap_or(Any)),
    };
    rule.is_some_and(|rule| valid(rule, value))
}

fn valid(rule: Value, value: &str) -> bool {
    if value.is_empty() {
        return matches!(rule, Any | Bool | BoolOr(_) | ColorBool);
    }
    let word = |words: &[&str]| words.iter().any(|word| word.eq_ignore_ascii_case(value));
    match rule {
        Any | Text => true,
        Bool => boolean(value),
        BoolOr(words) => boolean(value) || word(words),
        OneOf(words) => word(words),
        Int(min, max) => integer(value).is_some_and(|number| (min..=max).contains(&number)),
        Path => !value.starts_with('~') || value.starts_with("~/"),
        ColorBool => boolean(value) || word(&["never", "always", "auto"]),
        Color => color(value),
        Abbrev => {
            word(&["auto"])
                || ["false", "no", "off"]
                    .iter()
                    .any(|w| w.eq_ignore_ascii_case(value))
                || integer(value).is_some_and(|length| (4..=40).contains(&length))
        }
    }
}

/// git's boolean words, an empty value, or a plain number.
fn boolean(value: &str) -> bool {
    let words = ["true", "yes", "on", "false", "no", "off"];
    value.is_empty() || words.iter().any(|word| word.eq_ignore_ascii_case(value)) || {
        let digits = value.strip_prefix('-').unwrap_or(value);
        !digits.is_empty() && digits.len() < 10 && digits.bytes().all(|b| b.is_ascii_digit())
    }
}

/// A decimal number with an optional unit, as `git_parse_signed` reads it.
fn integer(value: &str) -> Option<i64> {
    let (digits, unit) = match value.as_bytes().last()?.to_ascii_lowercase() {
        b'k' => (&value[..value.len() - 1], 1 << 10),
        b'm' => (&value[..value.len() - 1], 1 << 20),
        b'g' => (&value[..value.len() - 1], 1 << 30),
        _ => (value, 1),
    };
    let unsigned = digits.strip_prefix('-').unwrap_or(digits);
    if unsigned.is_empty() || !unsigned.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()?.checked_mul(unit)
}

/// A color git's `color_parse` accepts: at most two colors and any number
/// of attributes, separated by spaces.
fn color(value: &str) -> bool {
    const COLORS: [&str; 10] = [
        "normal", "default", "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    const ATTRIBUTES: [&str; 8] = [
        "bold", "dim", "italic", "ul", "blink", "reverse", "strike", "reset",
    ];
    let mut colors = 0;
    for word in value.split_ascii_whitespace() {
        let word = word.to_ascii_lowercase();
        let attribute = word.strip_prefix("no-").or_else(|| word.strip_prefix("no"));
        if ATTRIBUTES.contains(&word.as_str()) || attribute.is_some_and(|a| ATTRIBUTES.contains(&a))
        {
            continue;
        }
        let plain = word.strip_prefix("bright").unwrap_or(&word);
        let hex = word.strip_prefix('#').is_some_and(|hex| {
            (hex.len() == 6 || hex.len() == 3) && hex.bytes().all(|b| b.is_ascii_hexdigit())
        });
        let numbered = word.parse::<u8>().is_ok();
        if !(COLORS.contains(&plain) || hex || numbered) {
            return false;
        }
        colors += 1;
    }
    colors <= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(text: &str) -> bool {
        let config = gix::config::File::try_from(text).unwrap();
        supported(&config)
    }

    #[test]
    fn common_configuration_passes() {
        let common = "\
            [core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\
            \tlogallrefupdates = true\n\tautocrlf = input\n\tfscache = true\n\tlongpaths\n\
            \teditor = code --wait\n\tabbrev = 12\n\
            [user]\n\tname = A U Thor\n\temail = a@example.com\n\
            [init]\n\tdefaultBranch = main\n\
            [pull]\n\trebase = true\n\
            [credential]\n\thelper = manager\n\
            [remote \"origin\"]\n\turl = https://example.com/x.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n\
            [branch \"main\"]\n\tremote = origin\n\tmerge = refs/heads/main\n\
            [alias]\n\tco = checkout\n\
            [color]\n\tui = auto\n\
            [color \"diff\"]\n\tmeta = yellow bold\n\told = red reverse\n\
            [diff]\n\talgorithm = histogram\n\tcolorMoved = zebra\n\
            [diff \"lfs\"]\n\ttextconv = cat\n\
            [log]\n\tdate = iso\n\
            [filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n\trequired = true\n\
            [push]\n\tdefault = simple\n\tautoSetupRemote = true\n\
            [includeIf \"gitdir:~/work/\"]\n\tpath = ~/work.gitconfig\n";
        assert!(check(common));
    }

    #[test]
    fn what_git_rejects_or_we_do_not_know_falls_back() {
        for text in [
            "[core]\n\tabbrev = bogus\n",
            "[core]\n\tabbrev = 3\n",
            "[core]\n\twarnAmbiguousRefs = bogus\n",
            "[core]\n\tcommitGraph = bogus\n",
            "[core]\n\teditor\n",
            "[core]\n\tsomethingNew = 1\n",
            "[extensions]\n\tworktreeConfig = bogus\n",
            "[extensions]\n\tpartialClone = origin\n",
            "[log]\n\tdiffMerges = bogus\n",
            "[log]\n\tmailmap = bogus\n",
            "[log]\n\tshowRoot = bogus\n",
            "[diff]\n\talgorithm = bogus\n",
            "[color]\n\tui = bogus\n",
            "[color \"diff\"]\n\tmeta = yellow bold green blue\n",
            "[color \"diff\"]\n\tmeta = chartreuse\n",
            "[push]\n\tdefault = bogus\n",
            "[user]\n\tname\n",
            "[trace2]\n\teventTarget = 2\n",
            "[includeIf \"hasconfig:remote.*.url:x\"]\n\tpath = y\n",
            "[include]\n\tpath = ~nobody/x\n",
            // An overridden value is still parsed.
            "[core]\n\tabbrev = bogus\n\tabbrev = 12\n",
            "[core]\n\tabbrev = bogus\n[core]\n\tabbrev = 12\n",
        ] {
            assert!(!check(text), "{text}");
        }
    }

    #[test]
    fn values_are_read_as_git_reads_them() {
        let bools = [
            ("", true),
            ("TRUE", true),
            ("off", true),
            ("2", true),
            ("-1", true),
            ("maybe", false),
        ];
        for (value, ok) in bools {
            assert_eq!(valid(Bool, value), ok, "{value}");
        }
        assert!(!valid(Text, ""));
        assert_eq!(integer("16k"), Some(16 << 10));
        assert_eq!(integer("-3"), Some(-3));
        assert_eq!(integer("1x"), None);
        assert_eq!(integer("k"), None);
        assert!(valid(Abbrev, "auto") && valid(Abbrev, "no") && valid(Abbrev, "40"));
        assert!(!valid(Abbrev, "41") && !valid(Abbrev, "yes") && !valid(Abbrev, ""));
        for (text, ok) in [
            ("red", true),
            ("brightred bold ul", true),
            ("#ff0000 #0f0 nobold no-italic", true),
            ("196 normal", true),
            ("red green blue", false),
            ("bogus", false),
        ] {
            assert_eq!(color(text), ok, "{text}");
        }
    }
}
