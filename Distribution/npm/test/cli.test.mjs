import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

import { createShareOutputPath, openInvocation } from '../bin/lokalbot.mjs';
import { at, temporaryFolder, writeLines, YEAR } from './helpers.mjs';

const BIN = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'bin', 'lokalbot.mjs');

function run(args, env = {}) {
  const result = spawnSync(process.execPath, [BIN, ...args], {
    encoding: 'utf8',
    env: { PATH: process.env.PATH, TZ: 'UTC', NO_COLOR: '1', ...env },
  });
  return { code: result.status, out: result.stdout, err: result.stderr };
}

test('help explains the command and what it reads', () => {
  for (const args of [['--help'], ['help']]) {
    const { code, out } = run(args);
    assert.equal(code, 0);
    assert.match(out, /npx lokalbot \[options\]/);
    assert.match(out, /npx lokalbot wrapped \[options\]/);
    assert.match(out, /makes no network requests/);
  }
  assert.match(run(['--version']).out, /^\d+\.\d+\.\d+\n$/);
});

test('help distinguishes Agent Wrapped from lokalbot-cli and points to desktop install options', () => {
  for (const args of [['--help'], ['help']]) {
    const { code, out } = run(args);
    assert.equal(code, 0);
    assert.match(out, /LokalBot Agent Wrapped/);
    assert.match(out, /not the LokalBot\s+desktop memory CLI or MCP server \(lokalbot-cli\)/);
    assert.match(out, /Settings > AI agents/);
    assert.match(out, /brew install --cask stevyhacker\/tap\/lokalbot/);
    assert.match(out, /github\.com\/stevyhacker\/LokalBot\/releases\/latest/);
  }
});

test('running with no subcommand runs Agent Wrapped directly', () => {
  const card = run(['--demo', '--year', '2026']);
  assert.equal(card.code, 0);
  assert.match(card.out, /Agent Wrapped 2026/);
});

test('a command this package does not have points to the app', () => {
  const { code, err } = run(['search', 'database']);
  assert.equal(code, 2);
  assert.match(err, /"search" is not a command here/);
  assert.match(err, /LokalBot Agent Wrapped/);
  assert.match(err, /lokalbot-cli/);
  assert.match(err, /Settings > AI agents/);
  assert.match(err, /github\.com\/stevyhacker\/LokalBot/);
  assert.equal(run(['wrapped', '--year', 'soon']).code, 2);
  assert.equal(run(['wrapped', '--no-such-flag']).code, 2);
});

test('the made-up year prints as a card and as JSON', () => {
  const card = run(['wrapped', '--demo', '--year', '2026']);
  assert.equal(card.code, 0);
  assert.match(card.out, /Agent Wrapped 2026/);
  assert.match(card.out, /npx lokalbot --share/);
  assert.equal(card.out.includes('\u001b'), false);

  const json = run(['wrapped', '--demo', '--year', '2026', '--json']);
  assert.equal(json.code, 0);
  const stats = JSON.parse(json.out);
  assert.equal(stats.schema, 1);
  assert.equal(stats.year, 2026);
  assert.equal(stats.byDay.length, 365);
  assert.ok(stats.totals.agentMs > 0);
});

test('real folders are read from where the flags point', (t) => {
  const folder = temporaryFolder(t);
  const claude = path.join(folder, 'claude', 'projects');
  const codex = path.join(folder, 'codex');
  writeLines(path.join(claude, 'project', 'one.jsonl'), [
    { type: 'user', message: { role: 'user', content: 'tidy the changelog' }, uuid: 'u1', timestamp: at(2, 3, 10, 0), cwd: '/Users/maya/code/kiln' },
    { message: { model: 'claude-fable-5', id: 'm1', role: 'assistant', content: [{ type: 'tool_use', name: 'Read', input: {} }], usage: { input_tokens: 10, output_tokens: 4 } }, type: 'assistant', uuid: 'a1', timestamp: at(2, 3, 10, 3), cwd: '/Users/maya/code/kiln' },
  ]);
  const { code, out } = run(['wrapped', '--year', String(YEAR), '--json', '--claude-dir', claude, '--codex-dir', codex]);
  assert.equal(code, 0);
  const stats = JSON.parse(out);
  assert.equal(stats.totals.sessions, 1);
  assert.equal(stats.totals.requests, 1);
  assert.equal(stats.totals.toolCalls, 1);
  assert.equal(stats.totals.agentMs, 3 * 60 * 1000);
  assert.deepEqual(stats.agents.map((agent) => agent.name), ['Claude Code']);
  assert.deepEqual(stats.sources.claude, [claude]);
});

