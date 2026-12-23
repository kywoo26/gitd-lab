// What each fallback call still needs. `rewrite` turns a call into one that gitd
// answers today by undoing one piece at a time: an option, a placeholder, a
// command or a condition. The pieces it undid are what the call needs. Nothing
// here decides a route: fallback-ranking.mjs asks `gitd explain` whether the
// rewritten call is native, and whether leaving out any one piece keeps it a
// fallback.
//
// Every option has to be listed in the table of its command. One that is not
// listed throws, so a call can not lose an argument that nobody counted.

const log = {
  field: /%(?:x[0-9a-fA-F]{2}|\([^)]*\)|G.|g.|a.|c.|.)/g,
  known: /^%(?:[HPsBDn%]|a[NEt]|ct|x00)$/,
};
const ref = {
  field: /%\([^)]*\)|%[0-9a-fA-F]{2}|[^%]+/g,
  known: /^%(?:00|\((?:refname|refname:short|symref|symref:short|HEAD|\*?objectname|upstream:(?:short|track|remotename|remoteref))\))$/,
};

const upstream = /@\{u(?:pstream)?\}(?=$|\.\.)/;

const lead = '앞의 -c <키>=<값>';
const human = '사람용 글자 출력';
const patch = '패치 본문';
const batch = 'cat-file --batch 계열';
const lines = '줄 수(--numstat)';

// Pieces left to git on purpose, with the reason the report prints.
export const excluded = {
  [human]: 'DESIGN "하지 않는 것": 사람용 출력(기본 log/show/blame/reflog, `branch -v`, `--stat`과 그 마지막 줄인 `--shortstat`, `tag -n`)의 재구현',
  [patch]: '패치 문맥과 hunk 선택이 git의 diff 구현과 바이트로 같아야 한다. #110에서 git에 남기기로 했다',
  [batch]: '한 프로세스가 stdin으로 여러 객체를 받아 호출당 비용이 이미 나뉜다. #110에서 git에 남기기로 했다',
  '없는 경로나 객체': 'git도 오류로 끝난다. 오류 문장은 git이 내도록 넘기는 것이 계약이다',
};

const fields = (kind, text) => text.split(' ').map(name => `${kind} ${name}`);
const refs = text => text.split(' ').map(name => `ref %(${name})`);

