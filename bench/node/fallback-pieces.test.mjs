import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { rewrite } from './fallback-pieces.mjs';

const read = async name => JSON.parse(await readFile(new URL(name, import.meta.url), 'utf8'));
const words = text => text.split(' ');

// The call, the piece to keep, and the call that is left.
const kept = [
  ['config --null --show-origin --get-all user.name', 'config -z', 'config --null --get user.name'],
  ['config --null --show-origin --get-all user.name', 'config --get-all', 'config --get-all user.name'],
  ['diff --numstat -z HEAD', '줄 수(--numstat)', 'diff --numstat -z HEAD'],
  ['diff --shortstat HEAD', '사람용 글자 출력', 'diff --shortstat HEAD'],
  ['diff --raw --no-abbrev HEAD', 'diff --raw의 전체 객체 ID', 'diff --raw --no-abbrev HEAD'],
  ['rev-list --left-right --count main...topic --', 'rev-list --count의 끝 --', 'rev-list --count main..topic --'],
  ['rev-list --left-right --count main...topic --', 'rev-list --left-right --count A...B', 'rev-list --left-right --count main...topic'],
  ['rev-list topic ^topic@{u} ^main', '<브랜치>@{upstream}', 'rev-list --parents topic@{u}..topic'],
  ['merge-base -- main topic', 'merge-base --', 'merge-base --is-ancestor -- main topic'],
  ['-c color.ui=false rev-parse --verify --end-of-options topic^{commit}', 'rev-parse --end-of-options', 'rev-parse --end-of-options topic'],
  ['log --follow -n5 --format=%H%b -- a.txt', 'log --follow', 'log --follow -n5 --format=%H%H -- a.txt'],
  ['log --format=%H%x00%P%x00%D --date-order --follow -- docs/readme.txt', 'log -- <경로>', 'log -n1 --format=%H%x00%P%x00%D -- docs/readme.txt'],
  ['log --format=%H --follow -- a.txt', 'log --follow', 'log -n1 --format=%H --follow -- a.txt'],
  ['log --format=%H --all HEAD --', 'log 여러 ref에서 시작', 'log -n1 --format=%H --all HEAD'],
  ['log -M --raw -n5 --format=%H', 'log 이름 바꿈 탐지(-M/-C/--no-renames)', 'log -M --raw -n5 --format=%H'],
  ['stash list --format=%gd', 'stash list', 'stash list -n1 --format=%H'],
  ['stash show stash@{0} --name-status -z -u', 'stash show -u', 'stash show stash@{0} -u --name-status -z'],
  ['-c i18n.logOutputEncoding=UTF-8 blame --incremental HEAD -- a.txt', '앞의 -c <키>=<값>', '-c i18n.logOutputEncoding=UTF-8 rev-parse HEAD'],
  ['-c i18n.logOutputEncoding=UTF-8 blame --incremental HEAD -- a.txt', 'blame --incremental', 'blame --incremental HEAD -- a.txt'],
];
for (const [call, piece, left] of kept) {
  test(`keeping "${piece}" of: ${call}`, () => assert.deepEqual(rewrite(words(call), undefined, piece).argv, words(left)));
}

// Options before a commit, and the `--` before paths, are not pieces of their own.
const needs = [
  ['log -n1 --format=%H main -- a.txt', ['log -- <경로>']],
  ['log -n1 --name-status -z main --', ['log 커밋별 파일 목록(--raw/--name-status)', '사람용 글자 출력']],
  ['log --format=%H main -n1 --', ['log <커밋> 뒤의 옵션']],
  ['diff-tree -r --name-status main', ['diff-tree']],
];
for (const [call, pieces] of needs) test(`needs of: ${call}`, () => assert.deepEqual(rewrite(words(call)).pieces, pieces));

