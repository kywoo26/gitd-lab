use std::{
    env,
    io::{self, Seek, Write},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::{
    ab_transport::{Reply, command, run},
    process,
};

fn checked(git: &Path, repo: &Path, args: &[&str]) -> io::Result<Vec<u8>> {
    let Reply(code, stdout, _) = run(command(git, repo).args(args))?;
    if code == Some(0) {
        return Ok(stdout);
    }
    Err(io::Error::other("repository inspection failed"))
}

fn resolve(git: &Path, repo: &Path, flag: &str) -> io::Result<PathBuf> {
    let bytes = checked(git, repo, &["rev-parse", "--path-format=absolute", flag])?;
    let path =
        String::from_utf8(bytes).map_err(|_| io::Error::other("repository path is not UTF-8"))?;
    // Keep Git's ordinary absolute worktree path for the request. On Windows
    // canonicalize adds a verbatim prefix that the Node helper never sends.
    std::path::absolute(path.trim_end_matches(['\r', '\n']))
}

pub(crate) fn inspect(
    git: &Path,
    repo: &Path,
    scratch: &Path,
    out: &Path,
) -> io::Result<(PathBuf, Vec<Vec<String>>, Value)> {
    let root = resolve(git, repo, "--show-toplevel")?;
    let common = resolve(git, repo, "--git-common-dir")?;
    let git_dir = resolve(git, repo, "--absolute-git-dir")?;
    let output_dir = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    if [
        root.canonicalize()?,
        common.canonicalize()?,
        git_dir.canonicalize()?,
    ]
    .iter()
    .any(|parent| scratch.starts_with(parent) || output_dir.starts_with(parent))
    {
        return Err(io::Error::other(
            "scratch and report must be outside the target repository",
        ));
    }
    let (settings, drivers, monitor) = settings(git, &root)?;
    let tracked = checked(git, &root, &["ls-files", "--cached", "--deduplicate", "-z"])?;
    if drivers.filters {
        check_filters(git, &root, scratch, &tracked)?;
    }
    let mut paths = tracked.split(|&b| b == 0).filter(|path| !path.is_empty());
    let path = paths
        .find_map(|path| std::str::from_utf8(path).ok())
        .ok_or_else(|| io::Error::other("repository needs a UTF-8 tracked filename"))?;
    if !drivers.textconv.is_empty() {
        check_textconv(git, &root, path, &drivers.textconv)?;
    }
    let pack = common.join("objects/pack");
    let packs = match pack.read_dir() {
        Ok(entries) => entries
            .collect::<io::Result<Vec<_>>>()?
            .iter()
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "pack"))
            .count(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error),
    };
    let info = common.join("objects/info");
    let metadata = json!({
        "git_version": process::git_version(git), "git_settings": settings,
        "fsmonitor_disabled_for_reads": monitor,
        "tracked_files": tracked.split(|&b| b == 0).filter(|path| !path.is_empty()).count(), "packs": packs,
        "commit_graph": info.join("commit-graph").is_file()
            || info.join("commit-graphs/commit-graph-chain").is_file(),
    });
    let mut calls: Vec<Vec<String>> =
        serde_json::from_str(include_str!("../../../bench/node/calls-agent-loop.json"))?;
    for call in &mut calls {
        for arg in call {
            match arg.as_str() {
                "README.md" => path.clone_into(arg),
                "HEAD:README.md" => *arg = format!("HEAD:{path}"),
                _ => {}
            }
        }
    }
    if monitor {
        for call in &mut calls {
            if call
                .iter()
                .find(|arg| !arg.starts_with('-'))
                .is_some_and(|cmd| matches!(cmd.as_str(), "status" | "diff"))
            {
                call.splice(..0, ["-c".into(), "core.fsmonitor=false".into()]);
            }
        }
    }
    Ok((root, calls, metadata))
}

fn check_filters(git: &Path, root: &Path, scratch: &Path, tracked: &[u8]) -> io::Result<()> {
    let workspace = tempfile::tempdir_in(scratch)?;
    let mut input = tempfile::tempfile_in(workspace.path())?;
    input.write_all(tracked)?;
    input.rewind()?;
    let Reply(code, attributes, _) = run(command(git, root)
        .args(["check-attr", "--stdin", "-z", "filter"])
        .stdin(input))?;
    if code != Some(0)
        || attributes
            .split(|&b| b == 0)
            .skip(2)
            .step_by(3)
            .any(|value| value != b"unspecified" && value != b"unset")
    {
        return Err(io::Error::other("tracked files use git filters"));
    }
    Ok(())
}