// Pieces that make sense as one change, in the order the ranking recommends.
export const bundles = {
  '앞의 -c 설정': [lead],
  '저장소 위치': fields('rev-parse', '--git-dir --git-common-dir --show-superproject-working-tree --is-inside-work-tree --is-bare-repository --show-cdup --show-prefix --path-format=absolute'),
  '객체와 경로 표기': ['cat-file -s <객체 ID>', 'cat-file -e <리비전>^{tree}', 'ls-tree -l <리비전> -- <경로>', 'ls-tree <리비전> (한 단계)',
    'ls-files --others (끝의 -- 없이)', 'ls-files --others (-z 없이)', '경로의 :(literal)', 'show <리비전>:./<경로>', 'show <리비전>:<경로> --',
    'submodule status --'],
  '커밋 확인과 심볼릭 ref': ['rev-parse --verify [-q]', 'rev-parse --end-of-options', '<리비전>^{commit}', 'symbolic-ref (--short 없이)',
    'symbolic-ref (-q 없이)', 'symbolic-ref refs/remotes/<원격>/HEAD', 'branch --show-current'],
  '환경 변수 조건': fields('환경 변수', 'GIT_EXEC_PATH GIT_TEST_DISALLOW_ABBREVIATED_OPTIONS'),
  'config 조회': fields('config', '-z --local --get-all --get-regexp --name-only -l --show-origin <키>'),
  '공통 조상과 개수': ['merge-base A B', 'merge-base --', 'rev-list --left-right --count A...B', 'rev-list --left-right A...B',
    'rev-list --count의 끝 --', 'rev-list --end-of-options', 'rev-list A..B (ID만)', 'rev-list A ^B', 'rev-list --max-parents=0 <커밋>'],
  'status 표기와 v1 브랜치 줄': ['status (-u 값 없이)', ...fields('status', '-s --null --find-renames --no-renames --no-ahead-behind --'),
    'status -b (v1)', 'status -- <경로>'],
  'remote 목록': ['remote', 'remote -v', 'remote get-url', 'ls-remote --get-url'],
  'ref의 커밋 필드와 정렬': ['ref 포맷의 글자와 %xx', 'for-each-ref --sort', 'for-each-ref --contains',
    ...refs('parent authorname subject contents:subject committerdate:unix upstream refname:lstrip=2')],
  'worktree list': ['worktree list --porcelain [-z]'],
  '두 커밋의 파일 목록': ['diff A B (두 커밋)', 'diff A...B (공통 조상 기준)', 'diff <빈 트리>', 'diff --raw', 'diff --raw의 전체 객체 ID',
    'diff 이름 목록과 무관한 옵션', 'diff --end-of-options', 'stash show', 'stash show -u', 'diff --diff-filter (리비전 비교)',
    'diff 이름 바꿈 탐지(-M/-C)', 'diff -- <경로>', 'diff-index', 'diff-tree'],
  '줄 수': [lines, 'diff 인덱스와 작업 트리', 'diff --cached (HEAD 생략)', 'diff --summary', 'diff --ignore-submodules=dirty'],
  '-C 디렉터리': ['-C <디렉터리>'],
  'reflog': ['reflog [show]', 'log -g (reflog 순회)', 'log 출력을 안 바꾸는 옵션', 'log %xNN(%x00 밖)', 'log --pretty=oneline',
    ...fields('log', '%gD %gs %T')],
  'stash list': ['stash list', 'log %gd'],
  'upstream 이름': ['<브랜치>@{upstream}', ...fields('rev-parse', '--abbrev-ref --symbolic-full-name --revs-only')],
  'ref의 나머지 필드와 tag': ['branch -l --format', 'tag -l', 'show-ref', ...refs('push push:track worktreepath upstream:trackshort committerdate:iso8601'),
    ...refs('authordate:iso8601 creatordate:iso8601 creatordate:unix contents:body objecttype taggername taggeremail:trim')],
  '커밋 필드와 로그 표기': ['show <커밋>', 'log <커밋> 뒤의 옵션', 'log -1 <커밋> (끝의 -- 없이)', 'log <시작 커밋>', 'log -- (경로 없이)',
    'log --decorate=full', 'log --skip=<N>', 'log --end-of-options', ...fields('log', '%b %an %ae %cN %cE %cn %ce')],
  '날짜와 줄인 ID': ['log --date=<형식>', ...fields('log', '%h %ad %aI %cd %m %(trailers:unfold,only)')],
  '커밋별 파일과 이력 거르기': ['log 커밋별 파일 목록(--raw/--name-status)', 'log --raw의 전체 객체 ID', 'log 빈 포맷', 'log 이름 바꿈 탐지(-M/-C/--no-renames)',
    'log 병합 커밋의 첫 부모(-m/--first-parent)', 'log --follow', 'log -- <경로>', 'log --grep [-i]'],
  '그래프 순회': ['log 여러 ref에서 시작', 'log 개수 제한 없음', 'log --topo-order', 'log --date-order'],
  'check-ignore와 stdin': ['check-ignore', 'stdin 입력'],
  'blame': ['blame --incremental'],
};

// Pieces that git refuses, or that change nothing, without these others. The
// others stay in place when the piece is the one to keep.
const together = {
  'log --follow': ['log -- <경로>'],
  'log 이름 바꿈 탐지(-M/-C/--no-renames)': ['log 커밋별 파일 목록(--raw/--name-status)', lines],
  'log --raw의 전체 객체 ID': ['log 커밋별 파일 목록(--raw/--name-status)'],
  'diff --raw의 전체 객체 ID': ['diff --raw'],
  'config --name-only': ['config --get-regexp'],
};

