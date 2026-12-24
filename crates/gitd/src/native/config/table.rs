//! The rules: which sections and keys are checked, and how.
//!
//! The sections `rev-parse` and `log` parse are listed key by key (git
//! 2.56 `environment.c`, `builtin/log.c`, `diff.c`, `grep.c`, `color.c`,
//! `advice.c`, `repo-settings.c`, `setup.c`, `config.c`). Where these paths
//! read a key or two of another command's section, those keys are listed
//! and the rest pass. Sections not listed pass.
//!
//! `status` also parses `status.*`, `column.*` and the status colors
//! (`builtin/commit.c`, `git_status_config`). Those are rules of its own
//! (`STATUS_RULES`), so that a value only `status` rejects costs no other
//! command its answer.

use gitd_proto::form::{Atom, Form};

use super::Value::{self, Abbrev, Bool, BoolOr, Color, ColorBool, Date, Int, OneOf, Path, Text};
use super::{Check, Names, Rule};

// Git 2.44 bounds signed parsing by the magnitude of INT_MAX.
#[expect(
    clippy::as_conversions,
    reason = "Lossless widening in a const where From is unavailable"
)]
const INT_MAX: i64 = i32::MAX as i64;
const INT: Value = Int(-INT_MAX, INT_MAX);
const COUNT: Value = Int(0, INT_MAX);
/// `unsigned long`, which is 32 bits on Windows.
#[expect(
    clippy::as_conversions,
    reason = "Lossless widening in a const where From is unavailable"
)]
const SIZE: Value = Int(0, u32::MAX as i64);

/// git reads this on macOS alone. gix composes the names of files and refs
/// wherever it is true.
const PRECOMPOSE: Value = if cfg!(target_os = "macos") {
    Bool
} else {
    OneOf(&["false", "no", "off", "0"])
};

const CORE: &[(&str, Value)] = &[
    ("repositoryformatversion", Int(0, 1)),
    ("filemode", Bool),
    ("bare", Bool),
    ("logallrefupdates", BoolOr(&["always"])),
    ("ignorecase", Bool),
    ("precomposeunicode", PRECOMPOSE),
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
    ("maxtreedepth", COUNT),
    ("packedgitlimit", SIZE),
    ("packedgitwindowsize", SIZE),
    ("deltabasecachelimit", SIZE),
    ("bigfilethreshold", SIZE),
    ("packedrefstimeout", INT),
    ("filesreflocktimeout", INT),
    // Read by every command, if only to check there is a value.
    ("fsmonitor", Text),
    ("hookspath", Text),
    ("sshcommand", Text),
    ("gitproxy", Text),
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
    ("signingkey", Text),
];

const LOG: &[(&str, Value)] = &[
    ("abbrevcommit", Bool),
    ("date", Date),
    ("decorate", Text),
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
    ("graphcolors", Text),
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
    ("tool", Text),
    ("guitool", Text),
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

/// `[color]`. Only `status` parses `color.status`; to the rest it is text.
macro_rules! color {
    ($status:expr) => {
        &[
            ("ui", ColorBool),
            ("diff", ColorBool),
            ("grep", ColorBool),
            ("advice", ColorBool),
            ("pager", Bool),
            ("branch", Text),
            ("status", $status),
            ("interactive", Text),
            ("showbranch", Text),
            ("remote", Text),
            ("transport", Text),
            ("push", Text),
            ("decorate", Text),
            ("blame", Text),
        ]
    };
}
const COLOR: &[(&str, Value)] = color!(Text);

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
    ("threads", Text),
];

