import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

if (process.versions.electron) {
  const progress = stage => console.error('[shell-fixture]', stage);
  progress('importing Electron');
  const { app, BrowserWindow } = await import('electron');
  app.on('will-quit', () => progress('app will-quit'));
  app.on('quit', (_event, code) => progress(`app quit: ${code}`));
  process.on('exit', code => progress(`process exit: ${code}`));
  app.disableHardwareAcceleration();
  progress('waiting for app ready');
  app.whenReady().then(async () => {
    progress('creating window');
    const win = new BrowserWindow({
      show: false, width: 640, height: 320,
      webPreferences: { partition: 'orkworks-terminal-test' },
    });
    try {
      assert.equal(win.webContents.session.isPersistent(), false, 'terminal fixtures must use an in-memory renderer session');
      progress('loading fixture');
      await win.loadFile(process.env.ORKWORKS_XTERM_COPY_FIXTURE);
      const evaluate = (source) => win.webContents.executeJavaScript(source);
      const waitFor = async (source) => {
        const deadline = Date.now() + 5000;
        while (Date.now() < deadline) {
          if (await evaluate(source)) return;
          await new Promise(resolve => setTimeout(resolve, 10));
        }
        throw new Error(`Timed out: ${source}`);
      };

      progress('waiting for renderer');
      await waitFor('window.copyFixture?.ready === true');

      progress('evaluate: forced selection and copy');
      const result = await evaluate('copyFixture.runAnyEventMouseTracking()');
      assert.equal(result.mouseTrackingMode, 'any', 'fixture must enable ?1003h ANY-event mouse tracking');
      assert.equal(result.selectedAfterDrag, 'HELLO WORLD', `forced drag should select text (${JSON.stringify(result)})`);
      assert.equal(result.selectedAfterHover, 'HELLO WORLD', `hover mousemove under ?1003h must not clear selection (${JSON.stringify(result)})`);
      assert.deepEqual(result.outputsDuringHover, [], `hover while selected must not emit PTY mouse bytes (${JSON.stringify(result)})`);
      assert.deepEqual(result.outputsDuringRightClick, [], `right-click under ?1003h must not emit PTY mouse bytes (${JSON.stringify(result)})`);
      assert.equal(result.selectedAfterRightClick, 'HELLO WORLD', 'right-click must preserve active selection');

      assert.equal(result.copiedByCtrlShiftC, 'HELLO WORLD', 'Ctrl+Shift+C must copy active selection');
      assert.deepEqual(result.outputsDuringCtrlShiftC, [], 'Ctrl+Shift+C must emit zero bytes to PTY');
      assert.equal(result.selectedAfterCtrlShiftC, 'HELLO WORLD', 'Ctrl+Shift+C preserves selection');

      assert.equal(result.copiedByCtrlC, 'HELLO WORLD', 'Ctrl+C with selection must copy active selection');
      assert.deepEqual(result.outputsDuringCtrlCCopy, [], 'Ctrl+C with selection must emit zero SIGINT bytes to PTY');
      assert.equal(result.selectedAfterCtrlCCopy, '', 'Ctrl+C clears selection after copying');
      assert.ok(result.outputsAfterClearHover.length > 0, 'hover mouse tracking must resume once selection is cleared');
      assert.deepEqual(result.outputsDuringCtrlCSigint, ['\x03'], 'Ctrl+C without selection must emit SIGINT (\\x03)');
      progress('selection assertions passed');
    } finally {
      progress('destroying window');
      win.destroy();
    }
    app.quit();
  }).catch(error => { console.error(error); app.exit(1); });
} else {
  const { default: test } = await import('node:test');
  const { assertShellSubprocess, runShellSubprocess } = await import('./fixtures/shellSubprocess.mjs');
  const { createRequire } = await import('node:module');
  const { mkdtempSync, writeFileSync, rmSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join } = await import('node:path');
  const { build } = await import('esbuild');

  test('real xterm preserves forced selection across hover mousemove under ?1003h ANY-event mouse tracking', async () => {
    const require = createRequire(import.meta.url);
    const root = fileURLToPath(new URL('../', import.meta.url));
    const directory = mkdtempSync(join(tmpdir(), 'orkworks-xterm-copy-'));
    try {
      const bundle = await build({
        stdin: {
          contents: `
            import { Terminal } from '@xterm/xterm';
            import {
              installTerminalKeyHandler,
              installTerminalMouseGuards,
            } from './src/terminalClipboard.ts';

            window.copyFixture = {
              ready: true,
              async runAnyEventMouseTracking() {
                const host = document.createElement('div');
                host.style.width = '500px';
                host.style.height = '200px';
                document.body.appendChild(host);

                const term = new Terminal({
                  cols: 40,
                  rows: 8,
                  macOptionClickForcesSelection: true,
                  rightClickSelectsWord: false,
                });
                let clipboardText = '';
                const outputs = [];
                installTerminalKeyHandler(term, {
                  getPlatform: () => 'win32',
                  canPaste: () => !term.options.disableStdin,
                  writeClipboard: async (text) => { clipboardText = text; },
                });
                const disposeGuards = installTerminalMouseGuards(host, term, {
                  getPlatform: () => 'win32',
                });
                term.open(host);
                term.onData((data) => outputs.push(data));

                try {
                  await new Promise(resolve => term.write('HELLO WORLD\\r\\nSecond line\\x1b[?1003h\\x1b[?1006h', resolve));
                  outputs.length = 0;

                  const screen = host.querySelector('.xterm-screen');
                  const textarea = host.querySelector('.xterm-helper-textarea');
                  const rect = screen.getBoundingClientRect();
                  const cellW = rect.width / term.cols;
                  const cellH = rect.height / term.rows;
                  const y = rect.top + cellH * 0.5;
                  const startX = rect.left + cellW * 0.5;
                  const endX = rect.left + cellW * 11.5;
                  const forceMod = navigator.platform.includes('Mac') ? { altKey: true } : { shiftKey: true };

                  // Force-select "HELLO WORLD" while ?1003h ANY-event mouse tracking is active.
                  screen.dispatchEvent(new MouseEvent('mousedown', { bubbles: true, cancelable: true, button: 0, buttons: 1, detail: 1, clientX: startX, clientY: y, ...forceMod }));
                  document.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, cancelable: true, button: 0, buttons: 1, clientX: endX, clientY: y, ...forceMod }));
                  document.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, cancelable: true, button: 0, buttons: 0, detail: 1, clientX: endX, clientY: y, ...forceMod }));
                  const selectedAfterDrag = term.getSelection();

                  // Simulate hover mousemove (buttons: 0) after releasing mouse button.
                  outputs.length = 0;
                  screen.dispatchEvent(new MouseEvent('mousemove', {
                    bubbles: true, cancelable: true, buttons: 0,
                    clientX: rect.left + 80, clientY: rect.top + 30,
                  }));
                  const selectedAfterHover = term.getSelection();
                  const outputsDuringHover = outputs.splice(0);

                  // Right-click should emit zero PTY mouse bytes and keep selection intact.
                  screen.dispatchEvent(new MouseEvent('mousedown', {
                    bubbles: true, cancelable: true, button: 2, buttons: 2,
                    clientX: rect.left + 80, clientY: rect.top + 30,
                  }));
                  const outputsDuringRightClick = outputs.splice(0);
                  const selectedAfterRightClick = term.getSelection();

                  const pressKey = (init) => {
                    term.focus();
                    textarea.dispatchEvent(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, ...init }));
                    textarea.dispatchEvent(new KeyboardEvent('keyup', { bubbles: true, cancelable: true, ...init }));
                  };

                  // Ctrl+Shift+C copies selection without emitting bytes or clearing selection.
                  pressKey({ key: 'C', code: 'KeyC', keyCode: 67, ctrlKey: true, shiftKey: true });
                  await Promise.resolve();
                  const copiedByCtrlShiftC = clipboardText;
                  const outputsDuringCtrlShiftC = outputs.splice(0);
                  const selectedAfterCtrlShiftC = term.getSelection();

                  // Ctrl+C with selection copies and clears selection without emitting SIGINT.
                  clipboardText = '';
                  pressKey({ key: 'c', code: 'KeyC', keyCode: 67, ctrlKey: true });
                  await Promise.resolve();
                  const copiedByCtrlC = clipboardText;
                  const outputsDuringCtrlCCopy = outputs.splice(0);
                  const selectedAfterCtrlCCopy = term.getSelection();

                  // Once selection is cleared, normal ?1003h hover mouse tracking resumes.
                  screen.dispatchEvent(new MouseEvent('mousemove', {
                    bubbles: true, cancelable: true, buttons: 0,
                    clientX: rect.left + 120, clientY: rect.top + 30,
                  }));
                  const outputsAfterClearHover = outputs.splice(0);

                  // Subsequent Ctrl+C without selection emits SIGINT.
                  pressKey({ key: 'c', code: 'KeyC', keyCode: 67, ctrlKey: true });
                  const outputsDuringCtrlCSigint = outputs.splice(0);

                  return {
                    mouseTrackingMode: term.modes.mouseTrackingMode,
                    selectedAfterDrag,
                    selectedAfterHover,
                    outputsDuringHover,
                    outputsDuringRightClick,
                    selectedAfterRightClick,
                    copiedByCtrlShiftC,
                    outputsDuringCtrlShiftC,
                    selectedAfterCtrlShiftC,
                    copiedByCtrlC,
                    outputsDuringCtrlCCopy,
                    selectedAfterCtrlCCopy,
                    outputsAfterClearHover,
                    outputsDuringCtrlCSigint,
                  };
                } finally {
                  disposeGuards();
                  term.dispose();
                  host.remove();
                }
              },
            };
          `,
          resolveDir: root,
          loader: 'ts',
        },
        bundle: true,
        format: 'iife',
        write: false,
      });
      const fixture = join(directory, 'fixture.html');
      writeFileSync(
        fixture,
        `<!doctype html><html><body><script>${bundle.outputFiles[0].text}</script></body></html>`,
      );
      const electron = require('electron');
      const env = { ...process.env, ORKWORKS_XTERM_COPY_FIXTURE: fixture };
      delete env.ELECTRON_RUN_AS_NODE;
      // Give parallel Electron tests independent Chromium session and GPU caches.
      const args = ['--user-data-dir=' + join(directory, 'profile'), fileURLToPath(import.meta.url)];
      if (process.platform === 'linux') args.unshift('--no-sandbox');
      const headlessLinux = process.platform === 'linux' && !env.DISPLAY;
      if (headlessLinux) args.unshift('-a', electron);
      const result = await runShellSubprocess(headlessLinux ? 'xvfb-run' : electron, args, {
        cwd: root, env, timeout: 30000, windowsHide: true, logDir: directory,
      });
      assertShellSubprocess(result);
      assert.match(result.stderr, /\[shell-fixture\] selection assertions passed/);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });
}
