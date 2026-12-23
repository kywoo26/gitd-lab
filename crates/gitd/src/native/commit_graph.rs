//! Call before answering a form that can make Git parse commits, including
//! revision walks and ref formats that inspect objects. Pure ref resolution
//! such as `rev-parse HEAD` does not open the commit graph.
//! Check the file and chain at load time.

use std::{
    fs,
    io::{ErrorKind, Read as _, Seek as _, SeekFrom},
    path::Path,
};

use gix::{
    ObjectId, Repository,
    commitgraph::{File, Graph},
    hash::Kind,
};

pub(super) fn load(repo: &Repository) -> Result<Option<Graph>, ()> {
    Ok(load_numbered(repo)?.map(|(graph, _)| graph))
}

/// Also whether git takes the generation numbers for computed: it asks the
/// first commit of the newest layer (`generation_numbers_enabled`).
pub(super) fn load_numbered(repo: &Repository) -> Result<Option<(Graph, bool)>, ()> {
    let config = repo.config_snapshot();
    if !config.boolean("core.commitGraph").unwrap_or(true) {
        return Ok(None);
    }
    let info = repo.common_dir().join("objects/info");
    let kind = repo.object_hash();
    let single = info.join("commit-graph");
    let files = match single.metadata() {
        Ok(_) => vec![open(&single, kind).ok_or(())?],
        Err(err) if err.kind() == ErrorKind::NotFound => {
            chain(&info.join("commit-graphs"), kind).ok_or(())?
        }
        Err(_) => return Err(()),
    };
    if files.is_empty() {
        return Ok(None);
    }
    // Git 2.44 uses readChangedPaths; newer Git also has changedPathsVersion.
    if config
        .boolean("commitGraph.readChangedPaths")
        .unwrap_or(true)
        || config
            .integer("commitGraph.changedPathsVersion")
            .is_some_and(|version| version != 0)
    {
        check_bloom_chunks(&files).ok_or(())?;
    }
    let first = files.last().and_then(|file| file.iter_commits().next());
    let numbered = first.is_some_and(|commit| commit.generation() != 0);
    let graph = Graph::new(files).map_err(|_| ())?;
    Ok(Some((graph, numbered)))
}

pub(super) fn walk_record(
    graph: &Graph,
    record: gix::commitgraph::file::Commit<'_>,
) -> Option<super::log::Commit<ObjectId>> {
    let num_commits = graph.num_commits();
    Some(super::log::Commit {
        date: record.committer_timestamp(),
        parents: record
            .iter_parents()
            .map(|pos| {
                let pos = pos.ok()?;
                (pos.0 < num_commits).then(|| graph.id_at(pos).to_owned())
            })
            .collect::<Option<_>>()?,
    })
}

/// The generation number git compares (`commit_graph_generation`): one that
/// is higher than any parent's, and highest outside the graph or if it was
/// not computed. `None` if git cannot read it.
pub(super) fn generation(repo: &Repository, graph: &Graph, id: &ObjectId) -> Option<u64> {
    let Some(record) = graph.commit_by_id(id) else {
        return Some(u64::MAX);
    };
    let version = repo
        .config_snapshot()
        .integer("commitGraph.generationVersion");
    if graph.corrected_commit_dates_available() && version.is_none_or(|version| version >= 2) {
        return record.corrected_commit_date().ok()?;
    }
    Some(match record.generation() {
        0 => u64::MAX,
        number => number.into(),
    })
}

fn open(path: &Path, kind: Kind) -> Option<File> {
    let file = File::at(path).ok()?;
    (file.object_hash() == kind).then_some(file)
}

fn chain(dir: &Path, kind: Kind) -> Option<Vec<File>> {
    let bytes = match fs::read(dir.join("commit-graph-chain")) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let mut files: Vec<File> = Vec::new();
    let mut ids: Vec<ObjectId> = Vec::new();
    for hash in bytes.strip_suffix(b"\n")?.split(|&b| b == b'\n') {
        if files.len() == 256 || hash.len() != kind.len_in_hex() {
            return None;
        }
        let id = ObjectId::from_hex(hash).ok()?;
        let hash = std::str::from_utf8(hash).ok()?;
        let file = open(&dir.join(format!("graph-{hash}.graph")), kind)?;
        // Git checks the preceding layers against the chain entries and
        // the new layer's BASE chunk. It does not recompute any checksum.
        if !files.iter().map(File::checksum).eq(ids.iter().copied())
            || !file
                .iter_base_graph_ids()
                .eq(ids.iter().map(ObjectId::as_ref))
        {
            return None;
        }
        files.push(file);
        ids.push(id);
    }
    Some(files)
}

// gix validates the required chunks and generation tables, but does not
// read Bloom chunks. Git checks their sizes and compatibility at load time.
fn check_bloom_chunks(files: &[File]) -> Option<()> {
    let mut settings = None;
    for graph in files {
        let mut file = fs::File::open(graph.path()).ok()?;
        let header = read::<8>(&mut file)?;
        let mut entry = read::<12>(&mut file)?;
        let (mut index, mut data_offset) = (false, None);
        for _ in 0..header[6] {
            let next = read::<12>(&mut file)?;
            let offset = u64::from_be_bytes(entry[4..].try_into().ok()?);
            let end = u64::from_be_bytes(next[4..].try_into().ok()?);
            let size = end.checked_sub(offset)?;
            match &entry[..4] {
                b"BIDX" => {
                    (size / 4 == u64::from(graph.num_commits())).then_some(())?;
                    index = true;
                }
                b"BDAT" => {
                    (size >= 12).then_some(())?;
                    data_offset = Some(offset);
                }
                _ => {}
            }
            entry = next;
        }
        if let (true, Some(offset)) = (index, data_offset) {
            file.seek(SeekFrom::Start(offset)).ok()?;
            let current = read::<12>(&mut file)?;
            if settings
                .replace(current)
                .is_some_and(|prior| prior != current)
            {
                return None;
            }
        }
    }
    Some(())
}

fn read<const N: usize>(file: &mut fs::File) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}
