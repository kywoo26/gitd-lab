//! Size and existence queries on a single object expression.

use super::{Form, Rev, TreePath};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatFile {
    Size(TreePath),
    Exists(TreePath),
    Commit(Rev),
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let [option, name] = args else { return None };
    let query = match option.as_str() {
        "-s" => CatFile::Size(TreePath::parse(name)?),
        "-e" => match TreePath::parse(name) {
            Some(path) => CatFile::Exists(path),
            None => CatFile::Commit(Rev::parse(name.strip_suffix("^{commit}")?)?.unnamed()?),
        },
        _ => return None,
    };
    Some(Form::CatFile(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Option<Form> {
        let args: Vec<String> = args.iter().map(|&arg| arg.to_owned()).collect();
        parse(&args)
    }

    #[test]
    fn size_of_a_path_in_a_tree() {
        assert!(matches!(
            parsed(&["-s", "HEAD:a/b"]),
            Some(Form::CatFile(CatFile::Size(_)))
        ));
        assert!(matches!(
            parsed(&["-e", "HEAD:a"]),
            Some(Form::CatFile(CatFile::Exists(_)))
        ));
        assert_eq!(
            parsed(&["-e", "HEAD^{commit}"]),
            Some(Form::CatFile(CatFile::Commit(Rev::Head)))
        );
        for args in [
            &[][..],
            &["-s"],
            &["-e", "HEAD^{}"],
            &["-e", "HEAD^{tree}"],
            &["-e", "HEAD^{commit}:a"],
            &["-s", "HEAD"],
            &["-s", "HEAD:a", "HEAD:b"],
            &["-s", "HEAD:./a"],
            &["-t", "HEAD:a"],
            &["-p", "HEAD:a"],
            &["--batch-check"],
            &["HEAD:a", "-s"],
            &["-s", "--", "HEAD:a"],
            &["-s", "--follow-symlinks", "HEAD:a"],
        ] {
            assert_eq!(parsed(args), None, "{args:?}");
        }
    }
}