// The options of each command: [spelling, piece, replacement]. A null piece is
// an option gitd takes today. Without a replacement the option goes away. A
// trailing space marks an option whose value is the next argument.
const revParse = name => [name, `rev-parse ${name}`];
const tables = {
  'rev-parse': [[/^--(?:show-toplevel|absolute-git-dir)$/, null], [/^(?:--verify|-q|--quiet)$/, 'rev-parse --verify [-q]'],
    ['--end-of-options', 'rev-parse --end-of-options'],
    ...['--git-dir', '--git-common-dir', '--show-superproject-working-tree', '--show-cdup', '--show-prefix', '--is-inside-work-tree',
      '--is-bare-repository', '--path-format=absolute', '--abbrev-ref', '--symbolic-full-name', '--revs-only'].map(revParse)],
  'symbolic-ref': [[/^(?:-q|--quiet|--short)$/, null]],
  'merge-base': [['--is-ancestor', null]],
  // --left-right, --max-parents and a missing --count or --parents are undone with their revisions.
  'rev-list': [[/^--(?:count|parents|left-right|max-parents=0)$/, null], ['--end-of-options', 'rev-list --end-of-options']],
  'cat-file': [[/^-[se]$/, null], [/^--batch(?:-check=.*)?$/, null]],
  'ls-tree': [[/^(?:-r|-z|--name-only)$/, null], [/^-lz?$/, null]],
  'ls-files': [[/^(?:--stage|-z|--others|--exclude-standard)$/, null]],
  submodule: [],
  show: [['--textconv', null]],
  config: [['--get', null], [/^(?:-z|--null)$/, 'config -z'], ['--local', 'config --local'], ['--show-origin', 'config --show-origin'],
    ['--name-only', 'config --name-only'],
    ['--get-all', 'config --get-all', '--get'], [/^--get-regexp?$/, 'config --get-regexp', '--get'], [/^(?:-l|--list)$/, 'config -l', '--get']],
  status: [[/^(?:--porcelain(?:=v?[12])?|-z|-u(?:all|no|normal)|--untracked-files=(?:all|no|normal)|--ignore-submodules=(?:none|dirty))$/, null],
    [/^(?:-b|--branch)$/, null], ['--null', 'status --null', '-z'], [/^(?:-s|--short)$/, 'status -s', '--porcelain'], ['-u', 'status (-u 값 없이)', '-uall'],
    [/^--find-renames(?:=|$)/, 'status --find-renames'], ['--no-renames', 'status --no-renames'], ['--no-ahead-behind', 'status --no-ahead-behind']],
  'for-each-ref': [['--format ', null], [/^--format=/, null], ['--sort ', 'for-each-ref --sort'], [/^--sort=/, 'for-each-ref --sort'],
    ['--contains ', 'for-each-ref --contains']],
  // What the null options in the second line need depends on the rest of the call.
  log: [['--pretty=oneline', 'log --pretty=oneline', '--format=%H'], [/^--(?:format|pretty)=/, null], ['-n ', null],
    [/^(?:-n?\d+|--max-count=\d+|-z|--reverse)$/, null], [/^(?:-g|-M|-C|--no-renames|--abbrev=40|--decorate=no)$/, null],
    [/^--(?:no-show-signature|no-color|no-abbrev-commit|oneline|use-mailmap|no-min-parents)$/, 'log 출력을 안 바꾸는 옵션'],
    ['--decorate=full', 'log --decorate=full'], [/^--date=/, 'log --date=<형식>'], [/^--skip=/, 'log --skip=<N>'],
    ['--end-of-options', 'log --end-of-options'], ['--topo-order', 'log --topo-order'], ['--date-order', 'log --date-order'],
    [/^--(?:branches|remotes|tags|all|ignore-missing)$/, 'log 여러 ref에서 시작'], [/^--(?:raw|name-status)$/, 'log 커밋별 파일 목록(--raw/--name-status)'],
    ['--no-abbrev', 'log --raw의 전체 객체 ID'], ['--numstat', lines], [/^--(?:shortstat|stat)$/, human],
    [/^(?:-m|--first-parent|--diff-merges=first-parent)$/, 'log 병합 커밋의 첫 부모(-m/--first-parent)'], ['--follow', 'log --follow'],
    [/^--(?:grep=.*|regexp-ignore-case)$/, 'log --grep [-i]'], [/^(?:-p|--patch-with-raw)$/, patch],
    [/^--(?:cc|show-signature|no-notes|parents|grep-reflog=.*)$/, human]],
  diff: [[/^(?:--name-(?:only|status)|-z|--cached)$/, null], [/^--no-(?:ext-diff|textconv|color)$/, 'diff 이름 목록과 무관한 옵션'],
    [/^--submodule(?:=short)?$/, 'diff 이름 목록과 무관한 옵션'], ['--raw', 'diff --raw'], [/^--(?:no-abbrev|abbrev=\d+)$/, 'diff --raw의 전체 객체 ID'],
    ['--numstat', lines], ['--summary', 'diff --summary'], ['--ignore-submodules=dirty', 'diff --ignore-submodules=dirty'], [/^--(?:shortstat|stat(?:=\d+)?)$/, human],
    ['--end-of-options', 'diff --end-of-options'], [/^(?:-M|-C|--find-renames(?:=.*)?)$/, 'diff 이름 바꿈 탐지(-M/-C)'], ['--no-renames', null],
    [/^--diff-filter=/, 'diff --diff-filter (리비전 비교)'], ['--merge-base', 'diff A...B (공통 조상 기준)'],
    [/^(?:--patch|--patch-with-raw|--full-index|--minimal|--unified=\d+|-U\d+|--color(?:=always)?)$/, patch], ['--staged', patch, '--cached']],
};

