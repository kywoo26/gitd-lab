// What each fallback call still needs. `rewrite` turns a call into one that gitd
// answers today by undoing one piece at a time: an option, a placeholder, a
// command or a condition. The pieces it undid are what the call needs. Nothing
// here decides a route: fallback-ranking.mjs asks `gitd explain` whether the
// rewritten call is native, and whether leaving out any one piece keeps it a
// fallback.

const known = {
  log: /^%(?:[HPsBDn%]|a[NEt]|ct|x00)$/,
  ref: /^%(?:00|\((?:refname|refname:short|symref|symref:short|HEAD|\*?objectname|upstream:(?:short|track|remotename|remoteref))\))$/,
};
const logField = /%(?:x[0-9a-fA-F]{2}|\([^)]*\)|G.|g.|a.|c.|.)/g;
const refField = /%\([^)]*\)|%[0-9a-fA-F]{2}|[^%]+/g;

// Pieces left to git on purpose, with the reason the report prints.
export const excluded = {
  '패치 본문': '패치 문맥과 hunk 선택이 git의 diff 구현과 바이트로 같아야 한다. #110에서 git에 남기기로 했다',
  '사람용 글자 출력': 'DESIGN "하지 않는 것": 사람용 출력(기본 log/show, `branch -v`, `--stat`, `tag -n`)의 재구현',
  '없는 경로나 객체': 'git도 오류로 끝난다. 오류 문장은 git이 내도록 넘기는 것이 계약이다',
  'cat-file --batch 계열': '한 프로세스가 stdin으로 여러 객체를 받아 호출당 비용이 이미 나뉜다. #110에서 git에 남기기로 했다',
};

const fields = (kind, text) => text.split(' ').map(name => `${kind} ${name}`);
const refs = text => text.split(' ').map(name => `ref %(${name})`);

