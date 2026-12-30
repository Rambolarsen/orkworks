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
      assert.equal(await read('document.querySelector("#workflow").open'), false);
      await read('document.querySelector("#workflow summary").click()');
      const workflow = await read('document.querySelector("#workflow").innerText');
      assert.match(workflow, /Each recommendation counts once/);
      assert.match(workflow, /Reported passes\s+3 of 5\s+3 of 3/);
      assert.match(workflow, /Verification coverage\s+5 of 6\s+3 of 6/);
      assert.match(workflow, /Reviewed with findings\s+2 of 3\s+1 of 3/);
      assert.equal(await read('document.documentElement.scrollWidth <= innerWidth'), true);
      await off();
      await read('document.querySelector("#workflow summary").click()');
      await click("example");
      assert.match(await read("document.body.innerText"), /Only share statistics from projects where you have permission to do so/i);
      assert.equal(await read('document.querySelector("#example").getAttribute("aria-expanded")'), "true");
      assert.equal(await read('document.querySelector("#report details").open'), false);
      await read('document.querySelector("#report summary").click()');
      assert.deepEqual(await read('JSON.parse(document.querySelector("pre").textContent)'), {
        study: "instruction-scoping-v1",
        before: { eligible: 22, known: 20, passed_first: 12 },
        after: { eligible: 24, known: 20, passed_first: 15 },
      });
      const reportText = () => read('document.querySelector("#report").innerText');
      assert.match(await reportText(), /Measured with synthetic tasks/);
      assert.match(await reportText(), /12 of 20.*passed/);
      assert.match(await reportText(), /15 of 20.*passed/);
      assert.match(await reportText(), /20 of 22.*90\.9%.*2 unknown/);
      assert.match(await reportText(), /20 of 24.*83\.3%.*4 unknown/);
      assert.match(await reportText(), /\+15 percentage points/);
      assert.match(await reportText(), /−1\.1 to \+24\.6 percentage points/);
      assert.match(await reportText(), /could reverse/);
      assert.equal(await read('document.documentElement.scrollWidth <= innerWidth'), true);
      await off();
      await click("example");
      assert.equal(await read('document.querySelector("#report").hidden'), true);
      assert.equal(await read('document.querySelector("#sensitivity").textContent'), "");
      assert.equal(await read('document.querySelector("#source").textContent'), "");
      assert.equal(await read('document.querySelector("#example").textContent'), "Learn more");
      await click("decline");
      await off();
      await click("restart");
      const selected = () => read('Array.from(document.querySelectorAll("#selection option"), o => o.value)');
      const switchTo = name => read(`document.querySelector("#workspace").value = ${JSON.stringify(name)};
        document.querySelector("#workspace").dispatchEvent(new Event("change"))`);
      const join = async name => {
        await click("choose");
        assert.match(await read('document.querySelector("#picker:modal").innerText'), new RegExp(name));
        assert.match(await read('document.querySelector("#picker:modal").innerText'), /only your own/i);
        assert.equal(await read('document.querySelector("#picker input, #picker select")'), null);
        assert.equal(await read('document.querySelector("#picker").scrollWidth > document.querySelector("#picker").clientWidth'), false);
        await click("join");
      };
      const offer = await read('document.querySelector("#invite").innerText');
      assert.match(offer, /atlas-cli/);
      assert.equal(await read('document.querySelector("footer #workspace").value'), "atlas-cli");
      assert.doesNotMatch(offer, /Choose workspaces|fern-notes|studio-api/);
      assert.equal(await read('!document.querySelector("#manage").checkVisibility()'), true);
      await click("choose");
      await click("cancel");
      await off();
      assert.deepEqual(await selected(), []);
      await click("choose");
      await switchTo("fern-notes");
      await click("join");
      assert.deepEqual(await selected(), []);
      await switchTo("atlas-cli");
      await join("atlas-cli");
      assert.deepEqual(await selected(), ["atlas-cli"]);
      await switchTo("studio-api");
      await off();
      assert.match(await read('document.querySelector("#choose").innerText'), /studio-api/);
      await click("decline");
      assert.deepEqual(await selected(), ["atlas-cli"]);
      await click("manage");
      assert.equal(await read('document.querySelector("#selection").value'), "atlas-cli");
      await click("back");
      await switchTo("atlas-cli");
      assert.equal(await read('document.querySelector("#current").hidden'), false);
      await switchTo("studio-api");
      await join("studio-api");
      await click("manage");
      const payload = () => read('document.querySelector("pre").textContent');
      assert.deepEqual(await selected(), ["atlas-cli", "studio-api"]);
      assert.equal(await read('document.querySelector("#active").hidden'), false);
      await read('document.querySelector("#selection").selectedIndex = 0; document.querySelector("#selection").dispatchEvent(new Event("change"))');
      assert.equal(await read('document.querySelector("#workspace").value'), "studio-api");
      const first = await payload();
      assert.match(await reportText(), /−1\.1 to \+24\.6 percentage points/);
      await read('document.querySelector("#selection").selectedIndex = 1; document.querySelector("#selection").dispatchEvent(new Event("change"))');
      const second = await payload();
      assert.doesNotMatch(await reportText(), /Measured with synthetic tasks|24\.6 percentage points/);
      assert.match(await reportText(), /\+2 percentage points/);
      assert.match(await reportText(), /−8\.4 to \+11\.4 percentage points/);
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
        await switchTo("fern-notes");
        await join("fern-notes");
        await switchTo("studio-api");
        await join("studio-api");
        await click("manage");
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
      await join("atlas-cli");
      await switchTo("fern-notes");
      await join("fern-notes");
      await click("stopCurrent");
      assert.match(await confirmation(), /fern-notes/);
      await click("confirm");
      await off();
      assert.deepEqual(await selected(), ["atlas-cli"]);
      await switchTo("atlas-cli");
      await click("stopCurrent");
      assert.match(await confirmation(), /atlas-cli/);
      await click("confirm");
      await off();
      assert.deepEqual(await selected(), []);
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
