//! Leading `-c` settings are the last file git reads, for one request.

use super::cases::{config, git, write};
use super::common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

type Setting = (&'static str, &'static str);
const WATCH: Setting = ("core.fsmonitor=false", "no-such-hook");
const SIGNED: Setting = ("log.showSignature=false", "true");
const QUOTED: Setting = ("core.quotepath=false", "true");
const COLORED: Setting = ("color.ui=false", "always");
const NO_ATTRIBUTES: Setting = ("core.attributesFile=", "/nowhere");

/// What applications put before their calls (`bench/node/calls-apps.json`),
/// each with a value for the repository that says otherwise.
#[rustfmt::skip]
const APPS: &[(&str, &[Setting])] = &[
    ("Codex", &[("safe.bareRepository=explicit", "all"), ("core.hooksPath=/dev/null", "x"), WATCH]),
    ("Codex worktree", &[
        ("safe.bareRepository=explicit", "all"), ("core.hooksPath=/dev/null", "x"),
        ("core.fsmonitor=", "no-such-hook"), ("attr.tree=", "HEAD"), NO_ATTRIBUTES,
    ]),
    ("Zed", &[WATCH, SIGNED]),
    ("SourceGit", &[
        ("core.quotepath=off", "true"), ("credential.helper=manager", "store"),
        ("core.editor=\"sourcegit\" --core-editor", "vi"),
    ]),
    ("SourceGit status", &[("core.untrackedCache=true", "false"), ("status.showUntrackedFiles=all", "no")]),
    ("ungit", &[COLORED, QUOTED, ("core.pager=cat", "less"), ("core.editor=:", "vi")]),
    ("GitLens", &[QUOTED, COLORED, SIGNED, ("diff.renameLimit=0", "1")]),
    ("GitLens diff", &[
        ("color.diff=false", "always"), ("diff.mnemonicPrefix=false", "true"), ("diff.noprefix=false", "true"),
        ("diff.srcPrefix=a/", "x/"), ("diff.dstPrefix=b/", "y/"), ("diff.interHunkContext=0", "9"),
        ("diff.suppressBlankEmpty=false", "true"), ("diff.submodule=short", "log"),
        ("diff.autoRefreshIndex=false", "true"),
    ]),
    ("opencode", &[WATCH, ("core.longpaths=true", "false"), QUOTED]),
    ("VS Code", &[("i18n.logOutputEncoding=UTF-8", "ISO-8859-1")]),
    ("GitHub Desktop", &[SIGNED, ("transfer.credentialsInUrl=allow", "die")]),
];