fn check_textconv(git: &Path, root: &Path, path: &str, drivers: &[String]) -> io::Result<()> {
    let mut args = vec!["check-attr", "-z", "diff", "--", path];
    for source in [None, Some("--source=HEAD")] {
        if let Some(source) = source {
            args.insert(1, source);
        }
        let attrs = checked(git, root, &args)?;
        if attrs
            .split(|&b| b == 0)
            .nth(2)
            .is_some_and(|value| drivers.iter().any(|driver| driver.as_bytes() == value))
        {
            return Err(io::Error::other(
                "selected file uses a git text conversion driver",
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Drivers {
    filters: bool,
    textconv: Vec<String>,
}

fn settings(
    git: &Path,
    root: &Path,
) -> io::Result<(serde_json::Map<String, Value>, Drivers, bool)> {
    // These settings can run hooks, filters or text conversions, start a monitor,
    // or fetch missing objects. The probe only accepts passive reads.
    let Reply(code, config, _) = run(command(git, root).args(["config", "--null", "--list"]))?;
    if code != Some(0) {
        return Err(io::Error::other("could not inspect git configuration"));
    }
    let mut drivers = Drivers::default();
    let mut monitor = false;
    let mut settings = serde_json::Map::new();
    for entry in config.split(|&b| b == 0).filter(|entry| !entry.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let (key, value) = entry.split_once('\n').unwrap_or((&entry, "true"));
        let normalized = value.to_ascii_lowercase();
        let boolean = match normalized.as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" | "" => Some(false),
            _ => None,
        };
        drivers.filters |= key.starts_with("filter.");
        if let Some(driver) = key
            .strip_prefix("diff.")
            .and_then(|key| key.strip_suffix(".textconv"))
        {
            drivers.textconv.push(driver.to_owned());
        }
        if key == "core.fsmonitor" {
            monitor = boolean != Some(false);
        }
        if key == "diff.external"
            || key == "extensions.partialclone"
            || (key.ends_with(".promisor") && boolean != Some(false))
        {
            return Err(io::Error::other(
                "git configuration may run external commands or write during reads",
            ));
        }
        if matches!(
            key,
            "core.fscache" | "core.fsmonitor" | "core.untrackedcache"
        ) {
            let safe = boolean.map_or_else(
                || {
                    json!(if normalized == "keep" {
                        "keep"
                    } else {
                        "redacted"
                    })
                },
                |b| json!(b),
            );
            settings.insert(key.to_owned(), safe);
        }
        if matches!(key, "i18n.commitencoding" | "i18n.logoutputencoding") {
            let safe = match normalized.as_str() {
                "utf-8" | "utf8" | "ascii" | "us-ascii" | "iso-8859-1" | "cp949" | "euc-kr"
                | "shift_jis" => &normalized,
                _ => "redacted",
            };
            settings.insert(key.to_owned(), json!(safe));
        }
    }
    Ok((settings, drivers, monitor))
}

pub(crate) fn check_environment() -> io::Result<()> {
    if env::vars_os().any(|(key, value)| {
        let key = key.to_string_lossy().to_ascii_uppercase();
        (key == "GITD_DISABLE" && value == "1")
            || key.starts_with("GIT_TRACE")
            || matches!(
                key.as_str(),
                "GIT_DIR"
                    | "GIT_WORK_TREE"
                    | "GIT_INDEX_FILE"
                    | "GIT_OBJECT_DIRECTORY"
                    | "GIT_ALTERNATE_OBJECT_DIRECTORIES"
                    | "GIT_COMMON_DIR"
                    | "GIT_NAMESPACE"
                    | "GIT_CEILING_DIRECTORIES"
                    | "GIT_EXTERNAL_DIFF"
            )
    }) {
        return Err(io::Error::other(
            "git environment overrides prevent a read-only comparison",
        ));
    }
    Ok(())
}
