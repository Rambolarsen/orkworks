import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';

if (process.versions.electron) {
  const started = performance.now();
  const progress = stage => console.error('[shell-fixture]', JSON.stringify({
    stage,
    elapsedMs: Math.round(performance.now() - started),
  }));
  const { app, BrowserWindow } = await import('electron');
  app.on('will-quit', () => progress('app will-quit'));
  app.on('quit', (_event, code) => progress(`app quit: ${code}`));
  process.on('exit', code => progress(`process exit: ${code}`));
  app.disableHardwareAcceleration();
  const gpuExits = [];
  app.on('child-process-gone', (_event, details) => {
    if (details.type === 'GPU') gpuExits.push({ reason: details.reason, exitCode: details.exitCode });
  });
  progress('waiting for app ready');
  app.whenReady().then(async () => {
    progress('creating window');
    const win = new BrowserWindow({
      show: true, width: 500, height: 300,
      webPreferences: { partition: 'orkworks-terminal-test' },
    });
    let readyToShow = false;
    const firstPaint = new Promise(resolve => {
      win.once('ready-to-show', () => { readyToShow = true; resolve(); });
    });
    try {
      assert.equal(win.webContents.session.isPersistent(), false, 'terminal fixtures must use an in-memory renderer session');
      progress('loading fixture');
      await win.loadFile(process.env.ORKWORKS_XTERM_WHEEL_FIXTURE);
      progress('waiting for renderer');
      // DOM/script readiness precedes Chromium's native input routing surface.
      await firstPaint;
      const evaluate = (source) => win.webContents.executeJavaScript(source);
      const waitFor = async (source) => {
        const deadline = Date.now() + 5000;
        while (Date.now() < deadline) {
          if (await evaluate(source)) return;
          await new Promise(resolve => setTimeout(resolve, 10));
        }
        throw new Error(`Timed out: ${source}`);
      };

      await waitFor('window.wheelFixture?.ready === true');
      const passive = await evaluate('wheelFixture.run(false)');
      assert.equal(passive.active, 'alternate');
      assert.deepEqual(passive.small, ['\u001b[B']);
      assert.deepEqual(passive.large, ['\u001b[B']);
      assert.deepEqual(passive.zero, []);

      const mouse = await evaluate('wheelFixture.run(true)');
      assert.equal(mouse.active, 'alternate');
      assert.equal(mouse.small.length, 1, `small wheel delta should produce a mouse report (${JSON.stringify(mouse)})`);
      assert.match(mouse.small[0], /^\x1b\[(?:M|<)/);
      assert.equal(mouse.large.length, 1, 'large wheel delta should produce a mouse report');
      assert.match(mouse.large[0], /^\x1b\[(?:M|<)/);
      assert.deepEqual(mouse.zero, [], 'zero wheel delta should produce no mouse report');

      for (const tracking of [false, true]) {
        const burst = await evaluate(`wheelFixture.runBurst(${tracking})`);
        assert.equal(burst.first.length, 1, 'a tiny first movement must respond immediately');
        const count = burst.first.length + burst.rest.length;
        assert.ok(count > 1 && count <= 5,
          `50 one-pixel events should produce a few line-sized scrolls, not ${count} (${JSON.stringify(burst)})`);
        assert.equal(burst.reverse.length, 1, 'direction reversal must respond immediately');
        assert.equal(burst.paused.length, 1, 'a tiny movement after a pause must respond immediately');
        assert.equal(burst.cancelled, true, 'suppressed wheel events must not scroll the surrounding page');
      }

      for (const tracking of [false, true]) {
        const variants = await evaluate(`wheelFixture.runVariants(${tracking})`);
        assert.equal(variants.shift.length, 1, 'tiny shift-wheel input must stay responsive');
        if (tracking) assert.match(variants.shift[0], /^\x1b\[<69;/, 'shift must remain in the SGR mouse report');
        assert.equal(variants.lines.length, 2, 'line-mode wheel packets must pass through');
        assert.equal(variants.pages.length, 2, 'page-mode wheel packets must pass through');
        assert.deepEqual(variants.horizontal, [], 'horizontal-only wheel input must not scroll vertically');
      }

      for (const tracking of [false, true]) {
        const point = await evaluate(`wheelFixture.prepareNative(${tracking})`);
        win.focus();
        for (let i = 0; i < 50; i++) {
          win.webContents.sendInputEvent({ type: 'mouseWheel', ...point, deltaY: 1, deltaX: 0 });
          await new Promise(resolve => setTimeout(resolve, 2));
        }
        try {
          await waitFor('wheelFixture.nativeCount() > 0');
        } catch (error) {
          console.error('Native wheel delivery state:', JSON.stringify({
            tracking, point, readyToShow, focused: win.isFocused(),
            contentsFocused: win.webContents.isFocused(), gpuExits,
            renderer: await evaluate('wheelFixture.nativeDiagnostics()'),
          }));
          throw error;
        }
        await new Promise(resolve => setTimeout(resolve, 100));
        const native = await evaluate('wheelFixture.nativeResult()');
        assert.ok(native.count <= 5, `native pixel burst emitted ${native.count} commands`);
        assert.equal(native.trusted, true, 'native input must use Chromium trusted wheel events');
        assert.equal(native.pixelMode, true, 'native input must exercise the pixel filter');
      }

      const normal = await evaluate('wheelFixture.runNormal()');
      assert.equal(normal.active, 'normal');
      assert.ok(normal.bufferLength > normal.rows, 'normal buffer should contain scrollback');
      assert.deepEqual(normal.small, [], 'normal-buffer mouse tracking should preserve wheel dampening');
      assert.equal(normal.large.length, 1, 'large normal-buffer wheel delta should pass the accumulator');
      assert.match(normal.large[0], /^\x1b\[(?:M|<)/);
      progress('assertions passed; exiting app: 0');
    } finally {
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

  test('xterm forwards fractional wheel input in alternate-buffer modes', async () => {
    const require = createRequire(import.meta.url);
    const root = fileURLToPath(new URL('../', import.meta.url));
    const directory = mkdtempSync(join(tmpdir(), 'orkworks-xterm-wheel-'));
    try {
      const bundle = await build({
        stdin: { contents: `
          import { Terminal } from '@xterm/xterm';
          import { installTerminalWheelHandler } from './src/terminalWheel.ts';
          const terminal = new Terminal({ cols: 40, rows: 8, scrollback: 20 });
          installTerminalWheelHandler(terminal);
          terminal.open(document.getElementById('terminal'));
          const outputs = [];
          terminal.onData(data => outputs.push(data));
          const write = data => new Promise(resolve => terminal.write(data, resolve));
          let timestamp = 0;
          let trusted = false;
          let pageWheelCount = 0;
          let terminalWheelCount = 0;
          let lastTargetInTerminal = false;
          document.addEventListener('wheel', event => {
            if (!event.isTrusted) return;
            pageWheelCount++;
            lastTargetInTerminal = terminal.element.contains(event.target);
          }, { capture: true });
          let pixelMode = false;
          terminal.element.addEventListener('wheel', event => {
            if (event.isTrusted) { terminalWheelCount++; trusted = true; pixelMode = event.deltaMode === 0; }
          }, { capture: true });
          const wheel = (deltaY, extra = {}) => {
            const element = terminal.element;
            const rect = element.getBoundingClientRect();
            const event = new WheelEvent('wheel', {
              bubbles: true, cancelable: true, deltaY, clientX: rect.left + 30, clientY: rect.top + 30,
              ...extra,
            });
            timestamp += 10;
            Object.defineProperty(event, 'timeStamp', { value: timestamp });
            element.dispatchEvent(event);
            return event.defaultPrevented;
          };
          const capture = (deltaY, extra) => {
            outputs.length = 0;
            wheel(deltaY, extra);
            return outputs.splice(0);
          };
          window.wheelFixture = {
            ready: true,
            async run(mouseTracking) {
              terminal.reset();
              await write('\\x1b[?1049h' + (mouseTracking ? '\\x1b[?1000h\\x1b[?1006h' : ''));
              const small = capture(1);
              const large = capture(120);
              const zero = capture(0);
              return { small, large, zero, active: terminal.buffer.active.type };
            },
            async runBurst(mouseTracking) {
              terminal.reset();
              await write('\\x1b[?1049h' + (mouseTracking ? '\\x1b[?1000h\\x1b[?1006h' : ''));
              const first = capture(1);
              outputs.length = 0;
              const cancelled = wheel(1);
              for (let i = 0; i < 48; i++) wheel(1);
              const rest = outputs.splice(0);
              const reverse = capture(-1);
              timestamp += 200;
              const paused = capture(-1);
              return { first, rest, reverse, paused, cancelled };
            },
            async runVariants(mouseTracking) {
              terminal.reset();
              await write('\\x1b[?1049h' + (mouseTracking ? '\\x1b[?1000h\\x1b[?1006h' : ''));
              const shift = capture(1, { shiftKey: true });
              const lines = [...capture(1, { deltaMode: 1 }), ...capture(1, { deltaMode: 1 })];
              const pages = [...capture(1, { deltaMode: 2 }), ...capture(1, { deltaMode: 2 })];
              const horizontal = capture(0, { deltaX: 120 });
              return { shift, lines, pages, horizontal };
            },
            async prepareNative(mouseTracking) {
              terminal.reset();
              await write('\\x1b[?1049h' + (mouseTracking ? '\\x1b[?1000h\\x1b[?1006h' : ''));
              outputs.length = 0; trusted = false; pixelMode = false;
              pageWheelCount = 0; terminalWheelCount = 0; lastTargetInTerminal = false;
              const rect = terminal.element.getBoundingClientRect();
              return { x: Math.round(rect.left + 30), y: Math.round(rect.top + 30) };
            },
            nativeDiagnostics() {
              const rect = terminal.element.getBoundingClientRect();
              return { pageWheelCount, terminalWheelCount, lastTargetInTerminal,
                trusted, pixelMode, outputs: outputs.length, active: terminal.buffer.active.type,
                focused: document.hasFocus(), visibility: document.visibilityState,
                terminalRect: { x: rect.x, y: rect.y, width: rect.width, height: rect.height } };
            },
            nativeCount() { return outputs.length; },
            nativeResult() { return { count: outputs.length, trusted, pixelMode }; },
            async runNormal() {
              terminal.reset();
              const scrollback = Array.from({ length: 16 }, (_, index) => 'line ' + index).join('\\r\\n');
              await write(scrollback + '\\r\\n\\x1b[?1000h\\x1b[?1006h');
              const buffer = terminal.buffer.active;
              const small = capture(1);
              const large = capture(120);
              return { small, large, active: buffer.type, bufferLength: buffer.length, rows: terminal.rows };
            },
          };
        `, resolveDir: root },
        bundle: true, write: false, format: 'iife', platform: 'browser',
      });
      const fixture = join(directory, 'index.html');
      writeFileSync(fixture, '<div id="terminal" style="width:480px;height:240px"></div><script>' + bundle.outputFiles[0].text + '</script>');
      const electron = require('electron');
      const env = { ...process.env, ORKWORKS_XTERM_WHEEL_FIXTURE: fixture };
      delete env.ELECTRON_RUN_AS_NODE;
      // Parallel Electron fixtures must not share Chromium's session/GPU cache.
      const args = ['--user-data-dir=' + join(directory, 'profile'), fileURLToPath(import.meta.url)];
      if (process.platform === 'linux') args.unshift('--no-sandbox');
      const headlessLinux = process.platform === 'linux' && !env.DISPLAY;
      if (headlessLinux) args.unshift('-a', electron);
      const result = await runShellSubprocess(headlessLinux ? 'xvfb-run' : electron, args,
        { env, timeout: 30000, logDir: directory, windowsHide: true });
      assertShellSubprocess(result);
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
