//! Whether the configuration is one under which the in-process answers are
//! git's answers.
//!
//! git parses configuration as it reads it and dies on a value it rejects,
//! even one a later file overrides. So every value in every file, included
//! ones too, is checked, not just the effective ones. The check is a list of
//! what is known to be safe, not of what is known to be unsafe: a listed
//! key with a value of the narrow form its kind allows (`value`), checked
//! against git for every key in the list (`tests/config_values.rs`). The
//! checks may refuse what git accepts (a fallback), never the reverse.
//!
//! The caller's leading `-c` settings are the last file git reads, and are
//! checked like one, by the same list. `COMMAND_LINE_RULES` and
//! `EMPTY_IS_NONE` have the few keys for which that is not so.

mod table;
mod value;

use gitd_proto::form::Form;
use gix::config::Source;

pub use value::Value;
pub(super) use value::valid;

/// The subsections a rule covers.
enum Names {
    /// The section without a subsection.
    None,
    These(&'static [&'static str]),
    /// Subsections that start with one of these.
    Prefixed(&'static [&'static str]),
    /// Any, and none.
    Any,
    /// Any, but not none.
    Named,
}

impl Names {
    fn cover(&self, subsection: Option<&str>) -> bool {
        match (self, subsection) {
            (Self::None, None) | (Self::Any, _) | (Self::Named, Some(_)) => true,
            (Self::These(names), Some(name)) => names.contains(&name),
            (Self::Prefixed(prefixes), Some(name)) => {
                prefixes.iter().any(|prefix| name.starts_with(prefix))
            }
            _ => false,
        }
    }

    /// Subsections to try the rule with.
    fn examples(&self) -> Vec<Option<String>> {
        match self {
            Self::None => vec![None],
            Self::These(names) => names.iter().map(|name| Some((*name).to_owned())).collect(),
            Self::Prefixed(prefixes) => prefixes.iter().map(|p| Some(format!("{p}x"))).collect(),
            Self::Any => vec![None, Some("x".to_owned())],
            Self::Named => vec![Some("x".to_owned())],
        }
    }
}

/// How a section is checked.
enum Check {
    /// Each key must be listed, and its value of the listed kind.
    Strict(&'static [(&'static str, Value)]),
    /// Every key takes the same kind of value. The name is a key git
    /// parses, to try the rule with.
    Every(Value, &'static str),
    /// Listed keys are checked; the rest pass.
    Partial(&'static [(&'static str, Value)]),
    /// Always a fallback.
    Refused,
}

struct Rule {
    /// Lower case.
    section: &'static str,
    names: Names,
    check: Check,
}

impl Rule {
    /// The key as a reason names it. A subsection the rules do not spell
    /// out is the user's own text, such as a URL, a path or a branch.
    fn name(&self, subsection: Option<&str>, key: &str) -> String {
        match (&self.names, subsection) {
            (_, None) => format!("{}.{key}", self.section),
            (Names::These(_), Some(name)) => format!("{}.{name}.{key}", self.section),
            (_, Some(_)) => format!("{}.*.{key}", self.section),
        }
    }
}

/// The first of `rules` for the section.
fn first(
    mut rules: impl Iterator<Item = &'static Rule>,
    section: &str,
    subsection: Option<&str>,
) -> Option<&'static Rule> {
    rules.find(|rule| rule.section == section && rule.names.cover(subsection))
}

/// The keys in `config` with a value that does not pass. There must be none.
pub(super) fn refused(form: &Form, config: &gix::config::File) -> Vec<String> {
    let mut refused = Vec::new();
    for section in config.sections() {
        let source = section.meta().source;
        let header = section.header();
        let name = header.name().to_string().to_ascii_lowercase();
        let subsection = header.subsection_name().map(ToString::to_string);
        let subsection = subsection.as_deref();
        let command_line = table::COMMAND_LINE_RULES.iter();
        let command_line = command_line.filter(|_| source == Source::Cli);
        let rules = [
            first(table::rules(form), &name, subsection),
            first(command_line, &name, subsection),
        ];
        // gix makes settings of environment variables too, such as `TERM`.
        // `environment` judges those git knows; of the rest one matters.
        let variables = name == "gitoxide" && source == Source::EnvOverride;
        let none = |key: &str| {
            source == Source::Cli && table::EMPTY_IS_NONE.contains(&(name.as_str(), key))
        };
        let body = section.body();
        for rule in rules.into_iter().flatten() {
            let mut keys = names(&body);
            keys.retain(|key| !variables || key == "parseprecious");
            keys.retain(|key| {
                let values = body.values(key);
                let mut values = values.iter();
                !values.all(|value| {
                    value.is_empty() && none(key) || allowed(&rule.check, key, &value.to_string())
                })
            });
            refused.extend(keys.iter().map(|key| rule.name(subsection, key)));
        }
    }
    refused.sort_unstable();
    refused.dedup();
    refused
}

