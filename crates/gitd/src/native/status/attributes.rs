//! How the attributes of a file and the configuration have git convert it on
//! the way in (`attr.c`; `convert.c`, `convert_attrs`).
//!
//! gix parses the lines and matches the patterns. Which file has the last
//! word is worked out here, since the attribute stack of gix differs from
//! git's: the files of the directories under the top count more there than
//! `info/attributes`, a file only the index has counts only if it is a plain
//! one there, and a macro that is defined again may keep its old meaning.
//! Line endings go by git's order alone. A file that is converted in another
//! way is git's to compare, and is left to it if either order says so.

use std::path::{Path, PathBuf};

use gix::attrs::search::{MetadataCollection, Outcome};
use gix::attrs::{Search, Source, State, StateRef};
use gix::bstr::{BStr, BString, ByteSlice as _};
use gix::filter::plumbing::eol::{AttributesDigest, AutoCrlf, Configuration, Mode};
use gix::glob::pattern::Case;
use gix::objs::Kind;

use super::lines;
use super::rules::{self, Found};
use crate::native::objects::Judged;

const ATTRIBUTES: &str = "filter ident working-tree-encoding text crlf eol";

#[derive(Clone, Copy)]
pub(super) struct Applied {
    pub(super) endings: AttributesDigest,
    /// git may guess at the line endings, as the configuration has it or a
    /// value of `text` or `crlf`.
    pub(super) guessed: bool,
}

pub(super) struct Attributes<'a> {
    judged: &'a Judged<'a>,
    index: &'a gix::index::State,
    /// The rules of each attribute file, and whether gix's stack has them too.
    /// The last has the last word there: first those for every path, up to
    /// `info/attributes`, then those of the directories down to `dir`.
    files: Vec<(Search, bool)>,
    /// Where `info/attributes` is. To git it has the last word over all.
    info: usize,
    /// Empty for the top, or with a slash at the end.
    dir: BString,
    names: MetadataCollection,
    /// What git finds for a path, and what gix's stack does.
    git: Outcome,
    gix: Outcome,
    case: Case,
    pub(super) config: Configuration,
    /// `attr.tree` has git take the attributes from a tree.
    from_tree: bool,
}

impl<'a> Attributes<'a> {
    /// Reads the files that apply to every path: the system's, the user's,
    /// the one at the top and `info/attributes`. `None` if git would complain
    /// about one of them.
    ///
    /// The system's is looked for beside the configuration of the installation
    /// as gix found it. If that has no setting, one in another place than `/etc`
    /// is missed. Only git could tell (`git var GIT_ATTR_SYSTEM`).
    pub(super) fn new(judged: &'a Judged<'a>, index: &'a gix::index::State) -> Option<Self> {
        let repo = judged.repo();
        let config = repo.config_snapshot();
        let fold = rules::ignore_case(repo)?;
        let mut names = MetadataCollection::default();
        let built_in = Search::new_globals([""; 0], &mut Vec::new(), &mut names).ok()?;
        let mut read = Self {
            judged,
            index,
            files: vec![(built_in, true)],
            info: 0,
            dir: BString::default(),
            names,
            git: Outcome::default(),
            gix: Outcome::default(),
            case: if fold { Case::Fold } else { Case::Sensitive },
            config: endings(&config)?,
            from_tree: config.string("attr.tree").is_some(),
        };
        let source = |source: Source| source.storage_location(&mut |name| std::env::var_os(name));
        let system = source(Source::GitInstallation).or_else(|| source(Source::System));
        let user = config.trusted_path("core.attributesFile").ok()?;
        let user = user.or_else(|| rules::user_file("attributes"));
        for file in [system, user].into_iter().flatten() {
            read.global(&file)?;
        }
        // This copies what the macros mean. gix's stack does so before it reads
        // the files of the repository, git goes by all of them.
        let list = ATTRIBUTES.split(' ');
        read.gix.initialize_with_selection(&read.names, list);
        read.directory(b"")?;
        read.info = read.files.len();
        read.global(&repo.common_dir().join("info/attributes"))?;
        let list = ATTRIBUTES.split(' ');
        read.git.initialize_with_selection(&read.names, list);
        Some(read)
    }

    /// Adds a file whose patterns are relative to the top and which may
    /// define macros.
    fn global(&mut self, file: &Path) -> Option<()> {
        let text = match rules::read(file, true)? {
            Found::File(text) => text,
            Found::Nothing => Vec::new(),
        };
        self.add(&text, "attributes".into(), true, true)
    }