const FORMAT: &[(&str, Value)] = &[
    // Checked by `log` even when `--format` overrides it.
    (
        "pretty",
        OneOf(&[
            "oneline",
            "short",
            "medium",
            "full",
            "fuller",
            "reference",
            "email",
            "raw",
            "mboxrd",
        ]),
    ),
    ("subjectprefix", Text),
    ("filenamemaxlength", INT),
    ("encodeemailheaders", Bool),
    ("signoff", Text),
    ("thread", Text),
    ("numbered", Text),
    ("coverletter", Text),
    ("outputdirectory", Text),
    ("suffix", Text),
    ("to", Text),
    ("cc", Text),
    ("headers", Text),
    ("signature", Text),
    ("attach", Text),
    ("from", Text),
];

/// What `status` does with a value of these is in `native::status`.
const STATUS: &[(&str, Value)] = &[
    ("showuntrackedfiles", OneOf(&["no", "normal", "all"])),
    ("showstash", Bool),
    ("relativepaths", Bool),
    ("renames", BoolOr(&["copy", "copies"])),
    ("renamelimit", INT),
    ("branch", Bool),
    ("short", Bool),
    ("aheadbehind", Bool),
    ("displaycommentprefix", Bool),
    ("submodulesummary", Bool),
    ("color", ColorBool),
];

/// The slots `parse_status_slot` knows; git skips any other.
const STATUS_COLORS: &[(&str, Value)] = &[
    ("header", Color),
    ("branch", Color),
    ("added", Color),
    ("updated", Color),
    ("changed", Color),
    ("untracked", Color),
    ("nobranch", Color),
    ("unmerged", Color),
    ("localbranch", Color),
    ("remotebranch", Color),
];

/// One layout word; git also takes several.
const COLUMN: Value = OneOf(&[
    "always", "never", "auto", "column", "row", "plain", "dense", "nodense",
]);

const NOTES: &[(&str, Value)] = &[
    ("displayref", Text),
    ("rewriteref", Text),
    ("rewritemode", Text),
    ("mergestrategy", Text),
];

const EXTENSIONS: &[(&str, Value)] = &[
    ("objectformat", OneOf(&["sha1"])),
    ("worktreeconfig", Bool),
    ("preciousobjects", Bool),
    ("noop", Text),
];

