import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import desktopConfig from "../vite.config.mjs";

import { createViteServerOptions, electronDevExitDiagnostic, electronSpawnConfig } from "../scripts/devConfig.mjs";

test("desktop entrypoints rebuild native history locking for Electron's ABI", async () => {
  const packageJson = JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8"));
  for (const script of ["dev", "build", "dist"]) {
    assert.match(packageJson.scripts[script], /pnpm build:native &&/);
  }
});

test("dev:sqlite differs from dev only in the sidecar's SQLite storage", async () => {
  const { scripts } = JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8"));
  assert.match(scripts["dev:sqlite"], /^pnpm build:rust --features sqlite-activation && /);
  assert.equal(scripts["dev:sqlite"].replace(" --features sqlite-activation", ""), scripts.dev);
});

test("dev server uses the desktop Vite config and root", () => {
  const root = path.join("/tmp", "orkworks", "apps", "desktop");
  const previous = process.env.ORKWORKS_DEV_PORT;
  delete process.env.ORKWORKS_DEV_PORT;
  try {
    const options = createViteServerOptions(root);

    assert.equal(options.root, root);
    assert.equal(options.configFile, path.resolve(root, "vite.config.mjs"));
    assert.equal(options.server.port, 5173);
    assert.equal(options.server.strictPort, true);
  } finally {
    if (previous !== undefined) {
      process.env.ORKWORKS_DEV_PORT = previous;
    }
  }
});

test("ORKWORKS_DEV_PORT overrides the dev server port", () => {
  const root = path.join("/tmp", "orkworks", "apps", "desktop");
  const previous = process.env.ORKWORKS_DEV_PORT;
  process.env.ORKWORKS_DEV_PORT = "5273";
  try {
    const options = createViteServerOptions(root);
    assert.equal(options.server.port, 5273);
    assert.equal(options.server.strictPort, true);
  } finally {
    if (previous === undefined) {
      delete process.env.ORKWORKS_DEV_PORT;
    } else {
      process.env.ORKWORKS_DEV_PORT = previous;
    }
  }
});

test("ORKWORKS_DEV_PORT accepts the upper port boundary", () => {
  const root = path.join("/tmp", "orkworks", "apps", "desktop");
  const previous = process.env.ORKWORKS_DEV_PORT;
  process.env.ORKWORKS_DEV_PORT = "65535";
  try {
    const options = createViteServerOptions(root);
    assert.equal(options.server.port, 65535);
    assert.equal(options.server.strictPort, true);
  } finally {
    if (previous === undefined) {
      delete process.env.ORKWORKS_DEV_PORT;
    } else {
      process.env.ORKWORKS_DEV_PORT = previous;
    }
  }
});

test("invalid ORKWORKS_DEV_PORT values fall back to the default port", () => {
  const root = path.join("/tmp", "orkworks", "apps", "desktop");
  const previous = process.env.ORKWORKS_DEV_PORT;
  for (const value of ["", " ", "not-a-port", "0", "70000", "5173.5"]) {
    process.env.ORKWORKS_DEV_PORT = value;
    try {
      const options = createViteServerOptions(root);
      assert.equal(options.server.port, 5173);
      assert.equal(options.server.strictPort, true);
    } finally {
      if (previous === undefined) {
        delete process.env.ORKWORKS_DEV_PORT;
      } else {
        process.env.ORKWORKS_DEV_PORT = previous;
      }
    }
  }
});

test("dev script launches Electron through pnpm instead of npx", () => {
  const config = electronSpawnConfig("/tmp/orkworks/apps/desktop", "http://localhost:5173/");

  assert.equal(config.options.cwd, "/tmp/orkworks/apps/desktop");
  assert.equal(config.options.env.VITE_DEV_SERVER_URL, "http://localhost:5173/");

  if (process.platform === "win32") {
    // Windows .CMD wrappers require shell:true; folding args into the
    // command string (instead of a separate args array) avoids Node's
    // DEP0190 shell-arg-concatenation warning.
    assert.equal(config.command, "pnpm.CMD exec electron .");
    assert.deepEqual(config.args, []);
    assert.equal(config.options.shell, true);
  } else {
    assert.equal(config.command, "pnpm");
    assert.deepEqual(config.args, ["exec", "electron", "."]);
    assert.equal(config.options.shell, false);
  }
});