// Commands gitd has no form for: the piece, and the arguments it covers.
const whole = [
  ['branch --show-current', /^branch --show-current$/],
  [human, /^branch(?: -v)?(?: -a)?$/],
  [human, /^tag --list -n --sort=\S+$/],
  ['tag -l', /^tag -l$/],
  ['remote', /^remote$/],
  ['remote -v', /^remote -v$/],
  ['remote get-url', /^remote get-url [^-]\S*$/],
  ['ls-remote --get-url', /^ls-remote --get-url (?:-- )?[^-]\S*$/],
  ['worktree list --porcelain [-z]', /^worktree list --porcelain(?: -z)?$/],
  ['check-ignore', /^check-ignore(?: (?:-v|-n|-z|--stdin))*(?: [^-]\S*)?$/],
  ['blame --incremental', /^blame(?: --root)? --incremental(?: --encoding=utf-8| --contents -)*(?: [^-]\S*)? -- [^-]\S*$/],
  [human, /^blame -f -t [^-]\S* -- [^-]\S*$/],
  ['show-ref', /^show-ref(?: --tags)? -d$/],
  [batch, /^cat-file --batch(?:-check=\S+)?$/],
];

// How many revisions or names the code below is written for. It would leave a
// further one out, or read the call as another form, without counting it.
const most = { 'symbolic-ref': 1, 'merge-base': 2, 'cat-file': 1, config: 1, log: 1, diff: 2 };

const diffOutput = /^--(?:name-only|name-status|raw|numstat|shortstat|stat.*|patch.*|summary)$/;

