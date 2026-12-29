// Native source-level qualification fixture. Only the Rust test creates its
// disposable directory and loopback authority router. No real provider call.
import assert from "node:assert/strict";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  createSettingsRecovery, DEFAULT_SETTINGS, readSettingsWithMigration,
  settingsPath, settingsWithPeonSelection, writeSettings,
} from "../../electron/settingsMemory.ts";
import { revokePeonBeforePreferenceChange, type PrivacyAuthorityView } from "../../electron/privacyAuthority.ts";
import type { SidecarFetchImpl } from "../../electron/sidecarClient.ts";

const [stage, mode, directory, portText] = process.argv.slice(2);
assert.ok(["prepare", "stale", "persist-failure", "commit", "ordinary"].includes(stage));
assert.ok(["invalid", "missing"].includes(mode));
const nodeMajor = readFileSync(new URL("../../../../.nvmrc", import.meta.url), "utf8").trim();
assert.equal(process.versions.node.split(".")[0], nodeMajor);
assert.equal(readFileSync(join(directory, ".synthetic-recovery-fixture"), "utf8"), "native-peon-recovery-fixture-v1");
const port = Number(portText);
assert.ok(Number.isInteger(port) && port > 0 && port <= 65535);
const token = "privacy-native-recovery-test-token";
const url = `http://127.0.0.1:${port}/settings/privacy/authority`;
const primary = settingsPath(directory);
const backup = primary + ".backup";
const selection = { provider: "ollama", model: "synthetic-model", ollamaBaseUrl: "http://127.0.0.1:12345" };

if (stage === "prepare") {
  // Prepare a known, canonical synthetic backup, then remove or corrupt the
  // primary to exercise native create and native replace publication.
  writeSettings(directory, settingsWithPeonSelection(DEFAULT_SETTINGS, selection));
  writeFileSync(backup, readFileSync(primary));
  if (mode === "invalid") writeFileSync(primary, "malformed-primary");
  else rmSync(primary);
} else {
  const originalBackup = readFileSync(backup);
  const assertUnpublished = () => {
    if (mode === "invalid") assert.equal(readFileSync(primary, "utf8"), "malformed-primary");
    else assert.throws(() => readFileSync(primary), { code: "ENOENT" });
    assert.deepEqual(readFileSync(backup), originalBackup);
  };
  const assertOrdinary = () => {
    const loaded = readSettingsWithMigration(directory);
    assert.equal(loaded.source, "primary");
    assert.equal(loaded.migrated, false);
    assert.deepEqual(loaded.settings.providers.peonSelection, selection);
    assert.deepEqual(readFileSync(primary), originalBackup);
    assert.deepEqual(readFileSync(backup), originalBackup);
  };

  if (stage === "ordinary") {
    const owner = createSettingsRecovery(directory);
    assertOrdinary();
    assert.equal(owner.pending(), false);
    await owner.recover(async () => assert.fail("ordinary restoration must not revoke"), () => {});
    assertOrdinary();
  } else {
    let raced = false;
    let durableDenial = false;
    const context = { port, token, signal: new AbortController().signal, assertCurrent() {} };
    const fetcher: SidecarFetchImpl = async (requestedUrl, init) => {
      assert.equal(requestedUrl, url);
      assert.equal(new Headers(init?.headers).get("x-orkworks-open-plan-token"), token);
      assert.equal(init?.redirect, "error");
      assertUnpublished();
      const response = await fetch(requestedUrl, init);
      if (stage === "stale" && init?.method === "GET" && !raced) {
        // An ordinary independent exact-grant removal changes the authority
        // revision between inspection and the real Peon purpose-wide revoke.
        // Only a sacrificial synthetic grant is removed.
        const inspected = await response.clone().json() as PrivacyAuthorityView;
        assert.equal(inspected.state, "stored");
        if (inspected.state !== "stored") assert.fail("expected stored authority");
        const sacrificial = inspected.grants.find(grant => grant.model === "synthetic-sacrifice");
        assert.ok(sacrificial);
        const changed = await fetch(url, {
          method: "POST",
          headers: { "x-orkworks-open-plan-token": token, "Content-Type": "application/json" },
          body: JSON.stringify({ action: "revokeGrant", expectedRevision: inspected.revision, grantRevision: sacrificial.grantRevision }),
          redirect: "error", cache: "no-store", signal: AbortSignal.timeout(5_000),
        });
        assert.equal(changed.status, 200);
        await changed.body?.cancel();
        raced = true;
      }
      assertUnpublished();
      return response;
    };
    const owner = createSettingsRecovery(directory, stage === "persist-failure" ? () => {
      assert.equal(durableDenial, true);
      assertUnpublished();
      throw Error("synthetic preference publication failure");
    } : writeSettings);
    assert.equal(readSettingsWithMigration(directory).source, "backup");
    assert.deepEqual(owner.read().providers.peonSelection, selection);
    assert.equal(owner.pending(), true);
    assert.throws(() => owner.write(DEFAULT_SETTINGS), /durable Peon revocation/);
    const recover = () => owner.recover(async () => {
      assertUnpublished();
      await revokePeonBeforePreferenceChange(context, fetcher);
      durableDenial = true;
      assertUnpublished();
    }, context.assertCurrent);
    if (stage === "stale") {
      await assert.rejects(recover(), /409/);
      assert.equal(raced, true);
      assert.equal(durableDenial, false);
      assert.equal(owner.pending(), true);
      assertUnpublished();
    } else if (stage === "persist-failure") {
      await assert.rejects(recover(), /synthetic preference publication failure/);
      assert.equal(durableDenial, true);
      assert.equal(owner.pending(), true);
      assertUnpublished();
    } else {
      await recover();
      assert.equal(durableDenial, true);
      assert.equal(owner.pending(), false);
      assertOrdinary();
    }
  }
}

process.stdout.write(`native-peon-recovery:${stage}:${mode}`);
