//! Size and existence queries on a single object expression.

use super::{Form, Rev, TreePath};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatFile {
    Size(TreePath),
    /// The size of the object of a full ID, whatever its kind.
    ObjectSize(Rev),
    Exists(TreePath),
    Commit(Rev),
    Tree(Rev),
}

pub(super) fn parse(args: &[String]) -> Option<Form> {
    let [option, name] = args else { return None };
    let query = match option.as_str() {
        "-s" => match Rev::parse(name) {
            Some(id @ Rev::Id(_)) => CatFile::ObjectSize(id),
            _ => CatFile::Size(TreePath::parse(name)?),
        },
        "-e" => match (TreePath::parse(name), name.strip_suffix("^{tree}")) {
            (Some(path), _) => CatFile::Exists(path),
            (_, Some(rev)) => CatFile::Tree(Rev::parse(rev)?),
            _ => CatFile::Commit(Rev::parse(name.strip_suffix("^{commit}")?)?),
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
        assert_eq!(
            parsed(&["-e", "v1^{tree}"]),
            Some(Form::CatFile(CatFile::Tree(Rev::Name("v1".to_owned()))))
        );
        let id = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            parsed(&["-s", id]),
            Some(Form::CatFile(CatFile::ObjectSize(Rev::Id(id.to_owned()))))
        );
        for args in [
            &[][..],
            &["-s"],
            &["-e", "HEAD^{}"],
            &["-e", "HEAD^{tree}:a"],
            &["-e", "HEAD^{commit}:a"],
            &["-e", "HEAD^{commit}^{tree}"],
            &["-e", id],
            &["-s", "HEAD"],
            &["-s", "v1"],
            &["-s", "HEAD^{tree}"],
            &["-s", "0123456789abcdef"],
            &["-s", &id.to_uppercase()],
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
