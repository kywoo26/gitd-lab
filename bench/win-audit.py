"""Check the actual Windows comparisons in both CI test invocations, on the same runner."""
from pathlib import Path
from collections import Counter
import hashlib, os, re, shutil, subprocess as sp, sys

root=Path.cwd()
suite=sys.argv[1]
tmp=root/'.scratch'/'t'
tmp.mkdir(exist_ok=True,parents=True)
os.environ.update(CARGO_TARGET_DIR=str(root/'target'),TMP=str(tmp),TEMP=str(tmp),TMPDIR=str(tmp))
repo=root/'.scratch'/'code'
repo.mkdir(exist_ok=True)
sp.run(['tar','-xf','-','-C',str(repo)],input=sp.check_output(['git','archive','fd0621e']),check=True)
os.chdir(repo)
path=Path('crates/gitd/tests/status_states.rs')
scope={}
exec(compile(Path('bench/test-inventory.py').read_text(encoding='utf-8'),'inventory','exec'),scope)
source=path.read_text(encoding='utf-8')
anchor="    let mut rng = Rng::new(seed);\n    lab.fresh();"
assert source.count(anchor)==1
path.write_text(source.replace(anchor,anchor.splitlines()[0]+'\n'+scope['SCHEDULE']),encoding='utf-8')
path=Path('crates/gitd/tests/config_values.rs')
src=path.read_text(encoding='utf-8')
anchor="        let request = Request {"
assert src.count(anchor)==1
stamp=scope['INDEX_TIME'].replace("std::fs::File::open(", "std::fs::OpenOptions::new().write(true).open(")
path.write_text(src.replace(anchor,stamp+anchor),encoding='utf-8')
def details():
    def git(*args):
        return sp.check_output([shutil.which("git"),*args])
    version=git('--version')
    execdir=git('--exec-path')
    print('GIT',shutil.which('git'),version,execdir,flush=True)
    return version,execdir,git('config','--show-origin','--null','--list')
normal=details()
real=Path(normal[1].decode().strip()).parents[1]/'bin'/'git.exe'
assert real.is_file()
if suite=='gitc':sp.run(['cargo','build','--locked','-p','gitd'],check=True)
def run(suffix,extra):
    records=repo/suffix
    records.mkdir()
    command=['cargo','nextest','run','--locked','-p',suite,'--retries','0','--no-tests','fail','--status-level','fail','--show-progress','none']
    env=dict(os.environ,GITD_COMPARISONS=str(records))
    if extra:
        env['CROSS_SECOND']='1'
        if extra=='config':
            command.extend(['--test','config_values'])
        else:
            command.append('generated_states_match_git_or_fall_back')
    sp.run(command,env=env,check=True)
    rows=Counter()
    for f in records.iterdir():
        for line in f.read_text(encoding='utf-8').splitlines():
            for parent in (repo/'.scratch',tmp):
                line=re.sub(re.escape(parent.as_posix())+r"/\.tmp[A-Za-z0-9]{6}\b",'<temp>',line)
                prefix=str(parent).replace('\\','\\\\')+'\\\\'
                line=re.sub(re.escape(prefix)+r'\.tmp[A-Za-z0-9]{6}\b','<temp>',line)
            rows[line]+=1
    assert rows
    print('ROWS',suffix,len(rows),sum(rows.values()),hashlib.sha256(repr(sorted(rows.items())).encode()).hexdigest(),flush=True)
    return rows
def compare(prefix):
    listed=sp.check_output(['cargo','nextest','list','--locked','-p',suite,'--message-format','json'])
    import json
    data=json.loads(listed)
    names={(b,n,c['ignored']) for b,info in data['rust-suites'].items() for n,c in info['testcases'].items()}
    print('NAMES',prefix,len(names),flush=True)
    rows=run(prefix,False)
    if suite=='gitd':
        rows.update({'cross '+k:v for k,v in run(prefix+'-cross',True).items()})
        rows.update({'config-cross '+k:v for k,v in run(prefix+'-config','config').items()})
    return names,rows
before,a=compare("launcher")
os.environ['PATH']=str(real.parent)+os.pathsep+os.environ['PATH']
assert details()==normal
after,b=compare("direct")
assert before==after
for tag,delta in [('missing',a-b),('extra',b-a)]:
    print(tag,sum(delta.values()),flush=True)
    for row,n in list(delta.items())[:50]: print(tag,n,row[:420],flush=True)
assert a==b
