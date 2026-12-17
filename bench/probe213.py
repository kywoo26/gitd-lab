"""Isolate fixture-heavy, per-argv and generated workloads for issue 213."""
import os, pathlib, shutil, subprocess as sp, time
from pathlib import Path
def invoke(*cmd):
    start=time.monotonic()
    print('START',*cmd,flush=True)
    sp.run(cmd,check=True)
    print('WALL',*cmd,round(time.monotonic()-start,3),flush=True)
def git(*args):
    return sp.check_output([shutil.which('git'),*args])
tmp=Path('.scratch/t').absolute()
tmp.mkdir(parents=True,exist_ok=True)
if os.name == 'nt':
    os.environ.update(TMP=str(tmp),TEMP=str(tmp),TMPDIR=str(tmp))
manifest=Path('Cargo.toml')
base=manifest.read_text(encoding='utf-8')
tuned=base+''.join(f'\n[profile.test.package.{p}]\nopt-level = 1\n' for p in ['gitc','gitd','gitd-proto','testkit'])
path=os.environ['PATH']
if os.name == 'nt':
    core=Path(git('--exec-path').decode().strip())
    real=core.parents[1]/'bin'/'git.exe'
    assert real.is_file(),real
    def details():
        print('Git',shutil.which('git'),git('--version'),git('--exec-path'),flush=True)
        return git('--version'),git('--exec-path'),git('config','--show-origin','--list','--null')
    normal=details()
    tests=['tree_diff_option_orders','show::every_spelling_of_every_path_is_git_s_or_left_to_it',
           'submodule_states_match_git','every_value_in_every_place_matches_git_or_falls_back',
           'generated_states_match_git_or_fall_back','every_checked_key_and_value_matches_git_or_falls_back']
    filt=' | '.join('test(='+t+')' for t in tests)
    cases=['-E',filt,'--test-threads','1']
else:
    cases=[]
for i,variant in enumerate(['A','B','B','A']):
    print('ROUND',i,variant,flush=True)
    if os.name=='nt':
        os.environ['PATH']=str(real.parent)+os.pathsep+path if variant=='B' else path
        assert details()==normal, 'Git executable, version, exec path or configuration changed'
    else:
        manifest.write_text(tuned if variant=='B' else base,encoding='utf-8')
    invoke('cargo','test','--locked','--workspace','--no-run','--quiet')
    invoke('cargo','nextest','run','--locked','--workspace','--status-level','pass','--show-progress','none','--retries','0','--no-tests','fail',*cases)