    /// Adds the `.gitattributes` of `dir`. Where the work tree has none, git
    /// reads the one in the index, whatever its mode (`read_attr_from_index`).
    fn directory(&mut self, dir: &[u8]) -> Option<()> {
        let name = BString::from([dir, b".gitattributes"].concat());
        let file = gix::path::from_bstr(name.as_bstr()).ok()?.into_owned();
        let found = rules::read(&self.judged.repo().workdir()?.join(&file), false)?;
        let (text, in_gix) = match (found, self.index.entry_by_path(name.as_bstr())) {
            (Found::File(text), _) => (text, true),
            (Found::Nothing, Some(entry)) => {
                let plain = entry.mode == gix::index::entry::Mode::FILE;
                (self.indexed(entry)?, plain)
            }
            (Found::Nothing, None) => (Vec::new(), true),
        };
        // Only the top of the work tree may define macros.
        self.add(&text, file, dir.is_empty(), in_gix)
    }

    /// The text of an attribute file in the index. One that is a link there,
    /// or no blob, is left to git.
    fn indexed(&self, entry: &gix::index::Entry) -> Option<Vec<u8>> {
        (entry.mode != gix::index::entry::Mode::SYMLINK).then_some(())?;
        let objects = self.judged.judge()?;
        crate::native::pack_index::check(self.judged.repo())?;
        let object = objects.stat(entry.id)?;
        let read = object.kind() == Kind::Blob && object.size() < rules::MAX_FILE;
        read.then(|| objects.bytes(entry.id))?
    }

    /// Adds the `text` of `file`, whose patterns are relative to where it is
    /// under the top. `None` if git would complain about it.
    fn add(&mut self, text: &[u8], file: PathBuf, macros: bool, in_gix: bool) -> Option<()> {
        lines::quiet(text, macros, self.case == Case::Fold).then_some(())?;
        let (mut rules, top) = (Search::default(), Some(Path::new("")));
        rules
            .add_patterns_buffer(text, file, top, &mut self.names, macros)
            .ok()?;
        self.files.push((rules, in_gix));
        Some(())
    }

    /// Reads the files of the directories above `path`, as git does for any
    /// path it may convert. None is read twice if the paths come in order.
    /// `None` if git would complain about one of them.
    fn enter(&mut self, path: &BStr) -> Option<()> {
        while !path.starts_with(&self.dir) {
            self.files.pop();
            self.dir.pop();
            let above = self.dir.rfind_byte(b'/').map_or(0, |at| at + 1);
            self.dir.truncate(above);
        }
        let known = self.dir.len();
        for at in path.find_iter(b"/").filter(|&at| at >= known) {
            self.dir = path[..=at].into();
            self.directory(&path[..=at])?;
        }
        Some(())
    }

    /// What git makes of the file at `path`. `None` if it would complain
    /// (`enter`), if it takes the attributes from a tree, or if the file may
    /// go through a conversion other than that of line endings. With
    /// `unasked`, where git looks for no attributes, the tree does not matter.
    pub(super) fn of(&mut self, path: &BStr, unasked: bool) -> Option<Applied> {
        self.enter(path)?;
        (!self.from_tree || unasked).then_some(())?;
        let lookup = |found: &mut Outcome, files: &mut dyn Iterator<Item = &(Search, bool)>| {
            found.initialize(&self.names);
            for (rules, _) in files {
                rules.pattern_matching_relative_path(path, self.case, Some(false), found);
            }
            let states = found.iter_selected();
            let states = states.map(|it| it.assignment.state.to_owned());
            <[State; 6]>::try_from(states.collect::<Vec<_>>()).ok()
        };
        let files = self.files.iter().rev();
        let last_word = std::iter::once(&self.files[self.info]);
        let git = lookup(&mut self.git, &mut last_word.chain(files.clone()))?;
        let gix = lookup(&mut self.gix, &mut files.filter(|(_, in_gix)| *in_gix))?;
        (self.only_line_endings(&git) && self.only_line_endings(&gix)).then_some(())?;
        let [.., text, crlf, eol] = &git;
        let valued = [text, crlf].iter().any(|it| matches!(it, State::Value(_)));
        Some(Applied {
            endings: digest(text.as_ref(), crlf.as_ref(), eol.as_ref(), self.config),
            guessed: valued || self.config.auto_crlf != AutoCrlf::Disabled,
        })
    }

    /// Whether `states`, of the `ATTRIBUTES`, ask for no other conversion: no
    /// `ident`, no `working-tree-encoding`, and no `filter` whose driver the
    /// configuration has anything about, as git runs no other.
    fn only_line_endings(&self, states: &[State; 6]) -> bool {
        let [filter, ident, encoding, ..] = states;
        let unset = |state: &State| matches!(state, State::Unset | State::Unspecified);
        let config = self.judged.repo().config_snapshot();
        let configured = |name: &BStr| config.plumbing().section("filter", Some(name)).is_ok();
        let driven = match filter {
            State::Value(name) => configured(name.as_ref().as_bstr()),
            other => !unset(other),
        };
        !driven && unset(ident) && unset(encoding)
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