fn with<'a>(settings: &[&'a str], args: &[&'a str]) -> Vec<&'a str> {
    let settings = settings.iter().flat_map(|setting| ["-c", *setting]);
    settings.chain(args.iter().copied()).collect()
}

#[test]
fn what_applications_set_is_answered_for_every_form_over_repository_values() {
    for (app, settings) in APPS {
        let mut h = Harness::new(Fixture::Merges);
        (*app).clone_into(&mut h.name);
        write(&h, "새 폴더/새 파일.txt", "untracked\n");
        for (setting, otherwise) in *settings {
            config(&h, setting.split_once('=').unwrap().0, otherwise);
        }
        let settings: Vec<&str> = settings.iter().map(|(setting, _)| *setting).collect();
        // These read attributes, and leave a file of them that is not at an
        // absolute path to git.
        let refused = |args: &[&str]| {
            let reads = ["status", "diff", "show", "--others"];
            settings.contains(&NO_ATTRIBUTES.0)
                && args.iter().any(|arg| reads.contains(arg))
                && !args.contains(&"submodule")
        };
        for (_, args) in gitd_proto::form::examples() {
            let expect = if refused(args) { Fallback } else { Native };
            h.assert(&with(&settings, args), expect);
        }
    }
}

#[test]
fn the_last_setting_wins_over_the_repository_for_one_request() {
    let h = Harness::new(Fixture::Clean);
    write(&h, "한.txt", "staged\n");
    git(&h, &["add", "한.txt"]);
    // Without -z, Git escapes quotes and tabs even with quotePath=false.
    // Windows disallows both in names.
    #[cfg(unix)]
    for path in ["한\"줄.txt", "한\t줄.txt"] {
        write(&h, path, "staged\n");
        git(&h, &["add", path]);
    }
    write(&h, "새 파일.txt", "untracked\n");
    let forms: &[&[&str]] = &[
        &["status", "--porcelain=v1"],
        &["status", "--porcelain=v1", "-uall"],
        &["status", "--porcelain=v2", "-uall"],
        &["diff", "--cached", "--name-only", "HEAD", "--"],
        &["diff", "--name-status", "--no-renames", "HEAD", "--"],
        &["ls-files", "--stage", "--", "한.txt"],
        // The value as written.
        &["config", "--get", "CORE.quotepath"],
    ];
    let cases: &[(&str, &[&str])] = &[
        ("true", &["safe.bareRepository=all", "core.quotepath=off"]),
        ("true", &["core.quotepath=yes", "CORE.quotePath=0"]),
        ("true", &["core.quotepath=no", "x.y=z", "core.QuotePath="]),
        ("false", &["core.quotePath=true"]),
        ("false", &["Core.quotepath=no", "core.quotepath=1"]),
    ];
    for (file, settings) in cases {
        config(&h, "core.quotePath", file);
        for form in forms {
            h.assert(&with(settings, form), Native);
            if form[0] != "config" {
                let nul: Vec<&str> = [&form[..1], &["-z"], &form[1..]].concat();
                h.assert(&with(settings, &nul), Native);
            }
            h.assert(form, Native);
        }
    }
}

/// Where a `-c` is not like the last line of a file, or gix would not read
/// it as git does.
#[test]
fn settings_git_treats_unlike_a_file_are_left_to_git_for_every_command() {
    let h = Harness::new(Fixture::Clean);
    write(&h, "more.config", "[core]\n\tquotePath = false\n");
    let include = format!(
        "include.path={}",
        h.repo.path().join("more.config").display()
    );
    let on_branch = include.replace("include.path", "includeIf.onbranch:main.path");
    // No setting of theirs is read.
    write(&h, "empty.config", "# nothing\n");
    let empty = include.replace("more", "empty");
    let elsewhere = on_branch.replace("main", "other");
    let work_tree = format!("core.worktree={}", h.repo.path().display());
    #[rustfmt::skip]
    let settings = [
        "core.bare=true", "Core.Bare=false", "core.worktree=..", &work_tree,
        "core.repositoryFormatVersion=0", "core.repositoryFormatVersion=99",
        "extensions.objectFormat=sha256", "extensions.worktreeConfig=true", "extensions.noop=x",
        &include, &include.replace("include", "Include"), &on_branch, "include.path=no-such-file",
        &empty, &elsewhere,
        "safe.directory=*", "safe.bareRepository=bogus", "safe.bareRepository=ALL", "safe.bareRepository=",
        "safe.x.bareRepository=all", "safe..bareRepository=all", "safe.x.directory=all",
        // No value.
        "core.quotepath", "x.y",
        // No key to git.
        "", "=x", "quotepath=false", "core.=x", ".quotepath=x", "core.quote_path=x", "core.1x=x", "co re.x=x",
        " core.quotepath=false", "core.quotepath =false",
        // A value gix would trim.
        "core.quotepath= false", "core.editor=vi ",
    ];
    for setting in settings {
        for form in [
            &["status", "--porcelain"][..],
            &["rev-parse", "--show-toplevel"],
            &["config", "--get", "core.bare"],
        ] {
            h.assert(&with(&[setting], form), Fallback);
            h.assert(&with(&[setting, "core.quotepath=off"], form), Fallback);
        }
    }
}

#[test]
fn a_setting_the_rules_refuse_in_a_file_is_refused_before_the_command() {
    let h = Harness::new(Fixture::Clean);
    for settings in [
        &["core.quotepath=bogus"][..],
        &["core.quotepath=FALSE"],
        // git reads the value that is overridden too.
        &["core.quotepath=bogus", "core.quotepath=false"],
        &["core.abbrev=bogus"],
        &["core.somethingNew=1"],
        &["status.showStash=true"],
        &["core.fsmonitor=no-such-hook"],
        &["core.hooksPath="],
        &["gitoxide.core.refsNamespace=x"],
    ] {
        h.assert(&with(settings, &["status", "--porcelain"]), Fallback);
    }
    config(&h, "core.quotePath", "bogus");
    let form = &["-c", "core.quotepath=false", "status", "--porcelain"];
    h.assert(form, Fallback);
}

/// A setting that says off is as good as none.
#[test]
fn what_is_off_is_answered_and_what_is_on_is_left_to_git() {
    let listing: &[&[&str]] = &[&["ls-files", "--stage", "--", "tracked.txt"], UNTRACKED[2]];
    let signed: &[&[&str]] = &[
        &["log", "-n", "1", "--format=%H"],
        &["show", "HEAD:tracked.txt"],
    ];
    let mut h = Harness::new(Fixture::Clean);
    write(&h, "new.txt", "untracked\n");
    write(&h, "d/new.txt", "untracked\n");
    let file = h.repo.path().join(".git/config");
    let base = std::fs::read_to_string(&file).unwrap();
    // The value on the command line, and in a file where it differs: gix does
    // not tell an empty value there from none.
    for (key, forms, value, leading, in_file) in [
        ("core.fsmonitor", listing, "false", Native, Native),
        ("core.fsmonitor", listing, "off", Native, Native),
        ("core.fsmonitor", listing, "0", Native, Native),
        ("core.fsmonitor", listing, "", Native, Fallback),
        ("core.fsmonitor", listing, "true", Fallback, Fallback),
        (
            "core.fsmonitor",
            listing,
            "no-such-hook",
            Fallback,
            Fallback,
        ),
        ("log.showSignature", signed, "false", Native, Native),
        ("log.showSignature", signed, "no", Native, Native),
        ("log.showSignature", signed, "", Native, Native),
        ("log.showSignature", signed, "true", Fallback, Fallback),
        ("log.showSignature", signed, "1", Fallback, Fallback),
    ] {
        h.case.replace(format!("{key}={value}"));
        for form in forms {
            h.assert(&with(&[&format!("{key}={value}")], form), leading);
            config(&h, key, value);
            h.assert(form, in_file);
            std::fs::write(&file, &base).unwrap();
        }
    }
    // On, to git.
    std::fs::write(&file, base + "[log]\n\tshowSignature\n").unwrap();
    for form in signed {
        h.assert(form, Fallback);
    }
    // Off, but git lists from the directory it is asked in.
    h.cwd.push("d");
    h.assert(&with(&[WATCH.0], UNTRACKED[2]), Fallback);
}

const UNTRACKED: [&[&str]; 3] = [
    &["status", "--porcelain=v1"],
    &["status", "-z", "-uall"],
    &["ls-files", "--others", "--exclude-standard", "-z", "--"],
];

/// gix matches the rules that are in no `.gitignore` against the root of the
/// work tree too, and finds nothing untracked where they exclude it.
#[test]
fn rules_that_exclude_the_root_to_gix_are_left_to_git() {
    for (rules, expect) in [
        ("*/\n", Fallback),
        ("*\n!foo/\n!foo/a/\n!foo/a/b\n", Fallback),
        ("*\n!*/\n!*.txt\n", Native),
        ("*.log\nnode_modules/\n.DS_Store\n/build\n", Native),
    ] {
        let mut h = Harness::new(Fixture::Clean);
        rules.clone_into(&mut h.name);
        for path in ["new.txt", "a.log", "foo/a/b", "node_modules/m.txt"] {
            write(&h, path, "untracked\n");
        }
        let file = h.repo.path().parent().unwrap().join("ignore");
        std::fs::write(&file, rules).unwrap();
        let check = |settings: &[&str], expect| {
            for form in UNTRACKED {
                h.assert(&with(settings, form), expect);
            }
        };
        let setting = format!("core.excludesFile={}", file.display());
        check(&[&setting], expect);
        config(&h, "core.excludesFile", file.to_str().unwrap());
        check(&[], expect);
        git(&h, &["config", "--unset", "core.excludesFile"]);
        write(&h, ".git/info/exclude", rules);
        check(&[], expect);
        std::fs::remove_file(h.repo.path().join(".git/info/exclude")).unwrap();
        write(&h, ".gitignore", rules);
        check(&[], Native);
    }
}

/// git composes the names of files and refs on macOS alone, gix anywhere.
#[cfg(not(target_os = "macos"))]
#[test]
fn composed_names_are_left_to_git() {
    let h = Harness::new(Fixture::Clean);
    write(&h, "\u{e9}.txt", "tracked\n");
    git(&h, &["add", "."]);
    git(&h, &["branch", "e\u{301}"]);
    write(&h, "e\u{301}.txt", "untracked\n");
    let names = &["log", "-n", "1", "--format=%D"][..];
    for (value, expect) in [("true", Fallback), ("1", Fallback), ("false", Native)] {
        let setting = format!("core.precomposeUnicode={value}");
        for form in UNTRACKED.into_iter().chain([names]) {
            h.assert(&with(&[&setting], form), expect);
        }
        config(&h, "core.precomposeUnicode", value);
        for form in UNTRACKED.into_iter().chain([names]) {
            h.assert(form, expect);
        }
        git(&h, &["config", "--unset", "core.precomposeUnicode"]);
    }
}