/// The first rule whose section and subsection match applies.
pub(super) const RULES: &[Rule] = &[
    rule("core", Names::None, Check::Strict(CORE)),
    rule("user", Names::None, Check::Strict(USER)),
    rule("author", Names::None, Check::Strict(IDENT)),
    rule("committer", Names::None, Check::Strict(IDENT)),
    rule(
        "i18n",
        Names::None,
        Check::Strict(&[("commitencoding", Text), ("logoutputencoding", Text)]),
    ),
    // Every key is a boolean to git (`advice.c`).
    rule("advice", Names::None, Check::Every(Bool, "detachedhead")),
    // Every `log.*` key `git log` reads without `--graph` is listed
    // (`builtin/log.c`, 2.44 and later); git passes over the rest.
    rule("log", Names::None, Check::Partial(LOG)),
    rule("diff", Names::None, Check::Strict(DIFF)),
    rule(
        "diff",
        Names::These(&["color"]),
        Check::Every(Color, "meta"),
    ),
    rule(
        "color",
        Names::These(&["diff"]),
        Check::Every(Color, "meta"),
    ),
    rule(
        "color",
        Names::These(&["decorate"]),
        Check::Every(Color, "branch"),
    ),
    rule(
        "color",
        Names::These(&["grep"]),
        Check::Every(Color, "match"),
    ),
    rule(
        "color",
        Names::These(&["advice"]),
        Check::Every(Color, "hint"),
    ),
    // `[diff "<driver>"]`, read by `userdiff.c`.
    rule("diff", Names::Any, Check::Strict(DIFF_DRIVER)),
    rule("color", Names::None, Check::Strict(COLOR)),
    // Slots of other commands' colors.
    rule("color", Names::Any, Check::Partial(&[])),
    rule("grep", Names::None, Check::Strict(GREP)),
    rule("format", Names::None, Check::Strict(FORMAT)),
    // `pretty.<name>` aliases.
    rule("pretty", Names::None, Check::Every(Text, "x")),
    rule("notes", Names::Any, Check::Strict(NOTES)),
    // Git 2.44 reads mailmap in git_default_config, including for rev-parse:
    // `file` and `blob`, and nothing else.
    rule(
        "mailmap",
        Names::None,
        Check::Partial(&[("file", Path), ("blob", Text)]),
    ),
    rule("extensions", Names::None, Check::Strict(EXTENSIONS)),
    rule(
        "commitgraph",
        Names::None,
        Check::Strict(&[
            ("generationversion", Int(1, 2)),
            ("readchangedpaths", Bool),
            ("changedpathsversion", Int(-1, 2)),
            ("maxnewfilters", INT),
        ]),
    ),
    rule(
        "feature",
        Names::None,
        Check::Strict(&[("manyfiles", Bool), ("experimental", Bool)]),
    ),
    rule("include", Names::None, Check::Strict(&[("path", Path)])),
    // gix and git disagree on `hasconfig:`; `include_condition` has the others.
    rule(
        "includeif",
        Names::Prefixed(&["gitdir:", "gitdir/i:", "onbranch:"]),
        Check::Strict(&[("path", Path)]),
    ),
    rule("includeif", Names::Any, Check::Refused),
    // trace2 can make git write to stdout or stderr.
    rule("trace2", Names::Any, Check::Refused),
    rule(
        "branch",
        Names::None,
        Check::Partial(&[
            ("autosetupmerge", BoolOr(&["always", "inherit", "simple"])),
            (
                "autosetuprebase",
                OneOf(&["never", "local", "remote", "always"]),
            ),
        ]),
    ),
    rule(
        "push",
        Names::None,
        Check::Partial(&[(
            "default",
            OneOf(&[
                "nothing", "matching", "simple", "upstream", "tracking", "current",
            ]),
        )]),
    ),
    rule("attr", Names::None, Check::Partial(&[("tree", Text)])),
    rule(
        "sparse",
        Names::None,
        Check::Partial(&[("expectfilesoutsideofpatterns", Bool)]),
    ),
    rule("pager", Names::None, Check::Partial(&[("color", Bool)])),
    rule(
        "pack",
        Names::None,
        Check::Partial(&[
            ("packsizelimit", SIZE),
            ("compression", Int(-1, 9)),
            ("usesparse", Bool),
            ("usepathwalk", Bool),
            ("readreverseindex", Bool),
            ("usebitmapboundarytraversal", Bool),
        ]),
    ),
    rule(
        "gc",
        Names::None,
        Check::Partial(&[("writecommitgraph", Bool)]),
    ),
    rule(
        "fetch",
        Names::None,
        Check::Partial(&[
            ("writecommitgraph", Bool),
            (
                "negotiationalgorithm",
                OneOf(&["consecutive", "skipping", "noop", "default"]),
            ),
        ]),
    ),
    rule(
        "index",
        Names::None,
        Check::Partial(&[
            ("sparse", Bool),
            ("skiphash", Bool),
            ("version", Int(2, 4)),
            // Read by every command, with the others.
            ("maxpathlen", COUNT),
        ]),
    ),
    rule(
        "safe",
        Names::None,
        Check::Partial(&[("barerepository", OneOf(&["all", "explicit"]))]),
    ),
];

