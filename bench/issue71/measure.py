from pathlib import Path
from collections import Counter
import json, os, random, socket, struct, subprocess, time
from statistics import median
import sys

root = Path(".scratch/71").resolve()
ctrl = Path("target/release/spawn-tax-agent").resolve()
profile = Path("bench/profiles/p0x.toml").resolve()
repo = Path(sys.argv[1]).resolve() if len(sys.argv)>1 else root/"cargo"
args = ["git", "status", "--porcelain=v2", "-b"]
env = {**os.environ,"GIT_OPTIONAL_LOCKS":"0","GIT_CONFIG_GLOBAL":"/dev/null"}
rng = random.Random(71)
cells = {
    "plain": (None,None),
    "original": ("original","connections"),
    "no-open-log": ("original","no-open-log"),
    "no-open-ipc": ("no-open-ipc","original"),
    "no-directory-fd-stat": ("no-directory-fd-stat","original"),
    "no-fd-stat": ("no-fd-stat","original"),
    "no-stat-hooks": ("no-stat-hooks","original"),
}
if (root/"fixed-spawn-tax-agent").exists():
    cells["fixed"] = ("fixed","fixed")
if len(sys.argv)>2:
    cells = {k:v for k,v in cells.items() if k in sys.argv[2:]}
reference = subprocess.check_output(args,cwd=repo,env=env)
raw={}
agents=[]
order=list(cells)
try:
    for label,(shim,agent) in cells.items():
        endpoint = root/(label+".s")
        output = root/(label+".jsonl")
        serr = open(root/(label+".stderr"),"wb")
        shimlog = root/(label+".shim")
        shimlog.write_text("")
        measured=env
        if agent:
            child=subprocess.Popen([root/(agent+"-spawn-tax-agent"),endpoint,profile,output],stdout=subprocess.PIPE,stderr=serr)
            agents.append((child,endpoint))
            assert child.stdout.readline().startswith(b"ready"), label
            measured={**env,"SPAWN_TAX_AGENT":str(endpoint),"SPAWN_TAX_LOG":str(shimlog),
                      "LD_PRELOAD":str(root/(shim+"-libspawn_tax.so"))}
        raw[label]=(measured,[])
    for i in range(19):
        rng.shuffle(order)
        for label in order:
            measured, samples=raw[label]
            start=time.perf_counter_ns()
            result=subprocess.run(args,env=measured,cwd=repo,capture_output=True,check=True)
            samples.append((time.perf_counter_ns()-start)/1e6)
            assert result.stdout == reference and not result.stderr
    for label,(_,samples) in raw.items():
        trace = (root/(label+".shim")).read_text().splitlines()
        rows = [list(map(int,line.split()[2:])) for line in trace if line.startswith("O ")]
        ms = median(samples[1:])
        print(label, f"{ms:.3f} ms", "counters", [median(r[i] for r in rows[1:]) for i in range(9)] if rows else "", flush=True)
        if label not in ("original", "fixed"): continue
        # A warmed same-inode OPEN exchange, timed at its client socket boundary.
        path=repo/"Cargo.toml"
        fd=os.open(path,os.O_RDONLY)
        st=os.fstat(fd)
        header=lambda kind,seq: struct.pack("<HBBII",0x5354,1,kind,seq,os.getpid())
        payload=struct.pack("<iIQQQq",fd,0,st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns)
        ctimes=[]
        for _ in range(31):
            with socket.socket(socket.AF_UNIX,socket.SOCK_SEQPACKET) as sock:
                start=time.perf_counter_ns()
                sock.connect(str(root/(label+".s")))
                ctimes.append((time.perf_counter_ns()-start)/1e3)
        with socket.socket(socket.AF_UNIX,socket.SOCK_SEQPACKET) as sock:
            sock.connect(str(root/(label+".s")))
            times=[]
            for i in range(500):
                request=header(3,i)+payload
                start=time.perf_counter_ns()
                sock.sendall(request)
                reply=sock.recv(32)
                times.append((time.perf_counter_ns()-start)/1e3)
                assert reply[4] == 0
            print("rt median us",median(times[10:]),"connect median us",median(ctimes),flush=True)
        os.close(fd)
finally:
    for child, endpoint in agents:
        try:
            subprocess.run([ctrl,"--flush",endpoint],check=True)
            child.wait(timeout=5)
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
