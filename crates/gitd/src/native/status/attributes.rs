//! How the attributes of a file and the configuration have git convert it on
//! the way in (`attr.c`; `convert.c`, `convert_attrs`).
//!
//! gix parses the lines and matches the patterns. Which file has the last
//! word is worked out here, since the attribute stack of gix differs from
//! git's: the files of the directories under the top count more there than
//! `info/attributes`, a file only the index has counts only if it is a plain
//! one there, and a macro that is defined again may keep its old meaning.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use gix::attrs::search::{MetadataCollection, Outcome};
use gix::attrs::{Search, Source, StateRef};
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::filter::plumbing::eol::{AttributesDigest, AutoCrlf, Configuration, Mode};
use gix::glob::pattern::Case;
use gix::objs::Kind;

use super::lines;
use super::rules::{self, Found};
use crate::native::objects::Judged;

const ATTRIBUTES: [&str; 6] = [
    "filter",
    "ident",
    "working-tree-encoding",
    "text",
    "crlf",
    "eol",
];

pub(super) struct Attributes {
    /// Every attribute file, the one with the last word at the end.
    files: Search,
    names: MetadataCollection,
    found: Outcome,
    case: Case,
    /// The filters the configuration has anything about.
    drivers: BTreeSet<BString>,
    pub(super) config: Configuration,
}

impl Attributes {
    /// The attribute files git reads for `paths`: the system's and the
    /// user's, the `.gitattributes` of every directory above a path, from
    /// the work tree or else from the index, and `info/attributes`. `None`
    /// if git would complain about one of them or takes them from a tree.
    pub(super) fn read<'a>(
        judged: &Judged<'_>,
        index: &gix::index::State,
        paths: impl Iterator<Item = &'a BStr>,
    ) -> Option<Self> {
        let repo = judged.repo();
        let config = repo.config_snapshot();
        let fold = rules::ignore_case(repo)?;
        let drivers = config.plumbing().sections_by_name("filter");
        let drivers = drivers.into_iter().flatten();
        let mut names = MetadataCollection::default();
        let mut read = Self {
            files: Search::new_globals([""; 0], &mut Vec::new(), &mut names).ok()?,
            names,
            found: Outcome::default(),
            case: if fold { Case::Fold } else { Case::Sensitive },
            drivers: drivers
                .filter_map(|section| section.header().subsection_name().map(BString::from))
                .collect(),
            config: endings(&config)?,
        };
        let mut dirs: BTreeSet<&BStr> = BTreeSet::new();
        for path in paths {
            let mut dir = path;
            loop {
                let above = dir.rfind_byte(b'/').map_or(&b""[..], |at| &dir[..at]);
                dir = above.as_bstr();
                if !dirs.insert(dir) || dir.is_empty() {
                    break;
                }
            }
        }
        if dirs.is_empty() {
            return Some(read);
        }
        config.string("attr.tree").is_none().then_some(())?;
        let source = |source: Source| source.storage_location(&mut |name| std::env::var_os(name));
        let system = source(Source::GitInstallation).or_else(|| source(Source::System));
        let user = config.trusted_path("core.attributesFile").ok()?;
        let user = user.or_else(|| rules::user_file("attributes"));
        for file in [system, user].into_iter().flatten() {
            read.global(file)?;
        }
        let mut spelled = BTreeMap::new();
        // A directory comes after the ones above it.
        for dir in dirs {
            let file = read.directory(judged, index, dir)?;
            // gix would apply the file of a directory to one whose name
            // differs in case alone. That is right only if git reads the same.
            let other = fold.then(|| spelled.insert(dir.to_ascii_lowercase(), file.clone()));
            if other.flatten().is_some_and(|other| other != file) {
                return None;
            }
        }
        read.global(repo.common_dir().join("info/attributes"))?;
        // The meaning of the macros is copied here, so all are known by now.
        read.found
            .initialize_with_selection(&read.names, ATTRIBUTES);
        Some(read)
    }

    /// Adds a file whose patterns are relative to the top and which may
    /// define macros, if it is there.
    fn global(&mut self, file: PathBuf) -> Option<()> {
        match rules::read(&file, true)? {
            Found::File(text) => self.add(&text, file, None, true),
            Found::Nothing => Some(()),
        }
    }

    /// Adds the `.gitattributes` of `dir`, if there is one, and returns it.
    fn directory(
        &mut self,
        judged: &Judged<'_>,
        index: &gix::index::State,
        dir: &BStr,
    ) -> Option<Found> {
        let mut name = BString::from(dir);
        if !name.is_empty() {
            name.push(b'/');
        }
        name.extend_from_slice(b".gitattributes");
        let file = gix::path::from_bstr(name.as_bstr()).ok()?.into_owned();
        let mut found = rules::read(&judged.repo().workdir()?.join(&file), false)?;
        // git reads the file from the index when the work tree has none,
        // whatever its mode there (`read_attr_from_index`), but only a blob.
        if found == Found::Nothing
            && let Some(entry) = index.entry_by_path(name.as_bstr())
        {
            let objects = judged.judge()?;
            crate::native::pack_index::check(judged.repo())?;
            let object = objects.stat(entry.id)?;
            (object.size() < rules::MAX_FILE).then_some(())?;
            if object.kind() == Kind::Blob {
                found = Found::File(objects.bytes(entry.id)?);
            }
        }
        if let Found::File(text) = &found {
            // Only the top of the work tree may define macros.
            self.add(text, file, Some(Path::new("")), dir.is_empty())?;
        }
        Some(found)
    }

    /// `None` if git would complain about the `text` of `file`.
    fn add(&mut self, text: &[u8], file: PathBuf, root: Option<&Path>, macros: bool) -> Option<()> {
        lines::quiet(text, macros, self.case == Case::Fold).then_some(())?;
        self.files
            .add_patterns_buffer(text, file, root, &mut self.names, macros)
            .ok()
    }

    /// How git converts the line endings of the file at `path`, one of those
    /// the attributes were read for. `None` if it goes through another
    /// conversion: `ident`, `working-tree-encoding`, or a `filter` whose
    /// driver the configuration has anything about. git passes a file through
    /// when its filter is not configured; it runs the command of one that is.
    pub(super) fn line_endings(&mut self, path: &BStr) -> Option<AttributesDigest> {
        self.found.reset();
        self.files
            .pattern_matching_relative_path(path, self.case, Some(false), &mut self.found);
        let mut states = self.found.iter_selected();
        let mut next = || states.next().map(|found| found.assignment.state);
        let [filter, ident, encoding] = [next()?, next()?, next()?];
        let unset = |state| matches!(state, StateRef::Unset | StateRef::Unspecified);
        let driven = match filter {
            StateRef::Value(name) => self.drivers.contains(name.as_bstr()),
            other => !unset(other),
        };
        (!driven && unset(ident) && unset(encoding)).then_some(())?;
        Some(digest(next()?, next()?, next()?, self.config))
    }
}