/// What `git config --get` parses besides the key it is asked for: the
/// repository format setup reads (`setup.c check_repo_format`),
/// `core.precomposeUnicode` (read by setup for the path prefix in a build
/// with `PRECOMPOSE_UNICODE`, as on macOS), the files it reads (`include`,
/// `includeIf`), and trace2, which writes output. Platform keys are read by
/// `git_default_config`, which `config --get` does not call
/// (`mingw_core_config` included); Windows CI checks the listed ones.
const CONFIG_GET_RULES: &[Rule] = &[
    rule(
        "core",
        Names::None,
        Check::Partial(&[
            ("repositoryformatversion", Int(0, 1)),
            ("bare", Bool),
            ("worktree", Text),
            ("precomposeunicode", Bool),
        ]),
    ),
    rule("extensions", Names::None, Check::Strict(EXTENSIONS)),
    rule("include", Names::None, Check::Strict(&[("path", Path)])),
    rule(
        "includeif",
        Names::Prefixed(&["gitdir:", "gitdir/i:", "onbranch:"]),
        Check::Strict(&[("path", Path)]),
    ),
    rule("includeif", Names::Any, Check::Refused),
    rule("trace2", Names::Any, Check::Refused),
];

const SUBMODULE_RULES: &[Rule] = &[
    rule(
        "submodule",
        Names::None,
        Check::Partial(&[("active", Text)]),
    ),
    rule(
        "submodule",
        Names::Any,
        Check::Partial(&[
            ("active", Bool),
            ("url", Text),
            ("ignore", OneOf(&["none", "untracked", "dirty", "all"])),
        ]),
    ),
];

// remote.c validates recognized values when expanding upstream atoms. Other
// remote metadata is ignored. Push mappings are parsed for validity, even
// though they are never used to resolve the fetch upstream.
/// What `cat-file` and `ls-files` read of the diff drivers: `userdiff.c`
/// parses every `[diff "<driver>"]` key as the configuration is read.
const DRIVER_RULES: &[Rule] = &[rule("diff", Names::Named, Check::Strict(DIFF_DRIVER))];
/// `[index]` for the forms that read the index (`submodule status`,
/// `ls-files`): `index.threads` too.
const INDEX_RULES: &[Rule] = &[rule(
    "index",
    Names::None,
    Check::Partial(&[
        ("sparse", Bool),
        ("skiphash", Bool),
        ("version", Int(2, 4)),
        ("maxpathlen", COUNT),
        ("threads", Value::BoolOrInt(0, INT_MAX)),
    ]),
)];
const UPSTREAM_RULES: &[Rule] = &[
    rule(
        "branch",
        Names::Any,
        Check::Partial(&[("remote", Text), ("merge", Text), ("pushremote", Text)]),
    ),
    rule(
        "remote",
        Names::Any,
        Check::Partial(&[
            ("pushdefault", Text),
            ("url", Text),
            ("pushurl", Text),
            ("push", Text),
            ("fetch", Text),
            ("mirror", Bool),
            ("skipdefaultupdate", Bool),
            ("skipfetchall", Bool),
            ("prune", Bool),
            ("prunetags", Bool),
            ("tagopt", Text),
            ("proxy", Text),
            ("proxyauthmethod", Text),
            ("vcs", Text),
            ("receivepack", Text),
            ("uploadpack", Text),
            ("serveroption", Text),
            ("negotiationrestrict", Text),
            ("negotiationinclude", Text),
            (
                "followremotehead",
                OneOf(&["never", "create", "warn", "always"]),
            ),
        ]),
    ),
    rule(
        "url",
        Names::Any,
        Check::Partial(&[("insteadof", Text), ("pushinsteadof", Text)]),
    ),
    rule(
        "transfer",
        Names::None,
        Check::Partial(&[("credentialsinurl", OneOf(&["allow", "warn", "die"]))]),
    ),
];

/// What `status` parses besides the common rules. These come first, so
/// its `[color]` is the one checked.
const STATUS_RULES: &[Rule] = &[
    rule("color", Names::None, Check::Strict(color!(ColorBool))),
    rule(
        "color",
        Names::These(&["status"]),
        Check::Partial(STATUS_COLORS),
    ),
    rule(
        "status",
        Names::These(&["color"]),
        Check::Partial(STATUS_COLORS),
    ),
    rule("status", Names::None, Check::Partial(STATUS)),
    rule(
        "column",
        Names::None,
        Check::Partial(&[("ui", COLUMN), ("status", COLUMN)]),
    ),
];

