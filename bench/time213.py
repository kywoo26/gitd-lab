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
if len(set(revs))>1 and (root/'target').exists():
    shutil.copytree(root/'target',root/'target-b',symlinks=True)
for i,rev in enumerate(revs):
    os.environ['CARGO_TARGET_DIR']=str(root/('target' if rev==revs[0] else 'target-b'))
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
        cargo("test","--locked",*args)
        print('GITCWALL',round(time.monotonic()-start,3),flush=True)
    else:
        cargo(*nextest,*args)
        cargo('test','--locked','--doc',*args)
    os.chdir(root)