const unknown = [
  'config --type=bool --get-all core.bare', 'rev-list --left-right --count --cherry-pick main...topic', 'log -n1 --format=%H --no-patch',
  'diff --name-status --ignore-all-space HEAD', 'status --porcelain --ignored', 'rev-parse --sq HEAD', 'merge-base --all main topic',
  'blame --incremental -w HEAD -- a.txt', 'blame -f -t --line-porcelain -- a.txt', 'blame -f -t --incremental -- a.txt',
  'reflog exists refs/heads/topic', 'log -g --format=%H HEAD -- a.txt', 'worktree list --porcelain -v', 'stash list --no-patch', 'stash show --name-status', 'branch --list',
  'for-each-ref --merged main', 'describe --tags', 'log --stdin -n1 --format=%H', '--literal-pathspecs status --porcelain',
  // More revisions, names or patterns than the form takes.
  'log -g --format=%H main topic', 'log -g --format=%H main..topic', 'log -n2 --format=%H topic ^main --', 'log -n2 --format=%H main topic --',
  'log --format=%H --all ^main', 'log --format=%H --branches main..topic', 'log --format=%H main topic -- a.txt', 'show -s --format=%H main topic',
  'reflog show --format=%H main topic', 'stash list --format=%H topic', 'diff --name-status main topic HEAD', 'diff --name-status topic ^main',
  'diff --name-status main..topic HEAD', 'diff-tree -r --name-status topic ^main', 'stash show stash@{0} --name-status main',
  'merge-base main topic HEAD', 'merge-base main -- topic HEAD', 'symbolic-ref HEAD refs/heads/main', 'cat-file -s HEAD:a.txt HEAD:b.txt',
  'config --get-regexp ^user\\. kim', 'config --get-all user.name kim', 'branch -l --format=%(refname) topic', 'tag -l --format=%(refname) v*',
];
for (const call of unknown) test(`refuses: ${call}`, () => assert.throws(() => rewrite(words(call)), /unknown/));

// Pieces that stay with the kept one, because it means nothing without them.
const companions = {
  'stash list': ['log -g (reflog 순회)'],
  'reflog [show]': ['log -g (reflog 순회)'],
  'stash show': ['diff A B (두 커밋)'],
  'stash show -u': ['stash show', 'diff A B (두 커밋)'],
  'diff A...B (공통 조상 기준)': ['diff A B (두 커밋)'],
  'diff --raw의 전체 객체 ID': ['diff --raw'],
  'config --name-only': ['config --get-regexp'],
  'log --follow': ['log -- <경로>'],
  'log --raw의 전체 객체 ID': ['log 커밋별 파일 목록(--raw/--name-status)'],
  'log 이름 바꿈 탐지(-M/-C/--no-renames)': ['log 커밋별 파일 목록(--raw/--name-status)', '줄 수(--numstat)'],
};

test('a kept form of a collected call counts the kept piece alone, or with its companions', async () => {
  const old = ['calls-agent-loop.json', 'calls-r8-holdout.json', 'calls-app-best.json', 'calls-app-typical-extra.json'];
  const calls = (await Promise.all(old.map(read))).flat().map(row => Array.isArray(row) ? { argv: row } : row);
  for (const { prefix, calls: rows } of await read('calls-apps.json')) {
    for (const row of rows) calls.push({ ...row, argv: [...(row.prefix ?? prefix), ...row.argv] });
  }
  for (const { argv: raw, input } of calls) {
    const argv = raw.map(arg => arg.replace(/\{(?:HEAD|BASE|STASH|BLOB)\}/g, 'a'.repeat(40)));
    for (const piece of rewrite(argv, input).pieces) {
      const left = rewrite(argv, input, piece).argv;
      const again = rewrite(left, piece === 'stdin 입력' ? input : undefined).pieces;
      const rest = again.filter(other => !companions[piece]?.includes(other));
      assert.deepEqual(rest, [piece], `${argv.join(' ')}\n  keeping ${piece}: ${left.join(' ')}`);
    }
  }
});
