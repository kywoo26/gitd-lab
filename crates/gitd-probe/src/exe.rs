use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::Command,
};

use crate::{process::series, report::Row};

pub(crate) fn measure(
    this: &Path,
    dir: &Path,
    count: usize,
    rows: &mut Vec<Row>,
) -> io::Result<()> {
    let same = dir.join("copy.exe");
    let changed = dir.join("changed.exe");
    fs::copy(this, &same)?;
    rows.push(series(
        "copied exe",
        Command::new(&same).arg("--noop"),
        count,
    )?);
    fs::copy(this, &changed)?;
    {
        let mut file = fs::OpenOptions::new().append(true).open(&changed)?;
        // The temporary directory suffix gives each run a different file hash.
        file.write_all(
            dir.file_name()
                .ok_or(io::Error::other("missing directory name"))?
                .as_encoded_bytes(),
        )?;
    }
    rows.push(series(
        "changed exe",
        Command::new(&changed).arg("--noop"),
        count,
    )?);
    Ok(())
}