test('a computer with no sessions says where it looked', (t) => {
  const folder = temporaryFolder(t);
  const { code, out, err } = run(['wrapped', '--year', String(YEAR), '--claude-dir', path.join(folder, 'a'), '--codex-dir', path.join(folder, 'b')]);
  assert.equal(code, 1);
  assert.equal(out, '');
  assert.match(err, new RegExp(`No coding-agent sessions from ${YEAR} were found`));
  assert.ok(err.includes(path.join(folder, 'a')) && err.includes(path.join(folder, 'b')));
});

test('--share writes the page and --no-open leaves the browser alone', (t) => {
  const file = path.join(temporaryFolder(t), 'card.html');
  const { code, out } = run(['wrapped', '--demo', '--year', '2026', '--share', '--no-open', '--out', file]);
  assert.equal(code, 0);
  assert.ok(out.includes('Your image is on this page: file://'));
  const page = fs.readFileSync(file, 'utf8');
  assert.ok(page.includes('<svg xmlns='));
  assert.equal(page.includes('harbor-app'), false);

  run(['wrapped', '--demo', '--year', '2026', '--share', '--no-open', '--projects', '--out', file]);
  assert.ok(fs.readFileSync(file, 'utf8').includes('harbor-app'));

  run(['--demo', '--year', '2026', '--wide', '--no-open', '--out', file]);
  const widePage = fs.readFileSync(file, 'utf8');
  assert.ok(widePage.includes('width="1600" height="900"'));
});

test('--share without --out uses a private temp directory and avoids predictable symlink paths', (t) => {
  const tempRoot = temporaryFolder(t);
  const decoyTarget = path.join(tempRoot, 'victim.txt');
  fs.writeFileSync(decoyTarget, 'untouched');
  const predictable = path.join(tempRoot, 'agent-wrapped-2026.html');
  fs.symlinkSync(decoyTarget, predictable);

  const first = run(['wrapped', '--demo', '--year', '2026', '--share', '--no-open'], {
    TMPDIR: tempRoot,
    TMP: tempRoot,
    TEMP: tempRoot,
  });
  assert.equal(first.code, 0);
  assert.equal(fs.readFileSync(decoyTarget, 'utf8'), 'untouched');

  const match = first.out.match(/Your image is on this page: (file:\/\/\S+)/);
  assert.ok(match);
  const writtenPath = fileURLToPath(match[1]);
  const parentDir = path.dirname(writtenPath);
  assert.notEqual(writtenPath, predictable);
  assert.equal(path.dirname(parentDir), tempRoot);
  assert.ok(path.basename(parentDir).startsWith('lokalbot-wrapped-'));
  assert.equal(path.basename(writtenPath), 'agent-wrapped-2026.html');
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(parentDir).mode & 0o777, 0o700);
    assert.equal(fs.statSync(writtenPath).mode & 0o777, 0o600);
  }
  assert.ok(fs.readFileSync(writtenPath, 'utf8').includes('<svg xmlns='));

  const secondPath = createShareOutputPath(2026, undefined, tempRoot);
  assert.notEqual(path.dirname(secondPath), parentDir);
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(path.dirname(secondPath)).mode & 0o777, 0o700);
  }
});

test('Windows opener avoids cmd shell parsing for paths with metacharacters', () => {
  const nastyPath = "C:\\Users\\O'Connor\\a&calc|echo%COMSPEC%$(whoami);`id`\"\\wrapped.html";
  const win = openInvocation(nastyPath, 'win32', { PATH: 'C:\\Windows\\System32' });
  assert.equal(win.command, 'powershell.exe');
  assert.notEqual(win.command.toLowerCase(), 'cmd');
  assert.notEqual(win.command.toLowerCase(), 'cmd.exe');
  assert.equal(win.args.some((arg) => arg.includes(nastyPath)), false);
  assert.deepEqual(win.args, [
    '-NoProfile',
    '-NonInteractive',
    '-Command',
    'Start-Process -FilePath $env:LOKALBOT_OPEN_PATH',
  ]);
  assert.equal(win.options.env.LOKALBOT_OPEN_PATH, nastyPath);
  assert.equal(win.options.env.PATH, 'C:\\Windows\\System32');
  assert.equal(win.options.windowsHide, true);
  assert.equal(win.options.detached, true);
  assert.equal(win.options.stdio, 'ignore');

  const mac = openInvocation('/tmp/wrapped.html', 'darwin');
  assert.equal(mac.command, 'open');
  assert.deepEqual(mac.args, ['/tmp/wrapped.html']);

  const linux = openInvocation('/tmp/wrapped.html', 'linux');
  assert.equal(linux.command, 'xdg-open');
  assert.deepEqual(linux.args, ['/tmp/wrapped.html']);
});
