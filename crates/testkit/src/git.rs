use std::env;
use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Runs Git with fixed commit metadata and an empty global config.
pub struct Git {
    global_config: PathBuf,
}

impl Git {
    /// Creates a new empty global config at the supplied path.
    pub fn new(global_config: &Path) -> io::Result<Self> {
        let global_config = std::path::absolute(global_config)?;
        File::create_new(&global_config)?;
        Ok(Self { global_config })
    }

    /// Captures raw stdout and stderr, including when Git exits unsuccessfully.
    /// Git still reads the system config.
    pub fn run(&self, cwd: &Path, args: &[&str]) -> io::Result<Output> {
        let mut command = self.command("git", cwd);
        command.arg("--no-pager").args(args).output()
    }

    /// A command for `program` in `cwd` with the environment `run` gives Git,
    /// so that a stand-in for Git can be run under the same conditions.
    pub fn command(&self, program: impl AsRef<OsStr>, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        for (name, _) in env::vars_os() {
            let key = name.to_string_lossy().to_ascii_uppercase();
            if key.starts_with("GIT_") && key != "GIT_CONFIG_SYSTEM" {
                command.env_remove(name);
            }
        }
        command
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", &self.global_config)
            .env("GIT_PAGER", "cat")
            .env("GIT_AUTHOR_NAME", "Test Author")
            .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test Committer")
            .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
            .env("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z")
            .env("LC_ALL", "C");
        command
    }
}