export function rewrite(argv, input, skip) {
  const pieces = new Set();
  // Record a piece; false when this run must leave it in place.
  const undo = piece => { pieces.add(piece); return piece !== skip && !together[skip]?.includes(piece); };

  const globals = [];
  let i = 0;
  let encoding = false;
  for (; argv[i]?.startsWith('-'); i++) {
    if (argv[i] === '-C') {
      if (undo('-C <디렉터리>')) i++; else globals.push(argv[i], argv[++i]);
    } else if (argv[i] === '-c') {
      const setting = argv[++i];
      const command = argv.slice(i + 1).find((arg, at, rest) => !arg.startsWith('-') && !['-c', '-C'].includes(rest[at - 1]));
      const utf8 = setting === 'i18n.logOutputEncoding=UTF-8';
      // Only log and show take the encoding.
      const keep = utf8 ? ['log', 'show'].includes(command) : /^core\.quotepath=(?:true|false)$/i.test(setting);
      if (keep || !undo(lead)) globals.push('-c', setting);
      if (utf8 && !keep) encoding = true;
    } else if (['--no-pager', '--no-optional-locks'].includes(argv[i])) globals.push(argv[i]);
    else throw new Error(`unknown option before the command: ${argv[i]}`);
  }
  const words = argv.slice(i);
  const done = ([command, ...args]) => ({ argv: [...globals, command, ...args], pieces: [...pieces] });
  if (input !== undefined) undo('stdin 입력');

  const covered = whole.find(([, form]) => form.test(words.join(' ')));
  if (covered) return done(undo(covered[0]) ? ['rev-parse', 'HEAD'] : words);
  const result = done(call(words));
  // `stash list` becomes a log, which takes the encoding that stash does not.
  return skip === lead && encoding ? { ...result, argv: [...globals, 'rev-parse', 'HEAD'] } : result;

  function call([command, ...args]) {
    const has = (...names) => args.some(arg => names.includes(arg));
    const formatted = args.some(arg => /^--(?:format|pretty)=(?!fuller)/.test(arg));
    // A command that is another one under a different name. `back` spells what
    // is left the old way when this piece is the one to keep.
    const alias = (piece, inner, back) => {
      const plain = undo(piece);
      const rest = call(inner);
      return plain ? rest : back(rest.slice(1));
    };
    if (command === 'stash' && args[0] === 'list') {
      return alias('stash list', ['log', '-g', ...args.slice(1), 'refs/stash', '--'], rest => ['stash', 'list', ...rest]);
    }
    if (command === 'stash' && args[0] === 'show') {
      // What `stash show` takes for its log half changes nothing here.
      if (!/^(?:stash@\{\d+\}|[0-9a-f]{40})$/.test(args[1])) throw new Error(`unknown form: stash ${args.join(' ')}`);
      const rest = args.slice(2).filter(arg => !/^--(?:format=format:|no-show-signature|)$/.test(arg));
      const kept = rest.includes('-u') && !undo('stash show -u') ? ['-u'] : [];
      const [name, ...left] = call(['diff', ...rest.filter(arg => arg !== '-u'), 'main', 'topic', '--']);
      const plain = undo('stash show');
      return plain && !kept.length ? [name, ...left]
        : ['stash', 'show', args[1], ...kept, ...left.filter(arg => !['main', 'topic', '--'].includes(arg))];
    }
    if (command === 'reflog') {
      if (/^(?:delete|drop|exists|expire|list|write)$/.test(args[0])) throw new Error(`unknown form: reflog ${args[0]}`);
      return alias('reflog [show]', ['log', '-g', ...args.slice(args[0] === 'show' ? 1 : 0)], rest => ['reflog', 'show', ...rest]);
    }
    if (command === 'diff-index') return alias('diff-index', ['diff', ...args], rest => ['diff-index', ...rest]);
    if (command === 'diff-tree') {
      if (!has('-r')) throw new Error('diff-tree without -r');
      const inner = args.filter(arg => arg !== '-r');
      const raw = inner.some(arg => diffOutput.test(arg)) ? [] : ['--raw'];
      return alias('diff-tree', ['diff', ...raw, ...inner], rest => ['diff-tree', '-r', ...rest]);
    }
    if (command === 'branch' || command === 'tag') {
      const known = command === 'tag' ? ['-l'] : ['-l', '--all', '-v'];
      const pattern = args.some((arg, at) => !arg.startsWith('-') && !/^--(?:sort|contains)$/.test(args[at - 1]));
      if (!has('-l') || !formatted || pattern) throw new Error(`unknown form: ${command} ${args.join(' ')}`);
      const inner = ['for-each-ref', ...args.filter(arg => !known.includes(arg)), command === 'tag' ? 'refs/tags' : 'refs/heads'];
      return alias(command === 'tag' ? 'tag -l' : 'branch -l --format', inner, rest => [command, '-l', ...rest.filter(arg => !/^refs\/(?:tags|heads)$/.test(arg))]);
    }
    if (command === 'show' && !args.some(arg => /^[^-][^:]*:/.test(arg))) {
      const quiet = has('-s', '--no-patch');
      const inner = ['log', '-n1', ...args.filter(arg => arg !== '-s' && arg !== '--no-patch')];
      if (!quiet && !has('--raw', '--numstat')) inner.splice(2, 0, '-p');
      return alias('show <커밋>', inner, rest => ['show', '-s', ...rest.filter(arg => arg !== '-n1')]);
    }

    const table = tables[command];
    if (!table) throw new Error(`unknown form: ${command} ${args.join(' ')}`);
    const { options, revs, paths, end } = split(command, args, table);
    const names = revs.map(({ text }) => text);
    // Several starts next to a range, which log and diff would lose, and revisions on both sides of a `--`.
    const several = command === 'diff' ? names.length > 1 : has('-g') || pieces.has('log 여러 ref에서 시작');
    const lost = ['log', 'diff'].includes(command) ? names.some(name => name.startsWith('^') || (several && name.includes('..')))
      : command === 'merge-base' && names.length > 0 && paths.length > 0;
    if (lost || names.length > (most[command] ?? Infinity)) throw new Error(`unknown form: ${command} ${args.join(' ')}`);
    return [command, ...{ log: logCall, diff: diffCall }[command]?.(options, revs, paths, end) ?? plain(command, options, revs, paths, end)];
  }

  // Take the arguments apart, undoing the pieces of the table on the way. The
  // options keep their order, and `at` is where the first revision stood.
  function split(command, args, table) {
    const options = [];
    const revs = [];
    let i = 0;
    for (; i < args.length && args[i] !== '--'; i++) {
      const arg = args[i];
      if (!arg.startsWith('-')) { revs.push({ text: arg, at: options.length }); continue; }
      // `rewrite` has already recorded the input.
      if (arg === '--stdin' && input !== undefined) { if (skip === 'stdin 입력') options.push(arg); continue; }
      const rule = table.find(([match]) => match instanceof RegExp ? match.test(arg) : match.trimEnd() === arg);
      if (!rule) throw new Error(`unknown option: ${command} ${arg}`);
      const [match, piece, to] = rule;
      const own = typeof match === 'string' && match.endsWith(' ') ? [arg, args[++i]] : [arg];
      if (piece === null || !undo(piece)) options.push(...own); else if (to) options.push(to);
    }
    return { options, revs, paths: args.slice(i + 1), end: i < args.length };
  }

  function plain(command, options, revs, paths, end) {
    const has = name => options.includes(name);
    const drop = name => { options = options.filter(arg => arg !== name); };
    let names = revs.map(({ text }) => text);
    names = names.map(rev => {
      if (rev.endsWith('^{commit}') && command !== 'cat-file' && undo('<리비전>^{commit}')) return rev.slice(0, -9);
      return upstream.test(rev) && undo('<브랜치>@{upstream}') ? rev.replace(upstream, '') || 'HEAD' : rev;
    });
    const tail = () => [...(end ? ['--'] : []), ...paths];

    if (command === 'rev-parse') {
      if (!options.length && !names.length) names = ['HEAD'];
    } else if (command === 'symbolic-ref') {
      names = names.map(name => name.startsWith('refs/') && undo('symbolic-ref refs/remotes/<원격>/HEAD') ? 'HEAD' : name);
      if (!has('--short') && undo('symbolic-ref (--short 없이)')) options.push('--short');
      if (!has('-q') && !has('--quiet') && undo('symbolic-ref (-q 없이)')) options.push('-q');
    } else if (command === 'merge-base') {
      if (end) {
        // The revisions stand after the `--`.
        names = paths;
        end = !undo('merge-base --');
      }
      if (!has('--is-ancestor') && undo('merge-base A B')) options = ['--is-ancestor'];
      return [...options, ...(end ? ['--'] : []), ...names];
    } else if (command === 'rev-list') {
      if (has('--left-right') && undo(has('--count') ? 'rev-list --left-right --count A...B' : 'rev-list --left-right A...B')) {
        if (!has('--count')) options.push('--parents');
        drop('--left-right');
        names = names.map(name => name.replace('...', '..'));
      }
      if (has('--max-parents=0') && undo('rev-list --max-parents=0 <커밋>')) {
        drop('--max-parents=0');
        options.push('--count');
        names = names.map(name => `main..${name}`);
      }
      const not = names.filter(name => name.startsWith('^'));
      if (not.length && not.length === names.length - 1 && undo('rev-list A ^B')) names = [`${(not.find(name => name.includes('@{')) ?? not[0]).slice(1)}..${names.find(name => !name.startsWith('^'))}`];
      if (!options.some(arg => /^--(?:count|parents|left-right|max-parents=0)$/.test(arg)) && undo('rev-list A..B (ID만)')) options.push('--parents');
      if (has('--count') && end) end = !undo('rev-list --count의 끝 --');
    } else if (command === 'cat-file') {
      if (has('-s') && /^[0-9a-f]{40}$/.test(names[0]) && undo('cat-file -s <객체 ID>')) names = ['HEAD:docs/readme.txt'];
      names = names.map(name => name.endsWith('^{tree}') && undo('cat-file -e <리비전>^{tree}') ? name.replace('^{tree}', '^{commit}') : name);
    } else if (command === 'ls-tree') {
      const long = options.find(arg => arg.startsWith('-l'));
      const listing = options.length ? undefined : 'ls-tree <리비전> (한 단계)';
      const piece = long ? 'ls-tree -l <리비전> -- <경로>' : listing;
      if (piece && undo(piece)) {
        options = [...options.filter(arg => arg !== long), '-r', '--name-only', '-z'];
        if (long) { paths = []; end = false; }
      }
    } else if (command === 'ls-files') {
      paths = paths.map(path => path.startsWith(':(literal)') && undo('경로의 :(literal)') ? path.slice(10) : path);
      if (has('--others')) {
        if (!end) end = undo('ls-files --others (끝의 -- 없이)');
        if (!has('-z') && undo('ls-files --others (-z 없이)')) options.push('-z');
      }
    } else if (command === 'submodule') {
      if (end) end = !undo('submodule status --');
    } else if (command === 'show') {
      names = names.map(name => name.includes(':./') && undo('show <리비전>:./<경로>') ? name.replace(':./', ':') : name);
      if (end) end = !undo('show <리비전>:<경로> --');
    } else if (command === 'config') {
      if (!options.some(arg => /^(?:--get.*|-l|--list)$/.test(arg)) && undo('config <키>')) options.push('--get');
      // A pattern and a listing leave no key behind for the plain `--get`.
      if (has('--get') && (!names.length || /[\\^$()|*]/.test(names[0]))) names = ['user.name'];
    } else if (command === 'status') {
      const v2 = options.some(arg => /^--porcelain=v?2$/.test(arg));
      const branch = options.find(arg => /^(?:-b|--branch)$/.test(arg));
      if (branch && !v2 && undo('status -b (v1)')) drop(branch);
      if (end && undo(paths.length ? 'status -- <경로>' : 'status --')) { paths = []; end = false; }
    } else if (command === 'for-each-ref') {
      options = options.map((arg, i) => {
        if (options[i - 1] === '--format') return refFormat(arg);
        return arg.startsWith('--format=') ? `--format=${refFormat(arg.slice(9))}` : arg;
      });
    }
    return [...options, ...names, ...tail()];
  }

  function refFormat(text) {
    return (text.match(ref.field) ?? []).map(field => {
      if (ref.known.test(field)) return field;
      const atom = field.startsWith('%(');
      if (!undo(atom ? `ref ${field.replace('(*', '(')}` : 'ref 포맷의 글자와 %xx')) return field;
      return atom ? '%(refname)' : '%00';
    }).join('');
  }

  function logFormat(arg) {
    const [, start, prefix, text] = /^(--\w+=)(t?format:)?(.*)$/s.exec(arg);
    if (arg === '--pretty=fuller') return undo(human) ? '--format=%H' : arg;
    if (!text) return undo('log 빈 포맷') ? '--format=%H' : arg;
    return start + (prefix ?? '') + text.replace(log.field, field => {
      if (log.known.test(field)) return field;
      return undo(field.startsWith('%x') ? 'log %xNN(%x00 밖)' : `log ${field}`) ? '%H' : field;
    });
  }

  function logCall(options, revs, paths, end) {
    // Without files or a diff, `-M` changes nothing. With them it finds renames.
    const written = argv.join('\n');
    const files = /^--(?:raw|name-status|numstat)$/m.test(written);
    const has = name => options.includes(name);
    const tidy = list => list.filter(arg => {
      if (['-M', '-C', '--no-renames'].includes(arg)) return !undo(files ? 'log 이름 바꿈 탐지(-M/-C/--no-renames)' : 'log 출력을 안 바꾸는 옵션');
      // These two only act on what the format does not print.
      if (arg === '--abbrev=40' && !/%h|--raw/.test(written)) return !undo('log 출력을 안 바꾸는 옵션');
      if (arg === '--decorate=no' && !/%[dD]/.test(written)) return !undo('log 출력을 안 바꾸는 옵션');
      return true;
    }).map(arg => /^--(?:format|pretty)=/.test(arg) ? logFormat(arg) : arg);
    const late = revs.length ? tidy(options.slice(revs[0].at)) : [];
    options = [...tidy(revs.length ? options.slice(0, revs[0].at) : options), ...late];
    if (!options.some(arg => /^--(?:format|pretty)=/.test(arg)) && undo(human)) options.push('--format=%H');
    let names = revs.map(({ text }) => text);
    names = names.map(rev => rev.endsWith('^{commit}') && undo('<리비전>^{commit}') ? rev.slice(0, -9) : rev);
    const counted = () => options.some(arg => /^(?:-n?\d*|--max-count=\d+)$/.test(arg));

    // The reflog has one start of its own, and no commit to begin from.
    if (has('-g')) {
      if (paths.length) throw new Error('unknown form: log -g -- <path>');
      const kept = !undo('log -g (reflog 순회)');
      if (kept || options.some(arg => arg.startsWith('--grep-reflog='))) return [...options, ...names, ...(end ? ['--'] : [])];
      options = options.filter(arg => arg !== '-g');
      return counted() ? options : ['-n1', ...options];
    }
    // A commit keeps the `--` that stood before the paths.
    if (paths.length && undo('log -- <경로>')) { paths = []; end = names.length > 0; }
    if (paths.length) return [...(counted() ? [] : ['-n1']), ...options, ...names, '--', ...paths];
    // All starting points belong to one piece.
    if (pieces.has('log 여러 ref에서 시작')) {
      if (skip === 'log 여러 ref에서 시작') return [...(counted() ? [] : ['-n1']), ...options, ...names];
      names = [];
    }
    if (names.some(name => name.includes('..'))) return [...options, ...names, ...(end ? ['--'] : [])];
    const one = options.some((arg, i) => /^(?:-n?1|--max-count=1)$/.test(arg) || (arg === '1' && options[i - 1] === '-n'));
    if (!counted() && undo('log 개수 제한 없음')) options.unshift('-n1');
    if (!names.length) return [...options, ...(end && !undo('log -- (경로 없이)') ? ['--'] : [])];
    if (!one) return undo('log <시작 커밋>') ? options : [...options, ...names, '--'];
    if (late.length && !undo('log <커밋> 뒤의 옵션')) return [...names, ...options, '--'];
    if (!end && !undo('log -1 <커밋> (끝의 -- 없이)')) return [...options, ...names];
    return [...options, ...names, '--'];
  }

  function diffCall(options, revs, paths, end) {
    if (!options.some(arg => diffOutput.test(arg))) {
      // Something else was the output, or nothing was and git prints a patch.
      const other = ['diff --raw', 'diff --summary', lines, human, patch].some(piece => pieces.has(piece));
      if (other || undo(patch)) options.unshift('--name-status');
    }
    let names = revs.map(({ text }) => text);
    names = names.map(rev => /[^^]\^$/.test(rev) && undo('<리비전>^') ? rev.slice(0, -1) : rev);
    names = names.map(rev => rev === '4b825dc642cb6eb9a060e54bf8d69288fbee4904' && undo('diff <빈 트리>') ? 'HEAD' : rev);
    if (names.some(name => name.includes('...')) && undo('diff A...B (공통 조상 기준)')) names = names.map(name => name.replace('...', '..'));
    if (names.length === 1 && /[^.]\.\.[^.]/.test(names[0]) && undo('diff A B (두 커밋)')) names = [names[0].split('..')[0]];
    if (names.length === 2 && undo('diff A B (두 커밋)')) names = names.slice(0, 1);
    if (paths.length && undo('diff -- <경로>')) paths = [];
    if (!names.length && undo(options.includes('--cached') ? 'diff --cached (HEAD 생략)' : 'diff 인덱스와 작업 트리')) names = ['HEAD'];
    return [...options, ...names, ...(end ? ['--'] : []), ...paths];
  }
}
