import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { load } from "js-yaml";
import { verifyWindowsSidecarImports } from "../scripts/windowsSidecar.mjs";

test("a clean Windows install needs no Visual C++ redistributable", () => {
  const system = "    KERNEL32.dll\r\n    api-ms-win-crt-runtime-l1-1-0.dll\r\n";
  assert.doesNotThrow(() => verifyWindowsSidecarImports(system));
  for (const dll of ["VCRUNTIME140.dll", "vcruntime140_1.DLL", "MSVCP140.dll", "MSVCP140_ATOMIC_WAIT.dll"]) {
    assert.throws(() => verifyWindowsSidecarImports(system + "    " + dll + "\r\n"),
      (error) => error.message.includes(dll));
  }
});

test("an empty dependency report cannot qualify the sidecar", () => {
  assert.throws(() => verifyWindowsSidecarImports("Dump of file orkworksd.exe"), /no DLL imports/i);
});

test("the Windows qualification job builds and checks the release sidecar", () => {
  const yaml = (file) => load(readFileSync(new URL("../../../.github/" + file, import.meta.url), "utf8"));
  const { steps } = yaml("workflows/pr-ci.yml").jobs["packaged-privacy-qualification"];
  const build = steps.find(step => step.run === "node apps/desktop/scripts/package-release.mjs --sidecar-only");
  assert.equal(build?.if, "matrix.target == 'win'");
  const filters = yaml("ci-paths.yml").packaged_privacy;
  for (const script of ["package-release", "packageReleaseConfig", "windowsSidecar"]) {
    assert.ok(filters.includes("apps/desktop/scripts/" + script + ".mjs"), script);
  }
});