/// `None` where git would die of the setting.
fn endings(config: &gix::config::Snapshot<'_>) -> Option<Configuration> {
    let is = |key: &str, word: &str| {
        let value = config.string(key);
        value.is_some_and(|value| value.eq_ignore_ascii_case(word.as_bytes()))
    };
    let auto_crlf = if is("core.autocrlf", "input") {
        AutoCrlf::Input
    } else if config.try_boolean("core.autocrlf").ok()?.unwrap_or(false) {
        AutoCrlf::Enabled
    } else {
        AutoCrlf::Disabled
    };
    // Any other value stands for the line endings of the system.
    let eol = [("lf", Mode::Lf), ("crlf", Mode::CrLf)];
    let eol = eol.into_iter().find(|(word, _)| is("core.eol", word));
    let eol = eol.map(|(_, mode)| mode);
    Some(Configuration { auto_crlf, eol })
}

/// `crlf` counts where `text` has no value git knows, `eol` where neither
/// says that the file is binary, and at last the configuration.
fn digest(
    text: StateRef<'_>,
    crlf: StateRef<'_>,
    eol: StateRef<'_>,
    config: Configuration,
) -> AttributesDigest {
    use AttributesDigest::{Binary, Text, TextAuto, TextAutoCrlf, TextAutoInput, TextInput};
    let word = |state| match state {
        StateRef::Value(value) => value.as_bstr().to_str().unwrap_or_default(),
        _ => "",
    };
    let given = |state| match state {
        StateRef::Set => Some(Text),
        StateRef::Unset => Some(Binary),
        _ if word(state) == "input" => Some(TextInput),
        _ if word(state) == "auto" => Some(TextAuto),
        _ => None,
    };
    let eol = match word(eol) {
        "lf" => Some(Mode::Lf),
        "crlf" => Some(Mode::CrLf),
        _ => None,
    };
    match (given(text).or_else(|| given(crlf)), eol) {
        (Some(Binary), _) => Binary,
        (Some(TextAuto), Some(Mode::Lf)) => TextAutoInput,
        (Some(TextAuto), Some(Mode::CrLf)) => TextAutoCrlf,
        (_, Some(mode)) => mode.into(),
        (Some(given), None) => given,
        (None, None) => config.auto_crlf.into(),
    }
}