// Pieces that make sense as one change, in the order the ranking recommends.
export const bundles = {
  '앞의 -c 설정': ['앞의 -c <키>=<값>'],
  '저장소 위치': fields('rev-parse', '--git-dir --git-common-dir --show-superproject-working-tree --is-inside-work-tree --is-bare-repository --show-cdup --show-prefix --path-format=absolute'),
  '커밋 확인과 심볼릭 ref': ['rev-parse --verify [-q]', '<리비전>^{commit}', '--end-of-options', 'symbolic-ref (--short 없이)',
    'symbolic-ref (-q 없이)', 'symbolic-ref refs/remotes/<원격>/HEAD', 'branch --show-current'],
  '공통 조상과 개수': ['merge-base A B', 'merge-base --', 'rev-list --left-right --count A...B', 'rev-list --left-right A...B',
    'rev-list A..B (ID만)', 'rev-list --max-parents=0', '--end-of-options'],
  'worktree list': ['worktree list --porcelain'],
  'status 표기': ['status (-u 값 없이)', ...fields('status', '-s --null --find-renames --no-renames --no-ahead-behind --ignore-submodules=all --'),
    'status -b (v1)', 'status -- <경로>'],
  'config 조회': fields('config', '-z --local --get-all --get-regexp -l --show-origin <키>'),
  'remote 목록': ['remote', 'remote -v', 'remote get-url', 'ls-remote --get-url'],
  'reflog와 stash 목록': ['stash list', 'reflog [show]', 'log -g (reflog 순회)', 'log 출력을 안 바꾸는 옵션', 'log %xNN(%x00 밖)',
    'log --pretty=oneline', 'log --grep-reflog', ...fields('log', '%gd %gD %gs %T')],
  'ref의 커밋 필드와 정렬': ['ref 포맷의 글자와 %xx', 'for-each-ref --sort',
    ...refs('parent authorname subject contents:subject committerdate:unix upstream refname:lstrip=2')],
  '객체와 경로 표기': ['cat-file -s <객체 ID>', 'cat-file -e <리비전>^{tree}', 'ls-tree -l <리비전> -- <경로>', 'ls-files --others (끝의 -- 없이)',
    '경로의 :(literal)', 'show <리비전>:./<경로>', 'show <리비전>:<경로> --', 'submodule status --'],
  'upstream 이름': ['<브랜치>@{upstream}', ...fields('rev-parse', '--abbrev-ref --symbolic-full-name --revs-only')],
  '두 커밋의 파일 목록': ['diff A B (두 커밋)', 'diff A...B (공통 조상 기준)', 'diff --raw', 'diff 이름 목록과 무관한 옵션', 'stash show',
    'diff --diff-filter (리비전 비교)', 'diff 이름 바꿈 탐지(-M)', 'diff -- <경로>', 'diff-index', 'diff-tree'],
  'ref의 나머지 필드와 tag': ['branch -l --format', 'tag -l', 'show-ref', ...refs('push push:track worktreepath upstream:trackshort committerdate:iso8601'),
    ...refs('authordate:iso8601 creatordate:iso8601 creatordate:unix contents:body objecttype taggername taggeremail:trim ahead-behind:<ref>')],
  '줄 수': ['줄 수(--numstat/--shortstat)', 'diff 인덱스와 작업 트리', 'diff --cached (HEAD 생략)'],
  '커밋 한 건의 필드': ['show <커밋>', 'log <커밋> 뒤의 옵션', 'log -1 <커밋> (끝의 -- 없이)', 'log <시작 커밋>', 'log -- (경로 없이)',
    'log --decorate=full', ...fields('log', '%b %an %ae %cN %cE %cn %ce')],
  '-C 디렉터리': ['-C <디렉터리>'],
  '날짜와 줄인 ID': ['log --date=<형식>', ...fields('log', '%h %ad %aI %cd %m %(trailers:unfold,only)')],
  '그래프 순회': ['log 여러 ref에서 시작', 'log 개수 제한 없음', 'log --topo-order', 'log --date-order', 'rev-list --reverse', 'rev-list --oneline'],
  '커밋별 파일과 이력': ['log 커밋별 파일 목록(--raw/--name-status)', 'log 빈 포맷', 'log 이름 바꿈 탐지(-M/-C)',
    'log 병합 커밋의 첫 부모(-m/--first-parent)', 'log --follow', 'log -- <경로>'],
  'blame': ['blame'],
  'check-ignore와 stdin': ['check-ignore', 'stdin 입력'],
};

