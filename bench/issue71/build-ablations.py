from pathlib import Path
import os, subprocess, shutil

run = Path(".scratch/71")
io = Path("crates/spawn-tax/src/hooks_io.rs")
stat = Path("crates/spawn-tax/src/hooks_stat.rs")
server = Path("crates/spawn-tax-agent/src/server.rs")
sources = {p: p.read_text() for p in (io, stat, server)}
out = Path("target/release")
base = "b87820a3e5c2c1f113dbb53e194b8dc2575704f4"
queue = Path("crates/spawn-tax-agent/src/queue.rs")
sources[queue] = queue.read_text()
original_queue = subprocess.check_output(["git", "show", f"{base}:{queue}"]).decode()


def build(label, package, artifact, changes):
    try:
        for path, value in changes.items():
            path.write_text(value)
        subprocess.run(["cargo","build","--release","-p",package],
                       env={**os.environ,"CARGO_BUILD_JOBS":"6"}, check=True)
        shutil.copy2(out / artifact, run / f"{label}-{artifact}")
    finally:
        for path in changes:
            path.write_text(sources[path])


shutil.copy2(out / "spawn-tax-agent", run / "fixed-spawn-tax-agent")
shutil.copy2(out / "libspawn_tax.so", run / "fixed-libspawn_tax.so")
build("original", "spawn-tax", "libspawn_tax.so", {})
build("original", "spawn-tax-agent", "spawn-tax-agent", {queue: original_queue})
source = sources[io].replace("agent::send_open(fd, flags_u32, st.id);", "std::hint::black_box((flags_u32, st.id));")
def see(label, code, more={}):
    build(label,"spawn-tax","libspawn_tax.so",{io:code, **more})
see("no-open-ipc", source)
see("no-directory-fd-stat", source.replace("(oflag & libc::O_PATH) != 0", "(oflag & (libc::O_PATH | libc::O_DIRECTORY)) != 0 && (oflag & libc::O_TMPFILE) != libc::O_TMPFILE"))
no_fd = source.replace("if let Some(st) = sys::statx_fd(fd)\n            && st.is_reg", "if fd < 0").replace("std::hint::black_box((flags_u32, st.id));", "std::hint::black_box(flags_u32);")
see("no-fd-stat", no_fd)
see("no-stat-hooks", no_fd, {stat: sources[stat].replace("} else if state == crate::STATE_V2", "} else if false && state == crate::STATE_V2")})
code = sources[server].replace("let recorded = log.record(", "let recorded = if request.body.kind() == 3 { Ok(()) } else { log.record(").replace("                &obs,\n            );","                &obs,\n            ) };")
build("no-open-log", "spawn-tax-agent", "spawn-tax-agent", {server:code, queue: original_queue})
code = sources[server].replace("    Ok(\n        (credentials.uid", '    let _ = writeln!(io::stderr().lock(), "accept {}", credentials.pid.as_raw_pid());\n    Ok(\n        (credentials.uid')
build("connections", "spawn-tax-agent", "spawn-tax-agent", {server:code, queue: original_queue})
