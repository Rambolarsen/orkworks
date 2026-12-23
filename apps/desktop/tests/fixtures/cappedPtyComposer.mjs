// Invoked by the isolated Rust PTY test. The renderer receives a real projected
// session and returns the exact POST body for the authenticated in-process router.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';
import { progress, runComposerSubprocess, trackComposerExit } from './composerSubprocess.mjs';

const directory = process.env.ORKWORKS_PTY_FIXTURE;
assert.ok(directory);
if (!process.versions.electron) {
  const { build } = await import('esbuild');
  const session = JSON.parse(readFileSync(join(directory, 'source.json'), 'utf8'));
  assert.equal(session.atUsageLimit, true);
  assert.equal(session.harnessId, 'codex');
  await build({
    stdin: {
      resolveDir: fileURLToPath(new URL('../../', import.meta.url)),
      loader: 'tsx',
      contents: `
        import React from 'react';
        import { createRoot } from 'react-dom/client';
        import Composer from './src/components/NewSessionDialog';
        import { buildOrdinaryContinuationDraft } from './src/ordinaryContinuation';
        import { createSession } from './src/api';
        const source = ${JSON.stringify(session)};
        window.orkworks = {
          getBackendUrl: async () => 'http://fixture',
          getProviderModels: async () => ({ models: [] }),
          getHarnessIntegrationStatus: async () => ({ ok: true, status: { toolDetected: true } }),
        };
        window.posts = [];
        window.fetch = async (url, init) => {
          if (url === 'http://fixture/sessions' && init?.method === 'POST') {
            window.posts.push(init.body);
            return Response.json({ id: 'fixture-accepted' });
          }
          return Response.json({ version: 1, supportedHarnesses: [] });
        };
        const tools = [
          {id:'codex', name:'Codex', launch:{command:'codex',args:[]}},
          {id:'claude-code', name:'Claude Code', launch:{command:'claude',args:[]}},
        ];
        createRoot(document.getElementById('root')).render(
          <Composer workspacePath={source.cwd} harnesses={tools}
            providerRuntime={{appliedRevision:1,providers:[]}} capacitySessions={[source]}
            continuationSeed={buildOrdinaryContinuationDraft(source)}
            onCancel={() => {}} onConfirm={options => createSession('http://fixture', options)} />
        );
      `,
    },
    bundle: true, platform: 'browser', jsx: 'automatic',
    outfile: join(directory, 'renderer.js'),
  });
  writeFileSync(join(directory, 'index.html'),
    '<!doctype html><meta charset="utf-8"><div id="root"></div><script src="renderer.js"></script>');
  const electron = createRequire(import.meta.url)('electron');
  const env = { ...process.env };
  delete env.ELECTRON_RUN_AS_NODE;
  await runComposerSubprocess('xvfb-run', ['-a', electron, '--no-sandbox', fileURLToPath(import.meta.url)], env, directory);
} else {
  progress('importing Electron');
  const { app, BrowserWindow } = await import('electron');
  trackComposerExit(app);
  app.disableHardwareAcceleration();
  app.setPath('userData', join(directory, 'profile'));
  progress('waiting for app ready');
  app.whenReady().then(async () => {
    progress('creating window');
    const win = new BrowserWindow({ show: false, webPreferences: { partition: 'handover-test' } });
    const evaluate = code => win.webContents.executeJavaScript(code);
    async function wait(code) {
      const deadline = Date.now() + 6000;
      while (Date.now() < deadline) {
        if (await evaluate(code)) return;
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      throw new Error('Composer timed out: ' + code);
    }
    try {
      progress('loading fixture');
      await win.loadFile(join(directory, 'index.html'));
      progress('waiting for renderer');
      const button = 'document.querySelector("[data-capped-continuation] button")';
      await wait(button + '?.textContent.includes("Switch to Claude Code")');
      const reviewed = await evaluate(`(() => {
        const field = document.querySelector('#nsd-prompt');
        const text = field.value + '\\nReviewed ✓';
        Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set.call(field, text);
        field.dispatchEvent(new Event('input', { bubbles: true }));
        return text;
      })()`);
      await evaluate(button + '.click()');
      await wait('document.querySelector("#nsd-harness").value==="claude-code" && !document.querySelector(".new-session-confirm").disabled');
      assert.equal(await evaluate('document.querySelector("#nsd-prompt").value'), reviewed);
      assert.equal(await evaluate('posts.length'), 0);
      await evaluate('document.querySelector(".new-session-confirm").click()');
      await wait('posts.length > 0 && !document.querySelector(".new-session-confirm").disabled');
      const posts = await evaluate('posts');
      assert.equal(posts.length, 1);
      writeFileSync(join(directory, 'reviewed.txt'), reviewed, { flag: 'wx' });
      writeFileSync(join(directory, 'request.json'), posts[0], { flag: 'wx' });
      progress('composer assertions passed');
      progress('destroying window');
      win.destroy();
      progress('exiting app: 0');
      app.quit();
    } catch (error) {
      console.error(error);
      app.exit(1);
    }
  }).catch(error => { console.error(error); app.exit(1); });
}
