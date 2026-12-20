import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { assertShellSubprocess, classifyShellSubprocessTimeout, runShellSubprocess } from "./fixtures/shellSubprocess.mjs";

const require = createRequire(import.meta.url);

if (process.versions.electron) {
  const progress = (stage) => console.error("[shell-fixture]", stage);
  progress("importing Electron");
  const { app, BrowserWindow } = require("electron");
  app.on("will-quit", () => progress("app will-quit"));
  app.on("quit", (_event, code) => progress(`app quit: ${code}`));
  process.on("exit", (code) => progress(`process exit: ${code}`));
  const uiDir = process.env.ORKWORKS_LIVE_TERMINAL_UI_DIR;
  app.disableHardwareAcceleration();
  app.setPath("userData", join(uiDir, "profile"));
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const win = new BrowserWindow({
      show: false,
      width: 1200,
      height: 800,
      webPreferences: { backgroundThrottling: false, partition: "orkworks-terminal-test" },
    });
    const evaluate = async (source) => {
      try {
        return await win.webContents.executeJavaScript(source);
      } catch (error) {
        throw new Error(`Renderer evaluation failed: ${source}`, { cause: error });
      }
    };
    win.webContents.on("console-message", (event) => {
      if (event.level === "error") console.error(event.message);
    });
    const wait = async (source, timeoutMs = 6000) => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        if (await evaluate(source)) return;
        await new Promise((resolve) => setTimeout(resolve, 20));
      }
      throw new Error(
        `Timed out: ${source}\nErrors: ${JSON.stringify(await evaluate("window.fixture?.errors ?? []"))}\nInputs: ${JSON.stringify(await evaluate("window.fixture?.inputs ?? []"))}`,
      );
    };
    const settle = () =>
      evaluate("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))");

    try {
      assert.equal(win.webContents.session.isPersistent(), false, "terminal fixtures must use an in-memory renderer session");
      progress("loading fixture");
      await win.loadFile(join(uiDir, "index.html"));
      progress("waiting for renderer");
      await wait("window.fixture?.ready && !!document.querySelector('.xterm-helper-textarea')");
      progress("evaluate: bracketed paste and focus");
      // Enable bracketed-paste mode and wait until xterm.js parses the async write.
      await evaluate("fixture.enableBracketedPaste('11111111-1111-4111-8111-111111111111')");
      await wait("fixture.isBracketedPasteEnabled('11111111-1111-4111-8111-111111111111')");
      await wait("fixture.hasTerminalFocus()");

      progress("evaluate: local file drop");
      // 1. Local file drag-and-drop: non-file drags stay inactive after render settle;
      //    file dragenter/dragover activates highlight; drop sends quoted paths via xterm.paste without Enter.
      await evaluate(`(() => {
        const shell = document.querySelector('.terminal-shell');
        const dt = new DataTransfer();
        dt.setData('text/plain', 'dragged text');
        shell.dispatchEvent(new DragEvent('dragenter', { bubbles: true, cancelable: true, dataTransfer: dt }));
      })()`);
      await settle();
      assert.equal(
        await evaluate("document.querySelector('.terminal-shell')?.getAttribute('data-terminal-drop-active')"),
        null,
        "non-file drags must not highlight the terminal",
      );

      const overPrevented = await evaluate(`(() => {
        const shell = document.querySelector('.terminal-shell');
        const dt = new DataTransfer();
        dt.items.add(fixture.makeLocalFile('Screenshot café 2026.png', '/Users/alice/Desktop/Screenshot café 2026.png'));
        shell.dispatchEvent(new DragEvent('dragenter', { bubbles: true, cancelable: true, dataTransfer: dt }));
        const over = new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: dt });
        shell.dispatchEvent(over);
        return over.defaultPrevented;
      })()`);
      assert.equal(overPrevented, true, "dragover with Files must prevent default");
      await wait("document.querySelector('.terminal-shell')?.getAttribute('data-terminal-drop-active') === 'true'");

      await evaluate(`(() => {
        const shell = document.querySelector('.terminal-shell');
        const dt = new DataTransfer();
        dt.items.add(fixture.makeLocalFile('Screenshot café 2026.png', '/Users/alice/Desktop/Screenshot café 2026.png'));
        dt.items.add(fixture.makeLocalFile('$(whoami).log', '/tmp/$(whoami).log'));
        shell.dispatchEvent(new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt }));
      })()`);
      await wait("document.querySelector('.terminal-shell')?.getAttribute('data-terminal-drop-active') === null");
      await wait("fixture.inputs.length === 1");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~'/Users/alice/Desktop/Screenshot café 2026.png' '/tmp/$(whoami).log' \x1b[201~",
      });
      assert.equal(await evaluate("fixture.attachCalls.length"), 0, "local file drop must not upload to sidecar");

      progress("evaluate: screenshot paste");
      // 2. In-memory clipboard PNG screenshot paste -> real createImageBitmap -> attachLiveSessionImages -> xterm.paste.
      const shotPrevented = await evaluate("fixture.pasteClipboard([fixture.makePngFile('image.png')], '')");
      assert.equal(shotPrevented, true, "image-only paste must be intercepted before xterm text-only paste");
      await wait("fixture.inputs.length === 1");
      assert.equal(await evaluate("fixture.attachCalls.length"), 1);
      const call = await evaluate("fixture.attachCalls[0]");
      assert.equal(call.baseUrl, "http://127.0.0.1:4321");
      assert.equal(call.options.workspacePath, "/Users/alice/workspace");
      assert.equal(call.options.sessionId, "11111111-1111-4111-8111-111111111111");
      assert.equal(call.options.images.length, 1);
      assert.equal(call.options.images[0].mimeType, "image/png");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~/Users/alice/.orkworks/session-images/11111111-1111-4111-8111-111111111111/live-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.png \x1b[201~",
      });

      progress("evaluate: rich clipboard paste");
      // 3. Rich-app clipboard (text/plain + in-memory image preview) -> normal text paste wins, no upload.
      const richPrevented = await evaluate("fixture.pasteClipboard([fixture.makePngFile('preview.png')], 'SELECT 1;')");
      assert.equal(richPrevented, false, "rich-app text+image clipboard must pass through to normal text paste");
      await wait("fixture.inputs.length === 1");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~SELECT 1;\x1b[201~",
      });
      assert.equal(await evaluate("fixture.attachCalls.length"), 1, "rich-app text+image paste must not upload");

      progress("evaluate: local file paste");
      // 4. Finder file copy (text/plain equals basename + local File) -> pastes quoted full path, no upload.
      const finderPrevented = await evaluate(
        "fixture.pasteClipboard([fixture.makeLocalFile('Screenshot café.png', '/Users/alice/Desktop/Screenshot café.png')], 'Screenshot café.png')",
      );
      assert.equal(finderPrevented, true, "Finder file copy must be intercepted for full-path paste");
      await wait("fixture.inputs.length === 1");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~'/Users/alice/Desktop/Screenshot café.png' \x1b[201~",
      });
      assert.equal(await evaluate("fixture.attachCalls.length"), 1, "Finder file copy must not upload");

      progress("evaluate: corrupt image notice");
      // 5. Corrupt image paste -> accessible role="status" inline notice without stealing focus;
      //    focusing and clicking dismiss genuinely restores focus to xterm's textarea.
      await evaluate("fixture.pasteClipboard([new File([new Uint8Array([1, 2, 3, 4])], 'bad.png', { type: 'image/png' })], '')");
      await wait("!!document.querySelector('.terminal-attachment-notice[role=status]')");
      const noticeText = await evaluate("document.querySelector('.terminal-attachment-notice')?.textContent ?? ''");
      assert.match(noticeText, /PNG, JPEG, or WebP/);
      assert.equal(await evaluate("fixture.hasTerminalFocus()"), true, "inline error notice must not steal terminal focus");
      const buttonFocused = await evaluate(`(() => {
        const btn = document.querySelector('.terminal-attachment-notice-dismiss');
        btn.focus();
        const focused = document.activeElement === btn;
        btn.click();
        return focused;
      })()`);
      assert.equal(buttonFocused, true, "dismiss button should take focus before click to verify focus restoration");
      await wait("!document.querySelector('.terminal-attachment-notice')");
      assert.equal(await evaluate("fixture.hasTerminalFocus()"), true, "dismissing notice must restore terminal focus");

      progress("evaluate: header attachment");
      // 5b. Header Attach image button: local file pick, input reset + focus return, repeated selection, shared busy lock, and corrupt file error.
      assert.equal(await evaluate("document.querySelector('[data-attach-terminal-image]')?.getAttribute('aria-label')"), "Attach image");
      await evaluate("document.querySelector('[data-attach-terminal-image]')?.focus()");
      assert.equal(await evaluate("fixture.hasTerminalFocus()"), false, "focus moves to header button before file pick");
      await evaluate("fixture.pickHeaderFiles([fixture.makeLocalFile('Diagram café.png', '/Users/alice/Desktop/Diagram café.png')])");
      await wait("fixture.inputs.length === 1");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~'/Users/alice/Desktop/Diagram café.png' \x1b[201~",
      });
      assert.equal(await evaluate("fixture.attachCalls.length"), 1, "local file pick pastes path without sidecar upload");
      assert.equal(
        await evaluate("document.querySelector('[data-attach-terminal-image] + input[type=file]')?.value"),
        "",
        "file input value must reset synchronously on change so re-picking the same file fires change",
      );
      assert.equal(await evaluate("fixture.hasTerminalFocus()"), true, "attaching from header button must return focus to terminal");
      // Picking the exact same file again works after input reset.
      await evaluate("fixture.pickHeaderFiles([fixture.makeLocalFile('Diagram café.png', '/Users/alice/Desktop/Diagram café.png')])");
      await wait("fixture.inputs.length === 1");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~'/Users/alice/Desktop/Diagram café.png' \x1b[201~",
      });
      // Non-local picker upload holds the shared per-session lock so concurrent CenterPanel paste sees busy notice.
      await evaluate("fixture.holdNextAttach = true");
      await evaluate("fixture.pickHeaderFiles([fixture.makePngFile('picked.png')])");
      await wait("typeof fixture.resolveHeldAttach === 'function' && document.querySelector('[data-attach-terminal-image]')?.disabled === true");
      await evaluate("fixture.pasteClipboard([fixture.makePngFile('concurrent.png')], '')");
      await wait("document.querySelector('.terminal-attachment-notice[role=status]')?.textContent.includes('Still saving')");
      await evaluate("(() => { const r = fixture.resolveHeldAttach; fixture.resolveHeldAttach = null; r({ paths: ['/Users/alice/.orkworks/session-images/11111111-1111-4111-8111-111111111111/live-picked.png'] }); })()");
      await wait("fixture.inputs.length === 1 && document.querySelector('[data-attach-terminal-image]')?.disabled === false");
      assert.deepEqual(await evaluate("fixture.inputs.shift()"), {
        sessionId: "11111111-1111-4111-8111-111111111111",
        data: "\x1b[200~/Users/alice/.orkworks/session-images/11111111-1111-4111-8111-111111111111/live-picked.png \x1b[201~",
      });
      // Corrupt in-memory pick surfaces error through onError callback without sticking busy state.
      await evaluate("fixture.pickHeaderFiles([new File([new Uint8Array([9, 8, 7])], 'corrupt.png', { type: 'image/png' })])");
      await wait("fixture.headerErrors.length === 1");
      assert.match(await evaluate("fixture.headerErrors.shift()"), /PNG, JPEG, or WebP/);
      assert.equal(await evaluate("document.querySelector('[data-attach-terminal-image]')?.disabled"), false);

      progress("evaluate: session switch fence");
      // 6a. Mounted live session-switch fence (CenterPanel stays mounted, matching TerminalPanel):
      //     switching from Session A to Session B while Session A's attach is pending drops the late paste.
      await evaluate("fixture.holdNextAttach = true");
      await evaluate("fixture.pasteClipboard([fixture.makePngFile('late-switch.png')], '')");
      await wait("typeof fixture.resolveHeldAttach === 'function'");
      await evaluate("fixture.switchSession('22222222-2222-4222-8222-222222222222')");
      await wait("fixture.activeSockets.includes('22222222-2222-4222-8222-222222222222')");
      await evaluate("(() => { const r = fixture.resolveHeldAttach; fixture.resolveHeldAttach = null; r({ paths: ['/tmp/late-switch.png'] }); })()");
      await settle();
      await new Promise((resolve) => setTimeout(resolve, 100));
      assert.deepEqual(
        await evaluate("fixture.inputs"),
        [],
        "late attach resolution after mounted session switch must not paste into either session",
      );

      progress("evaluate: unmount fence");
      // 6b. Unmount fence (matching ApplicationShell keyed TerminalPanel unmount):
      //     unmounting CenterPanel while Session B's attach is pending drops the late paste.
      await evaluate("fixture.holdNextAttach = true");
      await evaluate("fixture.pasteClipboard([fixture.makePngFile('late-unmount.png')], '')");
      await wait("typeof fixture.resolveHeldAttach === 'function'");
      await evaluate("fixture.setMounted(false)");
      await wait("!document.querySelector('.terminal-shell')");
      await evaluate("(() => { const r = fixture.resolveHeldAttach; fixture.resolveHeldAttach = null; r({ paths: ['/tmp/late-unmount.png'] }); })()");
      await settle();
      await new Promise((resolve) => setTimeout(resolve, 100));
      assert.deepEqual(
        await evaluate("fixture.inputs"),
        [],
        "late attach resolution after CenterPanel unmount must not paste into hidden session",
      );

      progress("evaluate: starting terminal gate");
      // 7. Read-only / starting terminal gate: dragenter/dragover prevents default without highlighting after settle,
      //    and drop prevents default with no WebSocket input.
      await evaluate("fixture.setMounted(true); fixture.setStarting(true);");
      await wait("!!document.querySelector('.terminal-starting-overlay')");
      const startingOverPrevented = await evaluate(`(() => {
        const shell = document.querySelector('.terminal-shell');
        const dt = new DataTransfer();
        dt.items.add(fixture.makeLocalFile('blocked.png', '/tmp/blocked.png'));
        shell.dispatchEvent(new DragEvent('dragenter', { bubbles: true, cancelable: true, dataTransfer: dt }));
        const over = new DragEvent('dragover', { bubbles: true, cancelable: true, dataTransfer: dt });
        shell.dispatchEvent(over);
        return over.defaultPrevented;
      })()`);
      assert.equal(startingOverPrevented, true, "starting terminal still blocks default file dragover navigation");
      await settle();
      assert.equal(
        await evaluate("document.querySelector('.terminal-shell')?.getAttribute('data-terminal-drop-active')"),
        null,
        "starting terminal must not show drop highlight",
      );
      const startingDropPrevented = await evaluate(`(() => {
        const shell = document.querySelector('.terminal-shell');
        const dt = new DataTransfer();
        dt.items.add(fixture.makeLocalFile('blocked.png', '/tmp/blocked.png'));
        const drop = new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: dt });
        shell.dispatchEvent(drop);
        return drop.defaultPrevented;
      })()`);
      assert.equal(startingDropPrevented, true, "starting terminal still blocks default file drop navigation");
      await settle();
      assert.deepEqual(await evaluate("fixture.inputs"), []);
      assert.deepEqual(await evaluate("fixture.errors"), []);
    } catch (error) {
      console.error(error);
      progress("destroying window");
      win.destroy();
      progress("exiting app: 1");
      app.exit(1);
      return;
    }
    progress("assertions passed");
    progress("destroying window");
    win.destroy();
    progress("exiting app: 0");
    app.exit(0);
  }).catch((error) => {
    console.error(error);
    progress("exiting app: 1");
    app.exit(1);
  });
} else {
  const { default: test } = await import("node:test");
  test("live terminal: real Electron CenterPanel drop, clipboard paste, inline notice, and switch/unmount fences", async () => {
    const { build } = await import("esbuild");
    const directory = mkdtempSync(join(tmpdir(), "orkworks-live-terminal-ui-"));
    try {
      const bundle = await build({
        stdin: {
          resolveDir: fileURLToPath(new URL("../", import.meta.url)),
          loader: "tsx",
          contents: `
            import React, { useState } from 'react';
            import { createRoot } from 'react-dom/client';
            import CenterPanel from './src/components/CenterPanel';
            import AttachTerminalImageButton from './src/components/AttachTerminalImageButton';
            import { getTerminal } from './src/terminalStore';
            import './src/styles/tokens.css';
            import './src/App.css';

            const PNG_BASE64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
            const filePaths = new WeakMap();
            const sockets = new Map();
            const fixture = {
              ready: false,
              inputs: [],
              attachCalls: [],
              headerErrors: [],
              activeSockets: [],
              errors: [],
              holdNextAttach: false,
              resolveHeldAttach: null,
              makePngFile(name) {
                const bytes = Uint8Array.from(atob(PNG_BASE64), (c) => c.charCodeAt(0));
                return new File([bytes], name, { type: 'image/png' });
              },
              makeLocalFile(name, localPath) {
                const file = fixture.makePngFile(name);
                filePaths.set(file, localPath);
                return file;
              },
              enableBracketedPaste(sessionId) {
                const ws = sockets.get(sessionId);
                if (!ws) throw new Error('missing socket for ' + sessionId);
                ws.emitBytes(new TextEncoder().encode('\\x1b[?2004h'));
              },
              isBracketedPasteEnabled(sessionId) {
                return Boolean(getTerminal(sessionId)?.terminal.modes.bracketedPasteMode);
              },
              hasTerminalFocus() {
                return document.activeElement?.classList?.contains('xterm-helper-textarea') === true;
              },
              pasteClipboard(files, plainText) {
                const target = document.querySelector('.xterm-helper-textarea');
                if (!target) throw new Error('missing xterm helper textarea');
                target.focus();
                const data = new DataTransfer();
                for (const file of files) data.items.add(file);
                if (plainText) data.setData('text/plain', plainText);
                const event = new ClipboardEvent('paste', { bubbles: true, cancelable: true, clipboardData: data });
                target.dispatchEvent(event);
                return event.defaultPrevented;
              },
              pickHeaderFiles(files) {
                const input = document.querySelector('[data-attach-terminal-image] + input[type="file"]');
                if (!input) throw new Error('missing header attach file input');
                const dt = new DataTransfer();
                for (const file of files) dt.items.add(file);
                input.files = dt.files;
                input.dispatchEvent(new Event('change', { bubbles: true }));
              },
            };
            window.fixture = fixture;
            window.addEventListener('error', (event) => fixture.errors.push(event.message));
            window.addEventListener('unhandledrejection', (event) => fixture.errors.push(String(event.reason)));

            class FakeWebSocket {
              static CONNECTING = 0;
              static OPEN = 1;
              static CLOSING = 2;
              static CLOSED = 3;
              readyState = 0;
              bufferedAmount = 0;
              binaryType = 'blob';
              onopen = null;
              onmessage = null;
              onclose = null;
              onerror = null;
              constructor(url) {
                this.url = String(url);
                const match = this.url.match(/\\/sessions\\/([^/]+)\\/terminal/);
                this.sessionId = match ? decodeURIComponent(match[1]) : 'unknown';
                sockets.set(this.sessionId, this);
                queueMicrotask(() => {
                  if (this.readyState !== 0) return;
                  this.readyState = 1;
                  if (!fixture.activeSockets.includes(this.sessionId)) fixture.activeSockets.push(this.sessionId);
                  this.onopen?.(new Event('open'));
                  this.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'replay-start', cursor: 0 }) }));
                  this.onmessage?.(new MessageEvent('message', { data: JSON.stringify({ type: 'replay-end', cursor: 0 }) }));
                  fixture.ready = true;
                });
              }
              emitBytes(uint8) {
                const copy = uint8.buffer.slice(uint8.byteOffset, uint8.byteOffset + uint8.byteLength);
                this.onmessage?.(new MessageEvent('message', { data: copy }));
              }
              send(payload) {
                if (typeof payload !== 'string') return;
                try {
                  const parsed = JSON.parse(payload);
                  if (parsed.type === 'input' && typeof parsed.data === 'string') {
                    fixture.inputs.push({ sessionId: this.sessionId, data: parsed.data });
                  }
                } catch {}
              }
              close() {
                this.readyState = 3;
              }
            }
            window.WebSocket = FakeWebSocket;

            window.orkworks = {
              platform: 'darwin',
              getBackendUrl: async () => 'http://127.0.0.1:4321',
              getBackendToken: () => 'renderer-token',
              openExternalLink: async () => {},
              getPathForFile: (file) => filePaths.get(file) ?? '',
              attachLiveSessionImages: async (baseUrl, options) => {
                fixture.attachCalls.push({ baseUrl, options });
                if (fixture.holdNextAttach) {
                  fixture.holdNextAttach = false;
                  return new Promise((resolve) => {
                    fixture.resolveHeldAttach = resolve;
                  });
                }
                return {
                  paths: options.images.map(
                    () => '/Users/alice/.orkworks/session-images/' + options.sessionId + '/live-aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee.png',
                  ),
                };
              },
            };

            function App() {
              const [sessionId, setSessionId] = useState('11111111-1111-4111-8111-111111111111');
              const [starting, setStarting] = useState(false);
              const [mounted, setMounted] = useState(true);
              fixture.switchSession = (nextId) => setSessionId(nextId);
              fixture.setStarting = (nextStarting) => setStarting(nextStarting);
              fixture.setMounted = (nextMounted) => setMounted(nextMounted);
              return (
                <div style={{ width: '100vw', height: '100vh', display: 'flex', flexDirection: 'column' }}>
                  {mounted && !starting && (
                    <div className="shell-session-controls">
                      <AttachTerminalImageButton
                        key={sessionId}
                        sessionId={sessionId}
                        workspaceIdentity="/Users/alice/workspace"
                        onError={(message) => fixture.headerErrors.push(message)}
                      />
                    </div>
                  )}
                  <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
                    {mounted && (
                      <CenterPanel
                        backendStatus="connected"
                        sessionId={sessionId}
                        workspaceIdentity="/Users/alice/workspace"
                        starting={starting}
                        onBackendUnavailable={() => {}}
                        onRetryBackend={() => {}}
                      />
                    )}
                  </div>
                </div>
              );
            }
            createRoot(document.getElementById('root')).render(<App />);
          `,
        },
        bundle: true,
        write: false,
        outdir: directory,
        format: "iife",
        platform: "browser",
        define: { "process.env.NODE_ENV": '"development"' },
      });
      const appHtml = readFileSync(new URL("../index.html", import.meta.url), "utf8");
      const cspMeta = appHtml.match(/<meta\s+http-equiv="Content-Security-Policy"[^>]*>/i)?.[0];
      assert.ok(cspMeta, "Application CSP must be present in the browser fixture");
      writeFileSync(join(directory, "fixture.css"), bundle.outputFiles.find((file) => file.path.endsWith(".css")).text);
      writeFileSync(join(directory, "fixture.js"), bundle.outputFiles.find((file) => file.path.endsWith(".js")).text);
      writeFileSync(
        join(directory, "index.html"),
        `<!DOCTYPE html><html><head>${cspMeta}<link rel="stylesheet" href="fixture.css"></head><body style="margin:0"><div id="root"></div><script src="fixture.js"></script></body></html>`,
      );
      const env = { ...process.env, ORKWORKS_LIVE_TERMINAL_UI_DIR: directory };
      delete env.ELECTRON_RUN_AS_NODE;
      const electron = require("electron");
      const headless = process.platform === "linux" && !env.DISPLAY;
      const args = [fileURLToPath(import.meta.url)];
      if (process.platform === "linux") args.unshift("--no-sandbox");
      if (headless) args.unshift("-a", electron);
      const result = await runShellSubprocess(headless ? "xvfb-run" : electron, args, {
        env,
        logDir: directory,
      });
      assertShellSubprocess(result);
      const paste = result.stderr.indexOf("[shell-fixture] evaluate: screenshot paste");
      assert.ok(paste >= 0, "missing screenshot paste marker");
      assert.ok(result.stderr.indexOf("[shell-fixture] assertions passed") > paste,
        "fixture exited before completing drop and paste checks");
      const duringDrop = classifyShellSubprocessTimeout({
        lifecycle: result.lifecycle,
        stderr: result.stderr.slice(0, paste),
      });
      assert.equal(duringDrop.markers.startup, true);
      assert.equal(duringDrop.boundary, "renderer-work-watchdog");
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