export function rewrite(argv, input, skip) {
  const pieces = new Set();
  // Record a piece; false when this run must leave it in place.
  const undo = piece => { pieces.add(piece); return piece !== skip; };
  const drop = (args, match, piece) => args.filter(arg => !(match(arg) && undo(piece)));
  const dropIn = (args, list, name) => drop(args, arg => list.includes(arg), name);

  const globals = [];
  let i = 0;
  for (; argv[i]?.startsWith('-'); i++) {
    if (argv[i] === '-C') {
      if (undo('-C <디렉터리>')) i++; else globals.push(argv[i], argv[++i]);
    } else if (argv[i] === '-c') {
      const setting = argv[++i];
      const keep = /^core\.quotepath=(?:true|false)$/i.test(setting) || setting === 'i18n.logOutputEncoding=UTF-8';
      if (keep || !undo('앞의 -c <키>=<값>')) globals.push('-c', setting);
    } else globals.push(argv[i]);
  }
  let command = argv[i];
  let args = argv.slice(i + 1);

  if (input !== undefined && undo('stdin 입력')) args = args.filter(arg => arg !== '--stdin');

  // Commands that are another command's output under a different name.
  const become = (piece, name, next) => {
    if (undo(piece)) { command = name; args = next(); }
  };
  const path = 'docs/readme.txt';
  const answered = piece => become(piece, 'rev-parse', () => {
    // Only log and show take the encoding.
    const at = globals.indexOf('i18n.logOutputEncoding=UTF-8');
    if (at > 0) globals.splice(at - 1, 2);
    return ['HEAD'];
  });
  if (command === 'stash' && args[0] === 'list') {
    become('stash list', 'log', () => ['-g', ...args.slice(1), 'refs/stash', '--']);
  } else if (command === 'stash') {
    become('stash show', 'diff', () => ['main', 'topic', ...args.slice(2).filter(arg => !/^--(?:format|no-show)/.test(arg))]);
  } else if (command === 'reflog') {
    become('reflog [show]', 'log', () => ['-g', ...args.filter(arg => arg !== 'show')]);
  } else if (command === 'diff-index') {
    become('diff-index', 'diff', () => args);
  } else if (command === 'diff-tree') {
    become('diff-tree', 'diff', () => [...args.filter(arg => arg !== '-r'), ...(args.includes('--raw') ? [] : ['--raw'])]);
  } else if (command === 'branch') {
    if (args.includes('--show-current')) answered('branch --show-current');
    else if (args.some(arg => arg.startsWith('--format='))) {
      become('branch -l --format', 'for-each-ref', () => args.filter(arg => arg.startsWith('--format=')).concat('refs/heads'));
    } else answered('사람용 글자 출력');
  } else if (command === 'tag') {
    if (args.includes('-n')) answered('사람용 글자 출력');
    else if (args.length > 1) become('tag -l', 'for-each-ref', () => args.slice(1).concat('refs/tags'));
    else answered('tag -l');
  } else if (command === 'remote') answered(['remote', ...args.slice(0, 1)].join(' '));
  else if (command === 'worktree') answered('worktree list --porcelain');
  else if (command === 'ls-remote') answered('ls-remote --get-url');
  else if (['check-ignore', 'blame', 'show-ref'].includes(command)) answered(command);

  if (command === 'show' && !args.some(arg => arg.includes(':') && !arg.startsWith('-'))) {
    if (!args.some(arg => /^--(?:format|pretty)=(?!fuller)/.test(arg))) answered('사람용 글자 출력');
    else if (!args.some(arg => /^(?:-s|--no-patch|--raw|--numstat)$/.test(arg))) answered('패치 본문');
    else become('show <커밋>', 'log', () => ['-n1', ...args.filter(arg => arg !== '-s' && arg !== '--no-patch')]);
  }

  // Options and revisions, per command.
  if (['rev-parse', 'rev-list'].includes(command)) args = dropIn(args, ['--end-of-options'], '--end-of-options');
  if (command === 'rev-parse') {
    for (const name of ['--git-dir', '--git-common-dir', '--show-superproject-working-tree', '--show-cdup', '--show-prefix',
      '--is-inside-work-tree', '--is-bare-repository', '--path-format=absolute', '--abbrev-ref', '--symbolic-full-name', '--revs-only']) {
      args = dropIn(args, [name], `rev-parse ${name}`);
    }
    args = dropIn(args, ['--verify', '-q', '--quiet'], 'rev-parse --verify [-q]');
    args = args.map(arg => arg.endsWith('^{commit}') && undo('<리비전>^{commit}') ? 'HEAD' : arg);
    args = args.map(arg => /@\{u(?:pstream)?\}$/.test(arg) && undo('<브랜치>@{upstream}') ? 'HEAD' : arg);
    if (!args.length) args = ['HEAD'];
  } else if (command === 'symbolic-ref') {
    if (args.some(arg => arg.startsWith('refs/')) && undo('symbolic-ref refs/remotes/<원격>/HEAD')) {
      args = args.map(arg => arg.startsWith('refs/') ? 'HEAD' : arg);
    }
    if (!args.includes('--short') && undo('symbolic-ref (--short 없이)')) args = ['--short', ...args];
    if (!args.some(arg => arg === '-q' || arg === '--quiet') && undo('symbolic-ref (-q 없이)')) args = ['-q', ...args];
  } else if (command === 'merge-base' && args[0] !== '--is-ancestor') {
    args = dropIn(args, ['--'], 'merge-base --');
    if (undo('merge-base A B')) args = ['--is-ancestor', ...args];
  } else if (command === 'rev-list') {
    args = dropIn(args, ['--reverse'], 'rev-list --reverse');
    if (args.includes('--oneline')) {
      args = dropIn(args, ['--oneline', '--no-abbrev-commit'], 'rev-list --oneline');
    }
    if (args.includes('--left-right')) {
      const piece = args.includes('--count') ? 'rev-list --left-right --count A...B' : 'rev-list --left-right A...B';
      if (undo(piece)) args = args.filter(arg => arg.startsWith('--end')).concat('--count', 'main..topic');
    } else if (args.some(arg => arg.startsWith('--max-parents')) && undo('rev-list --max-parents=0')) {
      args = ['--count', 'main..topic'];
    } else if (!args.includes('--count') && !args.includes('--parents') && undo('rev-list A..B (ID만)')) {
      args = ['--parents', ...args];
    }
  } else if (command === 'cat-file') {
    if (args[0].startsWith('--batch')) answered('cat-file --batch 계열');
    else if (args[0] === '-s' && /^[0-9a-f]{40}$/.test(args[1]) && undo('cat-file -s <객체 ID>')) args = ['-s', `HEAD:${path}`];
    else if (args[1].endsWith('^{tree}') && undo('cat-file -e <리비전>^{tree}')) args = ['-e', 'HEAD^{commit}'];
  } else if (command === 'ls-tree') {
    if (args[0].startsWith('-l') && undo('ls-tree -l <리비전> -- <경로>')) args = ['-r', '--name-only', '-z', 'HEAD'];
  } else if (command === 'ls-files') {
    args = args.map(arg => arg.startsWith(':(literal)') && undo('경로의 :(literal)') ? arg.slice(10) : arg);
    if (args.includes('--others') && !args.includes('--') && undo('ls-files --others (끝의 -- 없이)')) args = [...args, '--'];
  } else if (command === 'submodule') {
    args = dropIn(args, ['--'], 'submodule status --');
  } else if (command === 'show') {
    args = args.map(arg => arg.includes(':./') && undo('show <리비전>:./<경로>') ? `HEAD:${path}` : arg);
    args = dropIn(args, ['--'], 'show <리비전>:<경로> --');
  } else if (command === 'config' && args[0] !== '--get') {
    const has = (...names) => args.some(arg => names.includes(arg));
    let ok = true;
    if (has('-z', '--null')) ok = undo('config -z') && ok;
    if (has('--local')) ok = undo('config --local') && ok;
    if (has('--show-origin')) ok = undo('config --show-origin') && ok;
    if (has('--get-all')) ok = undo('config --get-all') && ok;
    else if (has('--get-regexp')) ok = undo('config --get-regexp') && ok;
    else if (has('-l', '--list')) ok = undo('config -l') && ok;
    else if (!has('--get')) ok = undo('config <키>') && ok;
    if (ok) args = ['--get', 'user.name'];
  } else if (command === 'status') args = status(args);
  else if (command === 'for-each-ref') args = forEachRef(args);
  else if (command === 'log') args = log(args);
  else if (command === 'diff') args = diff(args);

  return { argv: [...globals, command, ...args], pieces: [...pieces] };

  function status(args) {
    args = args.map(arg => arg === '--null' && undo('status --null') ? '-z' : arg);
    const v2 = args.some(arg => /^--porcelain=v?2$/.test(arg));
    args = args.map(arg => (arg === '-s' || arg === '--short') && undo('status -s') ? '--porcelain' : arg);
    if (!v2) args = dropIn(args, ['-b', '--branch'], 'status -b (v1)');
    args = args.map(arg => arg === '-u' && undo('status (-u 값 없이)') ? '-uall' : arg);
    args = drop(args, arg => arg.startsWith('--find-renames'), 'status --find-renames');
    args = dropIn(args, ['--no-renames'], 'status --no-renames');
    args = dropIn(args, ['--no-ahead-behind'], 'status --no-ahead-behind');
    args = dropIn(args, ['--ignore-submodules=all'], 'status --ignore-submodules=all');
    const end = args.indexOf('--');
    if (end >= 0 && undo(args.length > end + 1 ? 'status -- <경로>' : 'status --')) args = args.slice(0, end);
    return args;
  }

  function forEachRef(args) {
    const format = text => (text.match(refField) ?? []).map(field => {
      if (known.ref.test(field)) return field;
      const piece = field.startsWith('%(') ? `ref ${field.replace('(*', '(').replace(/:refs\/.*\)/, ':<ref>)')}` : 'ref 포맷의 글자와 %xx';
      return undo(piece) ? (field.startsWith('%(') ? '%(refname)' : '%00') : field;
    }).join('');
    const out = [];
    for (let i = 0; i < args.length; i++) {
      if (args[i].startsWith('--sort')) {
        const width = args[i] === '--sort' ? 2 : 1;
        if (!undo('for-each-ref --sort')) out.push(...args.slice(i, i + width));
        i += width - 1;
      } else if (args[i] === '--format') out.push(args[i], format(args[++i]));
      else if (args[i].startsWith('--format=')) out.push(`--format=${format(args[i].slice(9))}`);
      else out.push(args[i]);
    }
    return out;
  }

  function log(args) {
    const pretty = args.find(arg => /^--(?:format|pretty)=/.test(arg));
    if (!pretty || pretty === '--pretty=fuller' || args.includes('--show-signature')) {
      return undo('사람용 글자 출력') ? ['-n1', '--format=%H'] : args;
    }
    const files = args.some(arg => /^--(?:raw|name-status|numstat|shortstat)$/.test(arg));
    // The reflog names its own start and end.
    if (args.includes('-g') && undo('log -g (reflog 순회)')) args = ['-n1', ...args.filter(arg => /^-(?!-$|g$|n|-max-count)/.test(arg))];
    args = drop(args, arg => arg.startsWith('--grep-reflog='), 'log --grep-reflog');
    args = args.map(arg => arg === '--pretty=oneline' && undo('log --pretty=oneline') ? '--format=%H' : arg);
    args = args.map(arg => /^--(?:format|pretty)=/.test(arg) ? logFormat(arg) : arg);
    args = dropIn(args, ['--no-show-signature', '--no-color', '--no-abbrev-commit', '--abbrev=40', '--no-abbrev', '--oneline',
      '--use-mailmap', '--no-min-parents', '--decorate=no', ...(files ? [] : ['-M'])], 'log 출력을 안 바꾸는 옵션');
    args = dropIn(args, ['--decorate=full'], 'log --decorate=full');
    args = drop(args, arg => arg.startsWith('--date='), 'log --date=<형식>');
    args = dropIn(args, ['--topo-order'], 'log --topo-order');
    args = dropIn(args, ['--date-order'], 'log --date-order');
    const many = ['--branches', '--remotes', '--tags', '--all', '--ignore-missing'];
    if (args.some(arg => many.includes(arg)) && undo('log 여러 ref에서 시작')) {
      args = args.filter(arg => !many.includes(arg) && arg !== 'HEAD' && arg !== '--');
    }
    args = args.map(arg => arg.endsWith('^{commit}') && undo('<리비전>^{commit}') ? 'topic' : arg);
    args = dropIn(args, ['--raw', '--name-status', '--no-renames'], 'log 커밋별 파일 목록(--raw/--name-status)');
    args = dropIn(args, ['--numstat', '--shortstat'], '줄 수(--numstat/--shortstat)');
    args = dropIn(args, ['-M', '-C'], 'log 이름 바꿈 탐지(-M/-C)');
    args = dropIn(args, ['-m', '--first-parent', '--diff-merges=first-parent'], 'log 병합 커밋의 첫 부모(-m/--first-parent)');
    args = dropIn(args, ['--follow'], 'log --follow');
    let end = args.indexOf('--');
    if (end >= 0 && end < args.length - 1 && undo('log -- <경로>')) args = args.slice(0, end);
    end = args.indexOf('--');
    const options = end < 0 ? args : args.slice(0, end);
    if (options.some(arg => arg.includes('..') && !arg.startsWith('-'))) return args;
    const rev = options.find((arg, i) => !arg.startsWith('-') && options[i - 1] !== '-n');
    const last = end === args.length - 1;
    if (!options.some(arg => /^(?:-n|-\d|--max-count=)/.test(arg)) && undo('log 개수 제한 없음')) args = ['-n1', ...args];
    if (rev && !options.some(arg => /^(?:-n1|-1|--max-count=1)$/.test(arg))) {
      if (undo('log <시작 커밋>')) args = args.filter(arg => arg !== rev && arg !== '--');
    } else if (rev) {
      if (options.at(-1) !== rev && undo('log <커밋> 뒤의 옵션')) args = [...options.filter(arg => arg !== rev), rev, ...args.slice(options.length)];
      if (end < 0 && undo('log -1 <커밋> (끝의 -- 없이)')) args = [...args, '--'];
    } else if (last) args = dropIn(args, ['--'], 'log -- (경로 없이)');
    return args;
  }

  function logFormat(arg) {
    const start = arg.indexOf('=') + 1;
    const prefix = /^t?format:/.exec(arg.slice(start))?.[0] ?? '';
    const text = arg.slice(start + prefix.length);
    if (!text) return undo('log 빈 포맷') ? '--format=%H' : arg;
    return arg.slice(0, start) + prefix + text.replace(logField, field => {
      if (known.log.test(field)) return field;
      return undo(field.startsWith('%x') ? 'log %xNN(%x00 밖)' : `log ${field}`) ? '%H' : field;
    });
  }

  function diff(args) {
    if (args.some(arg => arg.startsWith('--stat'))) return undo('사람용 글자 출력') ? ['--name-only', 'HEAD'] : args;
    if (!args.some(arg => /^--(?:raw|name-status|name-only|numstat|shortstat)$/.test(arg))) {
      return undo('패치 본문') ? ['--name-only', 'HEAD'] : args;
    }
    if (args.join(' ') === '--name-status -z --diff-filter=ADMR --') return args;
    const lines = '줄 수(--numstat/--shortstat)';
    const raw = 'diff --raw';
    const names = args.some(arg => arg === '--name-status' || arg === '--name-only');
    args = dropIn(args, ['--no-ext-diff', '--submodule', '--summary'], 'diff 이름 목록과 무관한 옵션');
    args = drop(args, arg => arg === '--raw' || arg.startsWith('--abbrev='), raw);
    args = dropIn(args, ['--numstat', '--shortstat'], lines);
    if (!names && (pieces.has(raw) || pieces.has(lines))) args = ['--name-status', ...args];
    args = drop(args, arg => arg.startsWith('--diff-filter='), 'diff --diff-filter (리비전 비교)');
    args = drop(args, arg => arg === '-M' || arg.startsWith('--find-renames'), 'diff 이름 바꿈 탐지(-M)');
    const end = args.indexOf('--');
    if (end >= 0 && end < args.length - 1 && undo('diff -- <경로>')) args = args.slice(0, end + 1);
    if (args.includes('--merge-base')) args = dropIn(args, ['--merge-base'], 'diff A...B (공통 조상 기준)');
    const three = args.findIndex(arg => arg.includes('...'));
    if (three >= 0 && undo('diff A...B (공통 조상 기준)')) args = args.with(three, args[three].replace('...', '..'));
    const two = args.findIndex(arg => /[^.]\.\.[^.]/.test(arg));
    if (two >= 0 && undo('diff A B (두 커밋)')) args = args.with(two, 'main');
    const revs = args.filter((arg, i) => !arg.startsWith('-') && !(args.indexOf('--') >= 0 && i > args.indexOf('--')));
    if (revs.length === 2 && undo('diff A B (두 커밋)')) args = args.filter(arg => arg !== revs[1]);
    if (!revs.length && undo(args.includes('--cached') ? 'diff --cached (HEAD 생략)' : 'diff 인덱스와 작업 트리')) {
      args = args.includes('--') ? args.toSpliced(args.indexOf('--'), 0, 'HEAD') : [...args, 'HEAD'];
    }
    return args;
  }
}
