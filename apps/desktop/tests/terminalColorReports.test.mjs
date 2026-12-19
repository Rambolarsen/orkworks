import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { assertShellSubprocess, classifyShellSubprocessTimeout, runShellSubprocess } from "./fixtures/shellSubprocess.mjs";

const require = createRequire(import.meta.url);

async function exerciseTerminal() {
  const theme = { foreground: "#1f2328", background: "#f7f8f9", cursor: "#112233" };
  const reports = [];
  const term = new window.Terminal({ theme, suppressForegroundBackgroundReports: true });
  term.open(document.querySelector("#terminal"));
  term.onData(data => reports.push(data));
  const write = data => new Promise(resolve => term.write(data, resolve));
  const osc = (code, payload, end = "\x07") => "\x1b]" + code + ";" + payload + end;
  const st = "\x1b\\";
  const replyShapedPaste = osc(11, "rgb:f7f7/f8f8/f9f9", st);

  const output = [
    osc(10, "?"),
    "\x1b]11;", "?", "\x1b", "\\",
    osc(10, "?;?", st),
    osc("011", "?"),
    osc(10, "#123456;?"),
  ];
  for (const chunk of output) await write(chunk);
  for (const chunk of output) await write(chunk);
  await write(osc(12, "?"));
  term.input("typed", true);
  term.paste(replyShapedPaste);
  const managed = reports.splice(0);

  term.options.suppressForegroundBackgroundReports = false;
  await write(osc(10, "?"));
  term.options.suppressForegroundBackgroundReports = true;
  await write("\x1b]110\x07" + osc(10, "?"));
  term.options.suppressForegroundBackgroundReports = false;
  await write(osc(10, "?"));
  const mutationAndReset = reports.splice(0);
  term.dispose();

  const legacy = new window.Terminal({ theme });
  legacy.open(document.querySelector("#terminal"));
  legacy.onData(data => reports.push(data));
  await new Promise(resolve => legacy.write(osc(11, "?"), resolve));
  legacy.dispose();
  return { managed, mutationAndReset, legacy: reports, replyShapedPaste };
}

if (process.versions.electron) {
  const progress = stage => console.error("[color-reports]", stage);
  progress("importing Electron");
  const { app, BrowserWindow } = require("electron");
  app.on("quit", (_event, code) => progress(`app quit: ${code}`));
  process.on("exit", code => progress(`process exit: ${code}`));
  app.setPath("userData", process.env.ORKWORKS_COLOR_REPORT_PROFILE);
  app.disableHardwareAcceleration();
  progress("waiting for app ready");
  app.whenReady().then(async () => {
    progress("creating window");
    const bundleDir = dirname(require.resolve("@xterm/xterm"));
    const window = new BrowserWindow({
      show: false,
      webPreferences: { sandbox: true, backgroundThrottling: false },
    });
    try {
      progress("loading fixture");
      await window.loadURL('data:text/html,<meta charset=utf-8><div id="terminal"></div>');
      for (const bundle of ["xterm.js", "xterm.mjs"]) {
        const source = readFileSync(join(bundleDir, bundle), "utf8");
        progress(`evaluate: load ${bundle}`);
        if (bundle.endsWith(".mjs")) {
          const url = "data:text/javascript;base64," + Buffer.from(source).toString("base64");
          await window.webContents.executeJavaScript(
            "import(" + JSON.stringify(url) + ").then(module => { window.Terminal = module.Terminal; })",
          );
        } else {
          await window.webContents.executeJavaScript(source);
        }
        progress(`evaluate: color reports in ${bundle}`);
        const result = await window.webContents.executeJavaScript("(" + exerciseTerminal.toString() + ")()");
        assert.deepEqual(result.managed, [
          "\x1b]12;rgb:1111/2222/3333\x1b\\",
          "typed",
          result.replyShapedPaste,
        ], bundle);
        assert.deepEqual(result.mutationAndReset, [
          "\x1b]10;rgb:1212/3434/5656\x1b\\",
          "\x1b]10;rgb:1f1f/2323/2828\x1b\\",
        ], bundle);
        assert.deepEqual(result.legacy, ["\x1b]11;rgb:f7f7/f8f8/f9f9\x1b\\"], bundle);
        progress(`passed: ${bundle}`);
      }
    } finally {
      progress("destroying window");
      window.destroy();
    }
    progress("exiting app: 0");
    app.exit(0);
  }).catch(error => {
    console.error(error);
    app.exit(1);
  });
} else {
  test("both pinned xterm bundles suppress only foreground and background reports", async () => {
    const directory = mkdtempSync(join(tmpdir(), "orkworks-color-report-"));
    try {
      const electron = require("electron");
      const env = { ...process.env, ORKWORKS_COLOR_REPORT_PROFILE: join(directory, "profile") };
      delete env.ELECTRON_RUN_AS_NODE;
      const args = [fileURLToPath(import.meta.url)];
      if (process.platform === "linux") args.unshift("--no-sandbox");
      const headlessLinux = process.platform === "linux" && !env.DISPLAY;
      if (headlessLinux) args.unshift("-a", electron);
      const result = await runShellSubprocess(headlessLinux ? "xvfb-run" : electron, args, {
        env,
        logDir: directory,
      });
      assertShellSubprocess(result);

      // Window destruction itself counts as work. Only use the log prefix
      // available while the first bundle is still under test.
      const firstPass = result.stderr.indexOf("[color-reports] passed: xterm.js");
      assert.ok(firstPass >= 0, "missing xterm.js completion marker");
      assert.ok(result.stderr.indexOf("[color-reports] passed: xterm.mjs") > firstPass,
        "missing xterm.mjs completion marker after xterm.js");
      const duringChecks = classifyShellSubprocessTimeout({
        lifecycle: result.lifecycle,
        stderr: result.stderr.slice(0, firstPass),
      });
      assert.equal(duringChecks.boundary, "renderer-work-watchdog");
      assert.equal(duringChecks.markers.startup, true);
    } finally {
      rmSync(directory, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 });
    }
  });
}
