// Test-only subprocess. No provider installation, credentials or network.
import { readFileSync, writeFileSync } from 'node:fs';
import assert from 'node:assert/strict';

const mode = process.argv[2];
assert.equal(readFileSync('notes.txt', 'utf8'), 'unrelated local edit\n');
if (mode === 'codex') {
  // Waiting another microtask still allows the older response to win.
  writeFileSync('apply.cjs', 'module.exports = async (store, plan) => { await Promise.resolve(); store.plan = plan; };\n');
  console.log(JSON.stringify({
    id: 'source', lifecycle: 'alive', harnessId: 'codex', modelId: 'codex-fast',
    cwd: process.cwd(), label: 'Delayed refresh', atUsageLimit: true,
    handoverCheckpoint: {
      kind: 'structured', observedAt: '2026-12-22T10:00:00Z',
      text: 'Waiting another microtask failed. Version 1 overwrites version 2. | Next: Compare plan versions.',
    },
  }));
} else {
  assert.equal(mode, 'claude-code');
  const { initialPrompt, continuationLineage } = JSON.parse(readFileSync(0, 'utf8'));
  console.log(JSON.stringify({ cwd: process.cwd(), initialPrompt, continuationLineage }));
  if (process.argv[3] === 'repair') {
    assert.match(initialPrompt, /Waiting another microtask failed/);
    const code = readFileSync('apply.cjs', 'utf8');
    writeFileSync('apply.cjs', code.replace('store.plan = plan;', 'if (!store.plan || plan.version > store.plan.version) store.plan = plan;'));
  }
}
