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
  ['log -M --raw -n5 --format=%H', 'log 이름 바꿈 탐지(-M/-C/--no-renames)', 'log -M --raw -n5 --format=%H'],
  ['stash list --format=%gd', 'stash list', 'stash list -n1 --format=%H'],
  ['stash show stash@{0} --name-status -z -u', 'stash show -u', 'stash show stash@{0} -u --name-status -z'],
  ['-c i18n.logOutputEncoding=UTF-8 blame --incremental HEAD -- a.txt', '앞의 -c <키>=<값>', '-c i18n.logOutputEncoding=UTF-8 rev-parse HEAD'],
  ['-c i18n.logOutputEncoding=UTF-8 blame --incremental HEAD -- a.txt', 'blame --incremental', 'blame --incremental HEAD -- a.txt'],
];
for (const [call, piece, left] of kept) {
  test(`keeping "${piece}" of: ${call}`, () => assert.deepEqual(rewrite(words(call), undefined, piece).argv, words(left)));
}

const unknown = [
  'config --type=bool --get-all core.bare', 'rev-list --left-right --count --cherry-pick main...topic', 'log -n1 --format=%H --no-patch',
  'diff --name-status --ignore-all-space HEAD', 'status --porcelain --ignored', 'rev-parse --sq HEAD', 'merge-base --all main topic',
  'blame --incremental -w HEAD -- a.txt', 'worktree list --porcelain -v', 'stash list --no-patch', 'stash show --name-status', 'branch --list',
  'for-each-ref --merged main', 'describe --tags', 'log --stdin -n1 --format=%H', '--literal-pathspecs status --porcelain',
];
for (const call of unknown) test(`refuses: ${call}`, () => assert.throws(() => rewrite(words(call)), /unknown/));

test('every kept form of the collected calls still counts the kept piece', async () => {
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
      assert.ok(again.includes(piece), `${argv.join(' ')}\n  keeping ${piece}: ${left.join(' ')}`);
    }
  }
});
