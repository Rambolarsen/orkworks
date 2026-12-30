import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

if (!process.versions.electron) {
  const { test } = await import("node:test");
  test("restart demo restores only the same workspace and sharing scope", t => {
    const profile = mkdtempSync(join(tmpdir(), "orklore-restart-"));
    t.after(() => rmSync(profile, { recursive: true, force: true }));
    const electron = createRequire(import.meta.url)("electron");
    const env = { ...process.env };
    delete env.ELECTRON_RUN_AS_NODE;
    for (const phase of ["decide", "recover", "withdrawn", "reset"]) {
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
    if (phase !== "recover") await off();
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
      assert.equal(await read("localStorage.length"), 1);
    } else if (phase === "recover") {
      assert.deepEqual(await read("Array.from(selection.options, option => option.value)"), ["fern-notes"]);
      assert.match(await read("document.body.innerText"), /declined.*atlas-cli/i);
      await switchTo("studio-api");
      assert.match(await read("document.body.innerText"), /stopped.*studio-api/i);
      await switchTo("fern-notes");
      assert.equal(await read('document.querySelector("#current").hidden'), false);
      assert.equal(await read('document.querySelector("#invite").hidden'), true);
      assert.equal(await read('document.querySelector("pre").textContent'), "");
      await click("stopCurrent");
      await click("confirm");
      await off();
    } else if (phase === "withdrawn") {
      await switchTo("fern-notes");
      assert.match(await read("document.body.innerText"), /stopped.*fern-notes/i);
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
      for (const old of ["joined", "joined:v0"]) {
        const previous = JSON.stringify({ "atlas-cli": old });
        await read(`localStorage.setItem("orklore-demo-v1", ${JSON.stringify(previous)})`);
        await win.loadFile(page, { query: { restartDemo: "1" } });
        await off();
        assert.match(await read("document.body.innerText"), /review.*atlas-cli/i);
        await click("resetDemo");
      }
      for (const invalid of ["{", '{"foreign":"joined"}', '{"atlas-cli":"yes"}']) {
        await read(`localStorage.setItem("orklore-demo-v1", ${JSON.stringify(invalid)})`);
        await win.loadFile(page, { query: { restartDemo: "1" } });
        await off();
        assert.equal(await read('document.querySelector("#invite").hidden'), true);
        await click("resetDemo");
      }
      for (const removalFails of [false, true]) {
        await click("choose");
        await click("join");
        await read('Storage.prototype.setItem = () => { throw new Error("unavailable") }; void 0');
        if (removalFails) await read('Storage.prototype.removeItem = () => { throw new Error("unavailable") }; void 0');
        await click("stopCurrent");
        await click("confirm");
        await off();
        assert.match(await read("document.body.innerText"), removalFails ? /may return/i : /choices were cleared/i);
        if (!removalFails) assert.equal(await read("localStorage.length"), 0);
        await win.loadFile(page, { query: { restartDemo: "1" } });
        if (!removalFails) await off();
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
