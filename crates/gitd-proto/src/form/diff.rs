//! `git diff --name-status -z --diff-filter=ADMR --`: the files of the work
//! tree that differ from the index.

use super::Form;

/// The three options once each, in any order, with or without a `--` at
/// the end. A revision, a path, `--cached` or any other option compares
/// something else or prints it another way.
pub(super) fn parse(args: &[String]) -> Option<Form> {
    let options = match args.split_last() {
        Some((last, options)) if last == "--" => options,
        _ => args,
    };
    let wanted = ["--name-status", "-z", "--diff-filter=ADMR"];
    let once = |option: &&str| options.iter().filter(|arg| arg == option).count() == 1;
    (options.len() == wanted.len() && wanted.iter().all(once)).then_some(Form::DiffNameStatus)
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
