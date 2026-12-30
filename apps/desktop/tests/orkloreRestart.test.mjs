import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

if (!process.versions.electron) {
  const { test } = await import("node:test");
  test("restart preview remembers decisions without restoring participation", t => {
    const profile = mkdtempSync(join(tmpdir(), "orklore-restart-"));
    t.after(() => rmSync(profile, { recursive: true, force: true }));
    const electron = createRequire(import.meta.url)("electron");
    const env = { ...process.env };
    delete env.ELECTRON_RUN_AS_NODE;
    for (const phase of ["decide", "recover", "reset"]) {
      const args = [fileURLToPath(import.meta.url), profile, phase];
      if (process.platform === "linux") args.unshift("--no-sandbox");
      const headless = process.platform === "linux" && !env.DISPLAY;
      if (headless) args.unshift("-a", electron);
      const child = spawnSync(headless ? "xvfb-run" : electron, args, { env, encoding: "utf8", timeout: 45000 });
      assert.ifError(child.error);
      assert.equal(child.status, 0, phase + child.stdout + child.stderr);
    }
  });
} else {
  const { app, BrowserWindow } = await import("electron");
  const [profile, phase] = process.argv.slice(-2);
  app.setPath("userData", profile);
  app.setPath("sessionData", profile);
  app.disableHardwareAcceleration();
  app.whenReady().then(async () => {
    const win = new BrowserWindow({ show: false, webPreferences: { sandbox: true } });
    const page = fileURLToPath(new URL("fixtures/orklorePreview.html", import.meta.url));
    await win.loadFile(page, { query: { restartDemo: "1" } });
    const read = code => win.webContents.executeJavaScript(code);
    const click = id => read(`document.getElementById("${id}").click()`);
    const switchTo = id => read(`workspace.value = "${id}"; workspace.dispatchEvent(new Event("change"))`);
    const off = async () => {
      assert.equal(await read('selection.length'), 0);
      assert.equal(await read('document.querySelector("#state").textContent'), "Sharing off");
      assert.equal(await read('document.querySelector("pre").textContent'), "");
    };
    await off();
    if (phase === "decide") {
      await click("choose");
      await click("cancel");
      assert.equal(await read("localStorage.length"), 0);
      await click("decline");
      await switchTo("fern-notes");
      await click("choose");
      await click("join");
      await switchTo("studio-api");
      await click("choose");
      await click("join");
      await click("stopCurrent");
      await click("confirm");
      assert.deepEqual(await read('JSON.parse(localStorage.getItem("orklore-demo-v1"))'),
        { "atlas-cli": "declined", "fern-notes": "joined", "studio-api": "withdrawn" });
    } else if (phase === "recover") {
      assert.match(await read("document.body.innerText"), /declined.*atlas-cli/i);
      await switchTo("studio-api");
      assert.match(await read("document.body.innerText"), /stopped.*studio-api/i);
      await switchTo("fern-notes");
      assert.match(await read("document.body.innerText"), /previously.*fern-notes/i);
      await off();
      await click("restart");
      await click("choose");
      await off();
      await click("join");
      assert.equal(await read("selection.value"), "fern-notes");
      await click("resetDemo");
      await off();
    } else {
      assert.equal(await read("localStorage.length"), 0);
      assert.equal(await read('document.querySelector("#invite").hidden'), false);
      for (const invalid of ["{", '{"foreign":"joined"}', '{"atlas-cli":"yes"}']) {
        await read(`localStorage.setItem("orklore-demo-v1", ${JSON.stringify(invalid)})`);
        await win.loadFile(page, { query: { restartDemo: "1" } });
        await off();
        assert.equal(await read('document.querySelector("#invite").hidden'), true);
        await click("resetDemo");
      }
      await read('Storage.prototype.setItem = () => { throw new Error("unavailable") }; void 0');
      await click("choose");
      await click("join");
      await off();
      assert.match(await read("document.body.innerText"), /could not save/i);
    }
    win.webContents.session.flushStorageData();
    app.quit();
  }).catch(error => { console.error(error); app.exit(1); });
}