/// Settings of gix alone, which git passes over: another base for replace
/// refs, another index, a namespace. In no file for any form.
const GIX_RULES: &[Rule] = &[rule("gitoxide", Names::Any, Check::Refused)];

/// What a leading `-c` must not say besides, for any form: where git does not
/// treat it as the last line of a file. git reads the format and the place of
/// a repository from its own files alone (`setup.c`, `check_repo_format`),
/// gix from `-c` too. git reads the file a `-c include.path` names, gix does
/// not. And `safe.*` says whether to trust the repository at all.
pub(super) const COMMAND_LINE_RULES: &[Rule] = &[
    rule(
        "core",
        Names::None,
        Check::Partial(&[
            ("repositoryformatversion", OneOf(&[])),
            ("bare", OneOf(&[])),
            ("worktree", OneOf(&[])),
        ]),
    ),
    rule("extensions", Names::Any, Check::Refused),
    rule("include", Names::Any, Check::Refused),
    rule("includeif", Names::Any, Check::Refused),
    rule(
        "safe",
        Names::None,
        Check::Strict(&[("barerepository", OneOf(&["all", "explicit"]))]),
    ),
    rule("safe", Names::Named, Check::Refused),
];

/// Keys that `-c <key>=` sets to nothing: no monitor, no tree, no file. In a
/// file gix does not tell that from the key without `=`, which is true to git
/// or an error.
pub(super) const EMPTY_IS_NONE: [(&str, &str); 3] = [
    ("core", "fsmonitor"),
    ("core", "attributesfile"),
    ("attr", "tree"),
];

// Keep a rule common if a startup configuration reader in any supported
// Git version reads it for all commands.
pub(super) fn rules(form: &Form) -> impl Iterator<Item = &'static Rule> {
    // `config --get` parses no value it is not asked for: only what git
    // reads to start up, and which files it reads.
    let config_get = matches!(form, Form::ConfigGet(_));
    // Log templates and `show`, which reads the same configuration, share the
    // log rules. Submodule status keeps the checks it had before the rules
    // were scoped by form.
    let log = matches!(form, Form::Log(_) | Form::SubmoduleStatus | Form::Show(_));
    // `cat-file` reads the diff drivers' keys as the configuration is read.
    let drivers = matches!(form, Form::CatFile(_));
    // `status` reads the index, the submodules and, for its branch lines,
    // the remotes; its diff settings are those of `diff`.
    // `diff` reads the first two as well.
    let status = matches!(form, Form::Status(_));
    let diff = matches!(form, Form::DiffNameStatus | Form::DiffNames(_));
    let submodule = status || diff || matches!(form, Form::SubmoduleStatus);
    // The forms that read the index with threads check `[index]`.
    let index = submodule || matches!(form, Form::LsFilesStage(_) | Form::LsFilesOthers(_));
    let upstream = matches!(form, Form::Status(status) if status.branch)
        || matches!(form, Form::ForEachRef(refs) if refs.atoms.iter().copied().any(Atom::is_upstream));
    (GIX_RULES.iter())
        .chain(CONFIG_GET_RULES.iter().filter(move |_| config_get))
        .chain(STATUS_RULES.iter().filter(move |_| status))
        .chain(SUBMODULE_RULES.iter().filter(move |_| submodule))
        .chain(INDEX_RULES.iter().filter(move |_| index))
        .chain(RULES.iter().filter(move |rule| {
            !config_get
                && match rule.section {
                    "diff" => log || status || diff,
                    "log" | "grep" | "format" | "pretty" | "notes" => log,
                    _ => true,
                }
        }))
        .chain(DRIVER_RULES.iter().filter(move |_| drivers))
        .chain(UPSTREAM_RULES.iter().filter(move |_| upstream))
}

const fn rule(section: &'static str, names: Names, check: Check) -> Rule {
    Rule {
        section,
        names,
        check,
    }
}