test("desktop dev command rebuilds the Rust sidecar before launching", async () => {
  const packageJson = JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8"));

  assert.match(packageJson.scripts.dev, /build:rust/);
  assert.match(packageJson.scripts.dev, /build:rust.*tsc/);
});

test("macOS dev launches its branded executable without the pnpm wrapper", () => {
  const executable = "/tmp/OrkWorks.app/Contents/MacOS/Electron";
  const config = electronSpawnConfig("/tmp/orkworks/apps/desktop", "http://localhost:5273/", executable);
  assert.equal(config.command, executable);
  assert.deepEqual(config.args, ["."]);
  assert.equal(config.options.cwd, "/tmp/orkworks/apps/desktop");
  assert.equal(config.options.env.VITE_DEV_SERVER_URL, "http://localhost:5273/");
  assert.equal(config.options.shell, false);
});

test("Windows Electron breakpoint exits identify the status and suggest regular PowerShell", () => {
  for (const code of [0x80000003, -2147483645]) {
    const message = electronDevExitDiagnostic(code, "win32");
    assert.match(message, /0x80000003/);
    assert.match(message, /sandboxed shell.*regular Windows PowerShell/i);
  }
});

test("the dev launcher adds no breakpoint message for success or unrelated exits", () => {
  assert.equal(electronDevExitDiagnostic(0, "win32"), null);
  assert.equal(electronDevExitDiagnostic(1, "win32"), null);
  assert.equal(electronDevExitDiagnostic(null, "win32"), null);
  assert.equal(electronDevExitDiagnostic(0x80000003, "darwin"), null);
});

test("only the development server exposes the offline OrkLore preview with Settings tokens", async (t) => {
  const original = process.env.NODE_ENV;
  t.after(() => {
    if (original === undefined) delete process.env.NODE_ENV;
    else process.env.NODE_ENV = original;
  });
  for (const options of [
    { command: "serve", mode: "production" },
    { command: "build", mode: "production" },
    { command: "build", mode: "development" },
    { command: "serve", mode: "development", isPreview: true },
  ]) {
    assert.equal(desktopConfig(options).define.__ORKLORE_PREVIEW_URL__, "false");
  }
  const root = fileURLToPath(new URL("../", import.meta.url));
  const server = await createServer({
    ...createViteServerOptions(root),
    server: { host: "127.0.0.1", port: 0, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true, include: [] },
  });
  try {
    await server.listen();
    const url = JSON.parse(server.config.define.__ORKLORE_PREVIEW_URL__);
    const response = await fetch(new URL(url, server.resolvedUrls.local[0]));
    assert.equal(response.status, 200);
    assert.equal(response.headers.get("cache-control"), "no-store");
    const html = await response.text();
    assert.ok(html.includes(await readFile(path.join(root, "src/styles/tokens.css"), "utf8")));
    assert.doesNotMatch(html, /@vite\/client|<script[^>]+src=/);
  } finally {
    await server.close();
  }
});

test("the headless shell can bundle Settings without the development trial fixtures", async () => {
  const { build } = await import("esbuild");
  const root = fileURLToPath(new URL("../", import.meta.url));
  const result = await build({
    absWorkingDir: root,
    entryPoints: ["src/components/SettingsModal.tsx"],
    define: { __ORKLORE_PREVIEW_URL__: "false" },
    bundle: true, write: false, metafile: true, format: "iife", platform: "browser",
    packages: "external", loader: { ".svg": "text" },
  });
  assert.deepEqual(Object.keys(result.metafile.inputs).filter(file => file.startsWith("tests/fixtures/")), []);
});
