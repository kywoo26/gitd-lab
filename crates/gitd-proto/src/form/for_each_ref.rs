use Atom::{ObjectName, PeeledObjectName, RefName, RemoteName, RemoteRef, Track, UpstreamShort};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForEachRef {
    pub atoms: &'static [Atom],
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Atom {
    RefName,
    ObjectName,
    PeeledObjectName,
    UpstreamShort,
    Track,
    RemoteName,
    RemoteRef,
}

const TRACKING: &str = "%(refname)%00%(upstream:short)%00%(objectname)%00%(upstream:track)%00%(upstream:remotename)%00%(upstream:remoteref)";

const OBJECTS: &str = "%(refname)%00%(objectname)%00%(*objectname)";
const OBJECT_ATOMS: &[Atom] = &[RefName, ObjectName, PeeledObjectName];

const TRACKING_ATOMS: &[Atom] = &[
    RefName,
    UpstreamShort,
    ObjectName,
    Track,
    RemoteName,
    RemoteRef,
];

pub(super) fn parse(args: &[String]) -> Option<ForEachRef> {
    let (mut atoms, mut patterns) = (None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--format" => atoms
                .replace(format(args.next()?)?)
                .is_none()
                .then_some(())?,
            arg if arg.starts_with("--format=") => {
                atoms.replace(format(&arg[9..])?).is_none().then_some(())?;
            }
            arg if arg.is_empty() || arg.starts_with('-') || arg.matches('*').count() > 8 => {
                return None;
            }
            _ => patterns.push(arg.clone()),
        }
    }
    Some(ForEachRef {
        atoms: atoms?,
        patterns,
    })
}

fn format(format: &str) -> Option<&'static [Atom]> {
    match format {
        TRACKING => Some(TRACKING_ATOMS),
        OBJECTS => Some(OBJECT_ATOMS),
        _ => None,
    }
}

pub(super) fn example() -> (ForEachRef, &'static [&'static str]) {
    (
        ForEachRef {
            atoms: TRACKING_ATOMS,
            patterns: vec!["refs/heads".to_owned(), "refs/remotes".to_owned()],
        },
        &[
            "for-each-ref",
            "--format",
            TRACKING,
            "refs/heads",
            "refs/remotes",
        ],
    )
}

pub(super) fn objects_example() -> (ForEachRef, &'static [&'static str]) {
    (
        ForEachRef {
            atoms: OBJECT_ATOMS,
            patterns: Vec::new(),
        },
        &["for-each-ref", "--format", OBJECTS],
    )
}
