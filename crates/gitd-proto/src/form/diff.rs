//! `git diff --name-status -z --diff-filter=ADMR --`: the files of the work
//! tree that differ from the index.

use super::Form;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffNames {
    pub base: String,
    pub target: DiffTarget,
    pub output: DiffOutput,
    pub nul: bool,
    pub no_renames: bool,
    pub separator: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffTarget {
    Index,
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffOutput {
    NameOnly,
    NameStatus,
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let separator = args.last().is_some_and(|arg| arg == "--");
    let options = &args[..args.len() - usize::from(separator)];
    tree_diff(options, separator).or_else(|| worktree(args))
}

fn tree_diff(args: &[String], separator: bool) -> Option<Form> {
    let (mut base, mut output) = (None, None);
    let (mut cached, mut nul, mut no_renames) = (false, false, false);
    for arg in args {
        match arg.as_str() {
            "--cached" if !cached => cached = true,
            "-z" if !nul => nul = true,
            "--no-renames" if !no_renames => no_renames = true,
            "--name-status" if output.is_none() => output = Some(DiffOutput::NameStatus),
            "--name-only" if output.is_none() => output = Some(DiffOutput::NameOnly),
            name if base.is_none() && local_branch(name) => base = Some(arg.clone()),
            _ => return None,
        }
    }
    Some(Form::DiffNames(DiffNames {
        base: base?,
        target: if cached {
            DiffTarget::Index
        } else {
            DiffTarget::Worktree
        },
        output: output?,
        nul,
        no_renames,
        separator,
    }))
}

fn local_branch(name: &str) -> bool {
    let name = name.strip_prefix("refs/heads/").unwrap_or(name);
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_/".contains(&b))
        && !name.ends_with('/')
        && !name.contains("//")
}

/// The three options once each, in any order, with or without a `--` at
/// the end. A revision, a path, `--cached` or any other option compares
/// something else or prints it another way.
fn worktree(args: &[String]) -> Option<Form> {
    let options = match args.split_last() {
        Some((last, options)) if last == "--" => options,
        _ => args,
    };
    let wanted = ["--name-status", "-z", "--diff-filter=ADMR"];
    let once = |option: &&str| options.iter().filter(|arg| arg == option).count() == 1;
    (options.len() == wanted.len() && wanted.iter().all(once)).then_some(Form::DiffNameStatus)
}

pub(super) fn examples() -> [Form; 2] {
    [
        Form::DiffNameStatus,
        Form::DiffNames(DiffNames {
            base: "HEAD".into(),
            target: DiffTarget::Index,
            output: DiffOutput::NameOnly,
            nul: false,
            no_renames: false,
            separator: true,
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Form> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    #[test]
    fn the_three_options_in_any_order() {
        let cases: &[&[&str]] = &[
            &["--name-status", "-z", "--diff-filter=ADMR", "--"],
            &["--name-status", "-z", "--diff-filter=ADMR"],
            &["-z", "--diff-filter=ADMR", "--name-status", "--"],
            &["--diff-filter=ADMR", "--name-status", "-z"],
        ];
        for args in cases {
            assert_eq!(parsed(args), Some(Form::DiffNameStatus), "{args:?}");
        }
    }

    #[test]
    fn anything_else_stays_with_git() {
        let cases: &[&[&str]] = &[
            &[],
            &["--"],
            &["--name-status"],
            &["--name-status", "-z"],
            &["--name-status", "--diff-filter=ADMR"],
            &["--name-status", "-z", "-z"],
            &["--name-status", "-z", "--diff-filter=ADMR", "-z"],
            &["--name-status", "-z", "--diff-filter=ADM"],
            &["--name-status", "-z", "--diff-filter=admr"],
            &["--name-status", "-z", "--diff-filter=ADMRT"],
            &["--name-only", "-z", "--diff-filter=ADMR"],
            &["--name-status", "-z", "--diff-filter=ADMR", "--cached"],
            &["--name-status", "-z", "--diff-filter=ADMR", "HEAD"],
            &["--name-status", "-z", "--diff-filter=ADMR", "HEAD", "--"],
            &["--name-status", "-z", "--diff-filter=ADMR", "--", "file"],
            &["--name-status", "-z", "--diff-filter=ADMR", "--", "--"],
            &["--", "--name-status", "-z", "--diff-filter=ADMR"],
            &[
                "--cached",
                "--name-status",
                "-z",
                "--diff-filter=ADMR",
                "--",
            ],
            &["--no-index", "--name-status", "-z", "--diff-filter=ADMR"],
        ];
        for args in cases {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
