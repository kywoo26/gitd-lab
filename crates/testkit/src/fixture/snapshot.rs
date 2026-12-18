//! Cache only the two fixed starting states, before fixture-specific edits.
//! Each test still gets its own directories, objects, refs and worktree.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::{Fixture, Repo};

struct Snapshot {
    directories: Vec<PathBuf>,
    files: Vec<File>,
    name: String,
}

struct File {
    path: PathBuf,
    permissions: fs::Permissions,
    bytes: Vec<u8>,
}

impl Snapshot {
    fn capture(root: &Path, submodule: bool) -> io::Result<Self> {
        let mut snapshot = Self {
            directories: Vec::new(),
            files: Vec::new(),
            name: name(root)?.to_owned(),
        };
        snapshot.collect(root, Path::new("repo"))?;
        if submodule {
            snapshot.collect(root, Path::new("module-source"))?;
        }
        Ok(snapshot)
    }

    fn collect(&mut self, root: &Path, dir: &Path) -> io::Result<()> {
        // Repo::new already creates repo and the empty global config.
        if dir != Path::new("repo") {
            self.directories.push(dir.to_owned());
        }
        for entry in fs::read_dir(root.join(dir))? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = dir.join(entry.file_name());
            if kind.is_dir() {
                self.collect(root, &path)?;
            } else if kind.is_file() {
                self.files.push(File {
                    path,
                    permissions: entry.metadata()?.permissions(),
                    bytes: fs::read(entry.path())?,
                });
            } else {
                return Err(io::Error::other("unexpected entry in Git fixture"));
            }
        }
        Ok(())
    }

    fn restore(&self, root: &Path) -> io::Result<()> {
        let new = name(root)?;
        for dir in &self.directories {
            fs::create_dir(root.join(dir))?;
        }
        for file in &self.files {
            let path = root.join(&file.path);
            // Git records the absolute source URL in both configs and in
            // the clone's reflogs. Never rewrite objects or indexes.
            if file.path.ends_with("config")
                || file.path.starts_with("repo/.git/modules/module/logs")
            {
                let text = std::str::from_utf8(&file.bytes).map_err(io::Error::other)?;
                fs::write(&path, text.replace(&self.name, new))?;
            } else {
                fs::write(&path, &file.bytes)?;
            }
            fs::set_permissions(path, file.permissions.clone())?;
        }
        Ok(())
    }
}

fn name(root: &Path) -> io::Result<&str> {
    root.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::other("missing fixture name"))
}

impl Repo {
    pub(super) fn seed(&self, submodule: bool) -> io::Result<()> {
        static CLEAN: OnceLock<Snapshot> = OnceLock::new();
        static SUBMODULE: OnceLock<Snapshot> = OnceLock::new();
        let slot = if submodule { &SUBMODULE } else { &CLEAN };
        if let Some(snapshot) = slot.get() {
            snapshot.restore(self.temp.path())?;
            // Each copy has new timestamps and inodes. Refresh the child first.
            if submodule {
                self.ok(&["-C", "../module-source", "update-index", "--really-refresh"])?;
                self.ok(&["-C", "module", "update-index", "--really-refresh"])?;
            }
            return self.ok(&["update-index", "--really-refresh"]);
        }
        self.initial(Fixture::Clean)?;
        if submodule {
            self.submodule()?;
            // init.defaultRefFormat may put the absolute clone URL in a
            // binary reflog. Let Git create that repository each time.
            if self
                .path()
                .join(".git/modules/module/reftable")
                .try_exists()?
            {
                return Ok(());
            }
        }
        // Concurrent first calls each use their own real repository.
        let _ = slot.set(Snapshot::capture(self.temp.path(), submodule)?);
        Ok(())
    }
}
