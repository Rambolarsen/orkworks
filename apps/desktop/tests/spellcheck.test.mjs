import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { disableSpellcheckDownloads } from "../electron/spellcheck.ts";
import { assertShellSubprocess, runShellSubprocess } from "./fixtures/shellSubprocess.mjs";

const require = createRequire(import.meta.url);

test("dictionary downloads are disabled except on macOS, which uses its own spellchecker", () => {
  for (const platform of ["win32", "linux", "darwin"]) {
    const calls = [];
    disableSpellcheckDownloads({ setSpellCheckerLanguages: (languages) => calls.push(languages) }, platform);
    assert.deepEqual(calls, platform === "darwin" ? [] : [[]], platform);
  }
});

test("the app disables dictionary downloads as soon as Electron is ready", () => {
  const main = readFileSync(new URL("../electron/main.ts", import.meta.url), "utf8");
  assert.match(main, /await app\.whenReady\(\);\s*disableSpellcheckDownloads\(session\.defaultSession\);/);
});

test("Electron requests no dictionary once downloads are disabled", {
  skip: process.platform !== "linux" && "uses the Linux Electron fixture",
}, async () => {
  const directory = mkdtempSync(join(tmpdir(), "orkworks-spellcheck-"));
  const requests = [];
  // Stands in for the default Google download host.
  const server = createServer((request, response) => {
    requests.push(request.url);
    response.writeHead(404).end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const run = async (mode) => {
      requests.length = 0;
      const env = {
        ...process.env,
        ORKWORKS_SPELLCHECK_MODE: mode,
        ORKWORKS_SPELLCHECK_PROFILE: join(directory, "profile"),
        ORKWORKS_SPELLCHECK_URL: `http://127.0.0.1:${server.address().port}/`,
      };
      delete env.ELECTRON_RUN_AS_NODE;
      const electron = require("electron");
      const args = ["--no-sandbox", fileURLToPath(new URL("./fixtures/spellcheckElectron.mjs", import.meta.url))];
      const headless = !env.DISPLAY;
      if (headless) args.unshift("-a", electron);
      assertShellSubprocess(await runShellSubprocess(headless ? "xvfb-run" : electron, args, {
        env, timeout: 30_000, logDir: directory,
      }));
      return requests.length;
    };
    // The same profile covers upgrading from a build that still downloads.
    assert.ok(await run("default") > 0, "control: Electron requests a dictionary by default");
    assert.equal(await run("disabled"), 0);
  } finally {
    await new Promise((resolve) => server.close(resolve));
    rmSync(directory, { recursive: true, force: true });
  }
});
