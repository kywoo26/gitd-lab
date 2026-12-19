use Atom::{ObjectName, PeeledObjectName, RefName, RemoteName, RemoteRef, Track, UpstreamShort};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForEachRef {
    pub atoms: Vec<Atom>,
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Atom {
    RefName,
    RefShort,
    SymRef,
    SymShort,
    Head,
    Nul,
    ObjectName,
    PeeledObjectName,
    UpstreamShort,
    Track,
    RemoteName,
    RemoteRef,
}

impl Atom {
    pub fn is_upstream(self) -> bool {
        matches!(self, UpstreamShort | Track | RemoteName | RemoteRef)
    }
}

const TRACKING: &str = "%(refname)%00%(upstream:short)%00%(objectname)%00%(upstream:track)%00%(upstream:remotename)%00%(upstream:remoteref)";

const OBJECTS: &str = "%(refname)%00%(objectname)%00%(*objectname)";
const OBJECT_ATOMS: &[Atom] = &[RefName, Atom::Nul, ObjectName, Atom::Nul, PeeledObjectName];

const TRACKING_ATOMS: &[Atom] = &[
    RefName,
    Atom::Nul,
    UpstreamShort,
    Atom::Nul,
    ObjectName,
    Atom::Nul,
    Track,
    Atom::Nul,
    RemoteName,
    Atom::Nul,
    RemoteRef,
];

pub(super) fn parse(args: &[String]) -> Option<ForEachRef> {
    let (mut atoms, mut patterns) = (None, Vec::new());
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let value = if arg == "--format" {
            args.next()?.as_str()
        } else if let Some(value) = arg.strip_prefix("--format=") {
            value
        } else {
            if arg.is_empty() || arg.starts_with('-') || arg.matches('*').count() > 8 {
                return None;
            }
            patterns.push(arg.clone());
            continue;
        };
        atoms.replace(format(value)?).is_none().then_some(())?;
    }
    Some(ForEachRef {
        atoms: atoms?,
        patterns,
    })
}

fn format(mut input: &str) -> Option<Vec<Atom>> {
    let mut atoms = Vec::new();
    while !input.is_empty() {
        let (rest, atom) = [
            ("%(refname)", RefName),
            ("%(refname:short)", Atom::RefShort),
            ("%(symref)", Atom::SymRef),
            ("%(symref:short)", Atom::SymShort),
            ("%(HEAD)", Atom::Head),
            ("%00", Atom::Nul),
            ("%(objectname)", ObjectName),
            ("%(*objectname)", PeeledObjectName),
            ("%(upstream:short)", UpstreamShort),
            ("%(upstream:track)", Track),
            ("%(upstream:remotename)", RemoteName),
            ("%(upstream:remoteref)", RemoteRef),
        ]
        .into_iter()
        .find_map(|(spelling, atom)| input.strip_prefix(spelling).map(|rest| (rest, atom)))?;
        atoms.push(atom);
        input = rest;
    }
    Some(atoms)
}

pub(super) fn example() -> (ForEachRef, &'static [&'static str]) {
    (
        ForEachRef {
            atoms: TRACKING_ATOMS.to_vec(),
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
            atoms: OBJECT_ATOMS.to_vec(),
            patterns: Vec::new(),
        },
        &["for-each-ref", "--format", OBJECTS],
    )
}

#[test]
fn adjacent_atoms_and_nuls_keep_their_positions() {
    assert_eq!(
        format("%00%(HEAD)%(refname:short)%00%00"),
        Some(vec![
            Atom::Nul,
            Atom::Head,
            Atom::RefShort,
            Atom::Nul,
            Atom::Nul
        ])
    );
    for unknown in ["%(HEAD)%0", "%(refname:lstrip=2)", "%(symref)literal"] {
        assert_eq!(format(unknown), None);
    }
}
