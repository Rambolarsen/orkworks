import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import { rmSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const tscEntry = fileURLToPath(new URL(require("typescript/package.json").bin.tsc, new URL("../node_modules/typescript/package.json", import.meta.url)));

// Only this no-emit test crosses the Electron/renderer compilation boundary.
// Production code continues to own an independent contract on each side.
// The real compiler checks the source as a temporary file beside this test, so
// its relative imports resolve, and the file is removed afterwards.
function contractDiagnostics(source) {
  const filename = fileURLToPath(new URL(`./integrationContract.${process.pid}.types.ts`, import.meta.url));
  writeFileSync(filename, source);
  try {
    const result = spawnSync(process.execPath, [
      tscEntry, "--ignoreConfig", "--noEmit", "--pretty", "false", "--strict", "--skipLibCheck",
      "--target", "ES2022", "--module", "ESNext", "--moduleResolution", "bundler",
      "--allowImportingTsExtensions", "--types", "electron", filename,
    ], { encoding: "utf8" });
    assert.ifError(result.error);
    assert.ok(result.status === 0 || result.status === 2, `tsc exited ${result.status}: ${result.stderr}`);
    return [...result.stdout.matchAll(/error TS(\d+): (.*)/g)].map((match) => ({ code: Number(match[1]), message: match[2] }));
  } finally {
    rmSync(filename, { force: true });
  }
}

const contracts = `
import type * as Main from "../electron/activeHarnessIntegration";
import type * as Renderer from "../src/orkworksWindow";
import type * as Presentation from "../src/harnessIntegrationPresentation";
import type * as MainProvider from "../electron/providerTypes";
import type * as RendererProvider from "../src/providerTypes";
type Equal<A, B> = (<T>() => T extends A ? 1 : 2) extends
  (<T>() => T extends B ? 1 : 2) ? true : false;
type Expect<T extends true> = T;
type Save = Expect<Equal<Main.ActiveHarnessSaveResult, Renderer.ActiveHarnessSaveResult>>;
type Operation = Expect<Equal<Main.ActiveHarnessIntegrationResult, Renderer.ActiveHarnessIntegrationResult>>;
type Key = Expect<Equal<Main.IntegrationKey, Renderer.IntegrationKey>>;
type PresentationSave = Expect<Equal<Presentation.ActiveHarnessSaveResult, Renderer.ActiveHarnessSaveResult>>;
type PeonSave = Expect<Equal<MainProvider.PeonSelectionSaveResult, RendererProvider.PeonSelectionSaveResult>>;
type PeonBridge = Expect<Equal<Awaited<ReturnType<Window["orkworks"]["savePeonSelection"]>>, MainProvider.PeonSelectionSaveResult>>;
`;

test("integration save contracts agree across the Electron boundary", () => {
  const diagnostics = contractDiagnostics(contracts);
  assert.deepEqual(diagnostics.map((item) => item.message), []);
});

test("the contract check rejects nested payload drift", () => {
  const diagnostics = contractDiagnostics(contracts + `
    type Drifted = Omit<Main.ActiveHarnessIntegrationResult, "outcome"> & { outcome: "new_outcome" };
    type Rejected = Expect<Equal<Drifted, Renderer.ActiveHarnessIntegrationResult>>;
  `);
  assert.equal(diagnostics.length, 1);
  assert.equal(diagnostics[0].code, 2344);
});

test("the Peon contract check rejects lost settings fields", () => {
  const diagnostics = contractDiagnostics(contracts + `
    type Success = Extract<MainProvider.PeonSelectionSaveResult, { ok: true }>;
    type Drifted = { ok: true; settings: Omit<Success["settings"], "defaultHotkeys"> };
    type Rejected = Expect<Equal<Drifted, Extract<RendererProvider.PeonSelectionSaveResult, { ok: true }>>>;
  `);
  assert.equal(diagnostics.length, 1);
  assert.equal(diagnostics[0].code, 2344);
});
