"""Run against a throwaway source copy. Timings come from a separate clean build."""
from pathlib import Path
import os, re, subprocess, sys, collections
D=Path('.scratch/count').absolute()
D.mkdir(parents=True,exist_ok=True)
trait=r'''
fn fingerprint(s:&str)->u64 {use std::hash::{Hash,Hasher}; let mut h=std::hash::DefaultHasher::new();s.hash(&mut h);h.finish()}
trait CountSpawn {
    fn counted(&mut self, source: &str) -> &mut Self;
}
impl CountSpawn for std::process::Command {
    fn counted(&mut self, source:&str) -> &mut Self {
        use std::io::Write as _;
        let root = std::path::Path::new(env!("COST_PATH"));
        let exe=std::env::current_exe().unwrap();
        let bin=exe.file_stem().unwrap().to_string_lossy();
        let who=std::env::var("LAB_COST_GROUP").unwrap_or_else(|_| {
            let test=std::env::args().skip(1).find(|a| !a.starts_with('-')).unwrap_or_default();
            let target=bin.rsplit_once('-').map_or(&*bin, |(s,_)|s);
            format!("{target}\t{test}")
        });
        let prog=std::path::Path::new(self.get_program()).file_stem().unwrap().to_string_lossy().to_string();
        if matches!(&*prog, "gitc" | "gitd" | "gitd-probe" | "gitd-bench" | "xtask") {
            self.env("LAB_COST_GROUP",&who);
        }
        if prog=="git" {
            let path=root.join(format!("{}-{}.git",std::process::id(),fingerprint(&who)));
            self.env("GIT_TRACE2",&path);
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(path.with_extension("calls")).unwrap();
            let args=self.get_args().map(|x|x.to_string_lossy()).collect::<Vec<_>>();
            let first=args.iter().find(|s| !s.starts_with('-')).map_or("-",|s|s.as_ref());
            out.write_all(format!("{who}\tgit\t{source}\t{first:?}\n").as_bytes()).unwrap();
        }
        self
    }
}
'''
start=r'''
        fn fingerprint(s:&str)->u64 {use std::hash::{Hash,Hasher}; let mut h=std::hash::DefaultHasher::new();s.hash(&mut h);h.finish()}
        if let Ok(who)=std::env::var("LAB_COST_GROUP") {
            use std::io::Write as _;
            let root = std::path::Path::new(env!("COST_PATH"));
            let mut file=std::fs::OpenOptions::new().create(true).append(true).open(root.join(format!("{}-{}.calls",std::process::id(),fingerprint(&who)))).unwrap();
            file.write_all(format!("{who}\t{}\tentry\t-\n",env!("CARGO_PKG_NAME")).as_bytes()).unwrap();
        }
'''
if 'report' not in sys.argv:
    for path in [*Path('crates').rglob('*.rs'),*Path('xtask').rglob('*.rs')]:
        if os.name=="nt" and path.name in ("rule_steps.rs","object_expressions.rs"):
            continue  # process calls in these two files are cfg(unix)
        s=t=path.read_text(encoding="utf-8")
        if path.as_posix() in ('crates/gitc/src/main.rs','crates/gitd/src/main.rs'):
            t=re.sub(r'fn main\(\).*?\{',lambda m:m[0]+start,t,count=1)
        if path.as_posix()=='crates/gitd/src/git.rs':
            t=t.replace('let mut git = CommandWrap::from(git);','git.counted(file!()); let mut git = CommandWrap::from(git);')
            t=t.replace('null()).spawn()', 'null()).counted(file!()).spawn()') + trait
        elif '/tests/' in path.as_posix() or path.parts[1] in ['testkit','gitc','gitd-probe','gitd-bench'] or path.parts[0]=='xtask':
            changed=re.sub(r'\.(output|spawn|exec|status)\(\)',r'.counted(file!()).\1()',t)
            if t!=changed:
                t=changed+trait
        if s!=t: path.write_text(t,encoding="utf-8")
    cmd=['cargo','nextest','run','--locked','--workspace','--retries','0','--no-tests','fail','--no-fail-fast','--status-level','fail','--show-progress','none']
    if os.name == "nt":
        # Only count here. Leave headroom for the additional trace I/O.
        cmd.extend(['--test-threads','2'])
    subprocess.run(cmd,check=True,env=dict(os.environ,COST_PATH=str(D)))
groups=collections.defaultdict(collections.Counter)
for p in D.glob('*.calls'):
    ids=set()
    for line in p.read_text(encoding="utf-8").splitlines():
        bin,name,proc,site,arg=line.split('\t',4)
        ids.add((bin,name))
        groups[bin,name][proc]+=1
    trace=p.with_suffix('.git')
    if trace.exists():
        assert len(ids)==1,ids
        ct=groups[bin,name]
        for line in trace.open('rb'):
            if re.search(rb'\.c:\d+\s+version [0-9]',line):ct['trace']+=1
            if b' cmd_name ' in line:ct['cmd:'+line.split(b' cmd_name ')[-1].split(b' ')[0].decode(errors='replace')]+=1
for (b,n),c in sorted(groups.items()):
    print('COUNT',b,n,*[c[k] for k in ['git','gitc','gitd','trace']],*(f'{k[4:]}={v}' for k,v in c.most_common() if k.startswith('cmd:') and v>10))
