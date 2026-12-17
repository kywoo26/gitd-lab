"""Per-runner measurements for #213. Exercise the original unsplit Windows jobs."""
import shutil, json, os, re, subprocess as sp, sys, time
from pathlib import Path

group, *revs = sys.argv[1:]
root=Path.cwd()
tmp=(root/'.scratch/t')
tmp.mkdir(parents=True, exist_ok=True)
# The CI test for a second Unix account needs the runner's usual temp parent.
if os.name=="nt" or not os.getenv("GITHUB_ACTIONS"):
    os.environ.update(TMPDIR=str(tmp), TMP=str(tmp), TEMP=str(tmp))
os.environ['CARGO_TARGET_DIR']=str(root/'target')
def run(args, **kw):
    start=time.monotonic()
    print('START', ' '.join(args),flush=True)
    result=sp.run(args, check=True, **kw)
    print('WALL', ' '.join(args), round(time.monotonic()-start,3),flush=True)
    return result
def cargo(*args, **kw):
    return run(['cargo',*args],**kw)
opts={'gitc':['-p','gitc'], 'gitd':['-p','gitd'], 'workspace':['--workspace','--exclude','gitc','--exclude','gitd'], 'ubuntu':['--workspace']}
nextest=['nextest','run','--locked','--status-level','pass','--show-progress','none','--final-status-level','fail','--no-fail-fast','--retries','0','--no-tests','fail']
print("GIT_EXE",shutil.which("git"),flush=True)
run(['git','--version'])
run(['git','--exec-path'])
run(['rustc','-Vv'])
print('CPU',os.cpu_count(),flush=True)
for i,rev in enumerate(revs):
    src=root/'.scratch'/('src-'+rev)
    print('SOURCE',rev,'round',i,flush=True)
    if not (src/"Cargo.toml").exists():
        src.mkdir(exist_ok=True)
        sp.run(['tar','-xf','-','-C',str(src)],input=sp.check_output(['git','archive',rev]),check=True)
    assert (src/"Cargo.toml").is_file()
    os.chdir(src)
    if group=='count':
        run([sys.executable,str(root/'bench/count213.py')])
        os.chdir(root)
        continue
    args=opts[group]
    if group=='gitc':
        cargo('build','--locked','-p','gitd')
    if group=='workspace' and i==0:
        cargo('xtask','fmt-check')
        cargo('xtask','lint')
        cargo('xtask','hack')
    messages=cargo('test','--locked',*args,'--no-run','--message-format=json',stdout=sp.PIPE).stdout
    tests=[]
    for line in messages.splitlines():
        a=json.loads(line)
        if a['reason']=='compiler-artifact' and a['profile']['test'] and a['executable']:
            tests.append(a)
    if group=='gitc':
        start=time.monotonic()
        for a in sorted(tests,key=lambda a:a['target']['name']):
            n=a['target']['name']
            print('BINARY',n,flush=True)
            t=time.monotonic()
            run([a['executable'],'-Z','unstable-options','--report-time'],cwd='crates/gitc',env=dict(os.environ,RUSTC_BOOTSTRAP='1'))
            print('BINWALL',n,round(time.monotonic()-t,3),flush=True)
        print('GITCWALL',round(time.monotonic()-start,3),flush=True)
    else:
        cargo(*nextest,*args)
        cargo('test','--locked','--doc',*args)
    os.chdir(root)
if 'LINK_COST' in os.environ and group!='count':
    assert (src/"Cargo.toml").is_file()
    os.chdir(src)
    for a in tests:
        t=a['target']
        kind=t['kind'][0]
        if kind not in ["test","lib","bin","cdylib"]:continue
        spec=['--lib'] if kind in ["lib","cdylib"] else ['--'+kind,t['name']]
        pkg=Path(a['manifest_path']).parent.name
        result=cargo('rustc','--locked','--profile','test','-p',pkg,*spec,'--','-Ztime-passes',env=dict(os.environ,RUSTC_BOOTSTRAP='1'),stdout=sp.PIPE,stderr=sp.STDOUT)
        for line in result.stdout.decode(errors='replace').splitlines():
            if re.search(r'(run_linker|\btotal)$',line):print('RUSTC',pkg,t['name'],line,flush=True)
