use std::{
    fs::{self, File},
    hint::black_box,
    io::{self, Read, Write},
    path::Path,
};

use crate::{report::Row, timed};

pub(crate) fn measure(dir: &Path, quick: bool, rows: &mut Vec<Row>) -> io::Result<()> {
    let (dirs, files) = if quick { (4, 10) } else { (50, 40) };
    let mut directories = Vec::new();
    let mut paths = Vec::new();
    for d in 0..dirs {
        let sub = dir.join(d.to_string());
        fs::create_dir(&sub)?;
        paths.extend((0..files).map(|f| sub.join(f.to_string())));
        directories.push(sub);
    }

    let mut samples = Vec::with_capacity(paths.len());
    for path in &paths {
        timed(&mut samples, || File::create_new(path)?.write_all(&[0; 32]))?;
    }
    rows.push(Row::new("create/write/close", std::mem::take(&mut samples)));
    for path in &paths {
        black_box(timed(&mut samples, || fs::metadata(path))?);
    }
    rows.push(Row::new("stat", std::mem::take(&mut samples)));
    let mut buf = [0; 32];
    for path in &paths {
        timed(&mut samples, || File::open(path)?.read_exact(&mut buf))?;
        black_box(&buf);
    }
    rows.push(Row::new("open/read/close", std::mem::take(&mut samples)));
    for sub in &directories {
        timed(&mut samples, || {
            for entry in fs::read_dir(sub)? {
                black_box(entry?);
            }
            Ok(())
        })?;
    }
    rows.push(Row::new(
        "enumerate directory",
        std::mem::take(&mut samples),
    ));
    for (sub, chunk) in directories.iter().zip(paths.chunks(files)) {
        let lock = sub.join("x.lock");
        for path in chunk {
            timed(&mut samples, || {
                File::create_new(&lock)?.write_all(&[0; 32])?;
                fs::rename(&lock, path)
            })?;
        }
    }
    rows.push(Row::new("lock/write/rename", std::mem::take(&mut samples)));
    for path in paths {
        timed(&mut samples, || fs::remove_file(path))?;
    }
    rows.push(Row::new("delete file", samples));
    Ok(())
}
