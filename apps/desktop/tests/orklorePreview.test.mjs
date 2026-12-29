import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

if (process.versions.electron) {
  const { app, BrowserWindow } = await import("electron");
  app.disableHardwareAcceleration();
  app.whenReady().then(async () => {
    try {
      const win = new BrowserWindow({ show: false, width: 390, height: 810,
        webPreferences: { partition: "orklore-test", sandbox: true } });
      const page = new URL("./fixtures/orklorePreview.html", import.meta.url);
      const unexpected = [];
      win.webContents.session.webRequest.onBeforeRequest((request, callback) => {
        const cancel = request.url !== page.href;
        if (cancel) unexpected.push(request.url);
        callback({ cancel });
      });
      const read = code => win.webContents.executeJavaScript(code);
      const click = id => read(`document.getElementById("${id}").click()`);
      const off = async () => {
        assert.equal(await read('document.querySelector("#scope").textContent'), "");
        assert.equal(await read('document.querySelector("#state").textContent'), "Sharing off");
        assert.equal(await read('document.querySelector("input:checked")'), null);
        assert.equal(await read('document.querySelector("#active").hidden'), true);
      };
      await win.loadURL(page.href);
      await off();
      const invitation = await read("document.body.innerText");
      assert.match(invitation, /Help improve OrkWorks\?/);
      assert.match(invitation, /OrkWorks would send usage statistics to OrkLore, a research project/);
      assert.match(invitation, /code, prompts and repository names/);
      assert.doesNotMatch(invitation, /Study 01|first-pass|instruction-scoping-v1/i);
      assert.equal(await read('document.querySelector("#example").textContent'), "Learn more");
      await click("example");
      assert.match(await read("document.body.innerText"), /Only share statistics from projects where you have permission to do so/i);
      assert.equal(await read('document.querySelector("#example").getAttribute("aria-expanded")'), "true");
      assert.equal(await read('document.querySelector("#report details").open'), false);
      await read('document.querySelector("#report summary").click()');
      assert.deepEqual(await read('JSON.parse(document.querySelector("pre").textContent)'), {
        study: "instruction-scoping-v1",
        before: { eligible: 42, known: 40, passed_first: 24 },
        after: { eligible: 44, known: 40, passed_first: 30 },
      });
      assert.match(await read("document.body.innerText"), /15 percentage points/);
      await off();
      await click("example");
      assert.equal(await read('document.querySelector("#report").hidden'), true);
      assert.equal(await read('document.querySelector("#example").textContent'), "Learn more");
      await click("decline");
      await off();
      await click("restart");
      await click("choose");
      assert.equal(await read('document.querySelector("#join").disabled'), true);
      assert.equal(await read('document.querySelector("dialog input:disabled")'), null);
      assert.doesNotMatch(await read('document.querySelector("dialog").innerText'), /organization|organisation/i);
      await click("atlas");
      assert.equal(await read('document.querySelector("#join").disabled'), false);
      assert.equal(await read('document.querySelector("dialog").scrollWidth > document.querySelector("dialog").clientWidth'), false);
      await click("shared");
      assert.equal(await read('document.querySelectorAll("input:checked").length'), 2);
      await click("cancel");
      await off();
      await click("choose");
      await click("atlas");
      await click("atlas");
      assert.equal(await read('document.querySelector("#join").disabled'), true);
      await click("atlas");
      await click("shared");
      await click("join");
      const selected = () => read('Array.from(document.querySelectorAll("#selection option"), o => o.value)');
      const payload = () => read('document.querySelector("pre").textContent');
      assert.deepEqual(await selected(), ["atlas-cli", "studio-api"]);
      assert.equal(await read('document.querySelector("#activeTitle").textContent'), "2 workspaces in the demo");
      const first = await payload();
      await read('document.querySelector("#selection").selectedIndex = 1; document.querySelector("#selection").dispatchEvent(new Event("change"))');
      const second = await payload();
      assert.notEqual(first, second);
      assert.doesNotMatch(first + second, /atlas-cli|studio-api/);
      const confirmation = () => read('document.querySelector("#confirmStop:modal")?.innerText');
      await click("stop");
      assert.match(await confirmation(), /studio-api/);
      assert.doesNotMatch(await confirmation(), /atlas-cli/);
      assert.equal(await read("document.activeElement.id"), "keep");
      await click("keep");
      assert.equal(await confirmation(), undefined);
      assert.deepEqual(await selected(), ["atlas-cli", "studio-api"]);
      assert.equal(await payload(), second);
      await click("stop");
      await click("confirm");
      assert.deepEqual(await selected(), ["atlas-cli"]);
      assert.equal(await payload(), first);
      assert.equal(await read('document.querySelector("#stop").hidden'), true);
      await click("withdraw");
      assert.match(await confirmation(), /atlas-cli/);
      await click("confirm");
      await off();
      await click("restart");
      for (const action of ["withdraw", "reload"]) {
        await click("choose");
        await click("fern");
        await click("shared");
        assert.equal(await read('document.querySelector("#join").disabled'), false);
        assert.equal(await read('document.querySelector("#active").hidden'), true);
        assert.match(await read("document.body.innerText"), /only your own/i);
        await click("join");
        assert.deepEqual(await selected(), ["fern-notes", "studio-api"]);
        assert.doesNotMatch(await read('document.querySelector("pre").textContent'), /studio-api/);
        assert.equal(await read('document.querySelector("#active").hidden'), false);
        assert.equal(await read("document.documentElement.scrollWidth > innerWidth"), false);
        if (action === "reload") await win.loadURL(page.href);
        else {
          await click("withdraw");
          const text = await confirmation();
          assert.match(text, /all selected workspaces.*fern-notes, studio-api/i);
          assert.match(text, /local data/i);
          assert.match(text, /request deletion/i);
          assert.match(text, /irreversibly anonymized/i);
          assert.match(text, /nothing was sent/i);
          await read('document.querySelector("#confirmStop").requestClose()');
          assert.equal(await confirmation(), undefined);
          assert.deepEqual(await selected(), ["fern-notes", "studio-api"]);
          await click("withdraw");
          await click("confirm");
        }
        await off();
        assert.equal(await read('document.querySelector("#selection").textContent'), "");
        if (action !== "reload") await click("restart");
      }
      assert.equal(await read("localStorage.length + sessionStorage.length"), 0);
      assert.deepEqual(unexpected, []);
      app.exit(0);
    } catch (error) {
      console.error(error);
      app.exit(1);
    }
  });
} else {
  const { test } = await import("node:test");
  test("OrkLore sample requires an explicit choice and clears simulated participation", () => {
    const electron = createRequire(import.meta.url)("electron");
    const env = { ...process.env };
    delete env.ELECTRON_RUN_AS_NODE;
    const args = [fileURLToPath(import.meta.url)];
    if (process.platform === "linux") args.unshift("--no-sandbox");
    const headless = process.platform === "linux" && !env.DISPLAY;
    if (headless) args.unshift("-a", electron);
    const child = spawnSync(headless ? "xvfb-run" : electron, args, { env, encoding: "utf8", timeout: 60000 });
    assert.ifError(child.error);
    assert.equal(child.status, 0, child.stdout + child.stderr);
  });
}