/// The keys of a section, each once and in lower case.
fn names(body: &gix::config::file::section::BodyRef<'_>) -> Vec<String> {
    let keys = body.value_names().map(|key| key.to_ascii_lowercase());
    let mut keys: Vec<String> = keys.collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

/// The caller's `-c` settings, with which `repo` was opened. git hands them
/// on to the git it runs in a submodule (`submodule.c`,
/// `prepare_submodule_repo_env`).
pub(super) fn from_command_line(repo: &gix::Repository) -> Vec<String> {
    let config = repo.config_snapshot();
    let mut settings = Vec::new();
    for section in config.plumbing().sections() {
        if section.meta().source != Source::Cli {
            continue;
        }
        let header = section.header();
        let subsection = header.subsection_name().map(|name| format!("{name}."));
        let prefix = format!("{}.{}", header.name(), subsection.unwrap_or_default());
        let body = section.body();
        for key in names(&body) {
            let values = body.values(&key).into_iter();
            settings.extend(values.map(|value| format!("{prefix}{key}={value}")));
        }
    }
    settings
}

fn allowed(check: &Check, key: &str, value: &str) -> bool {
    let listed = |keys: &[(&str, Value)]| {
        let found = keys.iter().find(|(known, _)| *known == key);
        found.map(|&(_, kind)| kind)
    };
    let kind = match check {
        Check::Refused => return false,
        Check::Strict(keys) => listed(keys),
        Check::Every(kind, _) => Some(*kind),
        Check::Partial(keys) => Some(listed(keys).unwrap_or(Value::Unread)),
    };
    kind.is_some_and(|kind| value::valid(kind, value))
}

/// A key the rules check, as it would be written in a file.
#[derive(Debug, Eq, PartialEq)]
pub struct Key {
    pub section: &'static str,
    pub subsection: Option<String>,
    pub name: &'static str,
    pub value: Value,
}

/// Every key the rules check, under each rule it is checked by, for the
/// test that checks the rules against git.
pub fn keys(form: &Form) -> Vec<Key> {
    let mut keys = Vec::new();
    for rule in table::rules(form) {
        let listed: Vec<(&'static str, Value)> = match rule.check {
            Check::Strict(keys) | Check::Partial(keys) => keys.to_vec(),
            Check::Every(kind, name) => vec![(name, kind)],
            Check::Refused => Vec::new(),
        };
        for subsection in rule.names.examples() {
            // A subsection an earlier rule takes is that rule's to try.
            if !first(table::rules(form), rule.section, subsection.as_deref())
                .is_some_and(|r| std::ptr::eq(r, rule))
            {
                continue;
            }
            keys.extend(listed.iter().map(|&(name, value)| Key {
                section: rule.section,
                subsection: subsection.clone(),
                name,
                value,
            }));
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> Form {
        Form::Log(gitd_proto::form::Log {
            reference: None,
            range: None,
            reverse: false,
            max_count: Some(1),
            ending: gitd_proto::form::Ending::Terminator,
            nul: false,
            template: vec![gitd_proto::form::Part::Hash],
        })
    }

    fn supported(form: &Form, config: &gix::config::File) -> bool {
        refused(form, config).is_empty()
    }

    #[test]
    fn a_refused_key_is_named_without_its_value_or_the_users_text() {
        let text = "[core]\n\tabbrev = secret\n\tHooksPath\n[core]\n\tabbrev = bogus\n\
            [color \"diff\"]\n\tmeta = secret\n[user]\n\tname = secret\n\
            [diff \"secret\"]\n\tbinary = secret\n\
            [includeIf \"hasconfig:remote.*.url:https://secret/**\"]\n\tpath = secret\n\
            [trace2]\n\teventTarget = secret\n";
        let config = gix::config::File::try_from(text).unwrap();
        let names = [
            "color.diff.meta",
            "core.abbrev",
            "core.hookspath",
            "diff.*.binary",
            "includeif.*.path",
            "trace2.eventtarget",
        ];
        assert_eq!(refused(&log(), &config), names);
    }

    fn check(text: &str) -> bool {
        let config = gix::config::File::try_from(text).unwrap();
        supported(&log(), &config)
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
            "[core]\n\tabbrev = 08\n",
            "[core]\n\tfilemode = 08\n",
            "[core]\n\thookspath\n",
            "[core]\n\tsomethingNew = 1\n",
            "[extensions]\n\tpartialClone = origin\n",
            "[log]\n\tdate = ISO\n",
            "[log]\n\tdiffMerges = OFF\n",
            "[diff]\n\tignoreSubmodules = ALL\n",
            "[diff]\n\tsubmodule = LOG\n",
            "[grep]\n\tpatternType = PERL\n",
            "[color \"diff\"]\n\tmeta = brightnormal\n",
            "[diff \"color\"]\n\tmeta = noreset\n",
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
    fn unknown_keys_pass_and_config_get_reads_only_what_starts_git() {
        let examples = gitd_proto::form::examples();
        let passes =
            |form: &Form, text: &str| supported(form, &gix::config::File::try_from(text).unwrap());
        for (form, argv) in &examples {
            // Unknown keys of sections git reads are passed over.
            for text in ["[mailmap]\n\tfoo = x\n", "[log]\n\tfoo = x\n\tFoo\n"] {
                assert!(passes(form, text), "{argv:?} {text}");
            }
            // A known key git cannot parse.
            let valueless = "[mailmap]\n\tfile\n";
            let config_get = matches!(form, Form::ConfigGet(_));
            assert_eq!(passes(form, valueless), config_get, "{argv:?} {valueless}");
            for text in ["[core]\n\tabbrev = bogus\n", "[core]\n\tsomethingNew = 1\n"] {
                assert_eq!(passes(form, text), config_get, "{argv:?} {text}");
            }
            for text in [
                "[core]\n\trepositoryformatversion = bogus\n",
                "[core]\n\tbare = bogus\n",
                "[core]\n\tprecomposeUnicode = bogus\n",
                "[extensions]\n\tsomethingNew = 1\n",
                "[trace2]\n\teventTarget = 2\n",
                "[Include]\n\tpath\n",
            ] {
                assert!(!passes(form, text), "{argv:?} {text}");
            }
        }
    }

    #[test]
    fn only_forms_that_read_the_index_select_submodule_keys_and_index_threads() {
        let extra = |key: &Key| {
            key.section == "submodule" || key.section == "index" && key.name == "threads"
        };
        for (form, _) in gitd_proto::form::examples() {
            let reads = matches!(
                form,
                Form::SubmoduleStatus
                    | Form::Status(_)
                    | Form::DiffNameStatus
                    | Form::DiffNames(_)
                    | Form::LsFilesStage(_)
                    | Form::LsFilesOthers(_)
            );
            assert_eq!(keys(&form).iter().any(extra), reads, "{form:?}");
        }
    }

    /// A value only `status` rejects is no reason for another form to
    /// leave its answer to git.
    #[test]
    fn what_only_status_parses_stops_only_status() {
        for text in [
            "[status]\n\tshowUntrackedFiles = bogus\n",
            "[status]\n\tbranch = bogus\n",
            "[status \"color\"]\n\tadded = bogus\n",
            "[color \"status\"]\n\tchanged = bogus\n",
            "[color]\n\tstatus = bogus\n",
            "[column]\n\tstatus = bogus\n",
        ] {
            let config = gix::config::File::try_from(text).unwrap();
            for (form, _) in gitd_proto::form::examples() {
                let status = matches!(form, Form::Status(_));
                assert_eq!(supported(&form, &config), !status, "{text} {form:?}");
            }
        }
        // What every form but `config --get` checks, `status` checks too.
        for text in ["[color]\n\tui = bogus\n", "[core]\n\tabbrev = bogus\n"] {
            let config = gix::config::File::try_from(text).unwrap();
            for (form, _) in gitd_proto::form::examples() {
                let config_get = matches!(form, Form::ConfigGet(_));
                assert_eq!(supported(&form, &config), config_get, "{text} {form:?}");
            }
        }
    }

    #[test]
    fn keys_are_tried_under_the_rule_that_checks_them() {
        let keys: Vec<_> = keys(&log())
            .into_iter()
            .map(|key| (key.section, key.subsection, key.name))
            .collect();
        let has = |section, subsection: Option<&str>, name| {
            keys.contains(&(section, subsection.map(ToOwned::to_owned), name))
        };
        assert!(has("diff", None, "algorithm"));
        assert!(has("diff", Some("x"), "textconv"));
        assert!(has("diff", Some("color"), "meta"));
        assert!(has("notes", None, "displayref"));
        assert!(has("includeif", Some("onbranch:x"), "path"));
        // `[diff]` is not a driver, nor `[diff "color"]`.
        assert!(!has("diff", None, "textconv"));
        assert!(!has("diff", Some("color"), "textconv"));
        assert!(!keys.iter().any(|key| key.0 == "trace2"));
    }
}
