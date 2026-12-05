import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createWorkspaceNavigationMemory, forgetRememberedWorkspaceWithNavigation, workspaceNavigationMemoryPath } from "../electron/workspaceNavigationMemory.ts";
import { canonicalWorkspacePath, forgetWorkspacePath, readWorkspaceMemory, rememberWorkspacePath, workspaceMemoryPath } from "../electron/workspaceMemory.ts";

function fixture() {
  const directory = mkdtempSync(join(tmpdir(), "ork-navigation-"));
  let generation = 1;
  let ready = true;
  const key = (name: string) => join(directory, "canonical", name);
  const current = () => ({ workspacePath: key("current"), generation, ready });
  return { directory, key, current, switchGeneration: () => { generation += 1; }, setReady: (value: boolean) => { ready = value; }, close: () => rmSync(directory, { recursive: true, force: true }) };
}

test("successful navigation orders entries and evicts only least recent entries", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    for (let index = 0; index < 21; index += 1) {
      assert.equal((await memory.complete(f.key(String(index)), 1, () => true, "terminal")).ok, true);
    }
    const snapshot = memory.read();
    assert.equal(snapshot.entries.length, 20);
    assert.equal(snapshot.entries[0].workspaceIdentity, f.key("20"));
    assert.equal(snapshot.entries.some((entry) => entry.workspaceIdentity === f.key("0")), false);
    const before = readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8");
    memory.read();
    assert.equal(readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8"), before);
    assert.equal((await memory.complete(f.key("1"), 1, () => true, "review")).ok, true);
    assert.deepEqual(memory.read().entries[0], { workspaceIdentity: f.key("1"), lastCentralSurface: "review" });
  } finally { f.close(); }
});

test("two rapid local writes advance only through verified local commits", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    const first = memory.complete(f.key("a"), 1, () => true, "terminal");
    const second = memory.complete(f.key("b"), 1, () => true, "review");
    assert.equal((await first).ok, true);
    assert.equal((await second).ok, true);
    assert.deepEqual(memory.read().entries.map((entry) => entry.workspaceIdentity), [f.key("b"), f.key("a")]);
  } finally { f.close(); }
});

test("cross-instance intervening write rejects stale intent without replay", async () => {
  const f = fixture();
  try {
    const first = createWorkspaceNavigationMemory(f.directory);
    const second = createWorkspaceNavigationMemory(f.directory);
    first.read(); second.read();
    assert.equal((await second.complete(f.key("b"), 1, () => true, "terminal")).ok, true);
    assert.deepEqual(await first.complete(f.key("a"), 1, () => true, "review"), { ok: false, diagnostic: "stale_revision" });
    assert.deepEqual(second.read().entries.map((entry) => entry.workspaceIdentity), [f.key("b")]);
  } finally { f.close(); }
});

test("queued navigation is dropped when workspace generation becomes stale", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    const pending = memory.complete(f.key("current"), 1, () => f.current().generation === 1 && f.current().ready, "review");
    f.switchGeneration();
    assert.deepEqual(await pending, { ok: false, diagnostic: "stale_workspace" });
    assert.deepEqual(memory.read().entries, []);
  } finally { f.close(); }
});

test("deletion barrier cancels pre-barrier saves and preserves a revisioned container", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    const save = memory.complete(f.key("a"), 1, () => true, "terminal");
    const deletion = memory.delete(f.key("a"), 1, () => true);
    assert.deepEqual(await save, { ok: false, diagnostic: "stale_revision" });
    assert.equal((await deletion).ok, true);
    assert.deepEqual(memory.read().entries, []);
    assert.ok(memory.read().revision > 0);
  } finally { f.close(); }
});

test("deletion barrier keeps an earlier save for a different workspace", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    assert.equal((await memory.complete(f.key("a"), 1, () => true, "terminal")).ok, true);

    const unrelatedSave = memory.complete(f.key("b"), 1, () => true, "review");
    const deletion = memory.delete(f.key("a"), 1, () => true);

    assert.equal((await unrelatedSave).ok, true);
    assert.equal((await deletion).ok, true);
    assert.deepEqual(memory.read().entries, [{ workspaceIdentity: f.key("b"), lastCentralSurface: "review" }]);
  } finally { f.close(); }
});

test("protected oversize entry rejects save without deleting prior bytes or entries", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    assert.equal((await memory.complete(f.key("a"), 1, () => true, "terminal")).ok, true);
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory));
    assert.deepEqual(await memory.complete(f.key("x".repeat(70_000)), 1, () => true, "review"), { ok: false, diagnostic: "invalid_input" });
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
    assert.deepEqual(memory.read().entries, [{ workspaceIdentity: f.key("a"), lastCentralSurface: "terminal" }]);
  } finally { f.close(); }
});

test("corrupt navigation bytes remain until separately confirmed rebuild", async () => {
  const f = fixture();
  try {
    const path = workspaceNavigationMemoryPath(f.directory);
    writeFileSync(path, "{corrupt");
    const memory = createWorkspaceNavigationMemory(f.directory);
    assert.equal(memory.read().diagnostic, "corrupt_record");
    assert.deepEqual(await memory.complete(f.key("a"), 1, () => true, "terminal"), { ok: false, diagnostic: "corrupt_record" });
    assert.equal(readFileSync(path, "utf8"), "{corrupt");
    assert.equal((await memory.rebuild(true)).ok, true);
    assert.deepEqual(memory.read().entries, []);
  } finally { f.close(); }
});

test("forgetting a workspace offers confirmed recovery for corrupt navigation", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    mkdirSync(workspace);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const path = workspaceNavigationMemoryPath(f.directory);
    writeFileSync(path, "{corrupt");
    const navigation = createWorkspaceNavigationMemory(f.directory);
    let confirmations = 0;

    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation, async () => {
      confirmations += 1;
      return navigation.rebuild(true);
    });

    assert.equal(confirmations, 1);
    assert.equal(result.navigation?.ok, true);
    assert.deepEqual(result.history.recentWorkspacePaths, []);
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, []);
    assert.deepEqual(navigation.read().entries, []);
  } finally { f.close(); }
});

test("forgetting a workspace offers confirmed recovery for future navigation versions", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    mkdirSync(workspace);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const path = workspaceNavigationMemoryPath(f.directory);
    const source = JSON.stringify({ version: 2, epoch: "f".repeat(32), revision: 3, payload: { entries: [] } });
    writeFileSync(path, source);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    let confirmations = 0;

    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation, async () => {
      confirmations += 1;
      return navigation.rebuild(true);
    });

    assert.equal(confirmations, 1);
    assert.equal(result.navigation?.ok, true);
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, []);
    assert.deepEqual(navigation.read().entries, []);
  } finally { f.close(); }
});

test("cancelling navigation recovery keeps the workspace shortcut and corrupt bytes", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    mkdirSync(workspace);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const path = workspaceNavigationMemoryPath(f.directory);
    writeFileSync(path, "{corrupt");
    const navigation = createWorkspaceNavigationMemory(f.directory);

    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation,
      async () => ({ ok: false, diagnostic: "user_cancelled" }));

    assert.equal(result.cancelled, true);
    assert.deepEqual(result.history.recentWorkspacePaths, [identity]);
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, [identity]);
    assert.equal(readFileSync(path, "utf8"), "{corrupt");
  } finally { f.close(); }
});

test("failed save invalidates a queued successor without changing prior bytes", async () => {
  const f = fixture();
  try {
    let replacements = 0;
    const memory = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      replacements += 1;
      if (replacements === 2) throw new Error("injected failure");
      writeFileSync(target, readFileSync(temporary));
    });
    memory.read();
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory));
    const first = memory.complete(f.key("a"), 1, () => true, "terminal");
    const second = memory.complete(f.key("b"), 1, () => true, "review");
    assert.equal((await first).ok, false);
    assert.equal((await second).ok, false);
    assert.equal(replacements, 2, "the injected publication failure must be reached");
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
  } finally { f.close(); }
});

test("read-back mismatch restores prior bytes and invalidates a queued successor", async () => {
  const f = fixture();
  try {
    let replacements = 0;
    const memory = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      replacements += 1;
      writeFileSync(target, replacements === 2 ? "{mismatch" : readFileSync(temporary));
    });
    memory.read();
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory));
    const first = memory.complete(f.key("a"), 1, () => true, "terminal");
    const second = memory.complete(f.key("b"), 1, () => true, "review");
    assert.equal((await first).ok, false);
    assert.equal((await second).ok, false);
    assert.equal(replacements, 2, "the injected publication failure must be reached");
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
    assert.deepEqual(memory.read().entries, []);
  } finally { f.close(); }
});

test("failed mismatch rollback reports unconfirmed preservation", async () => {
  const f = fixture();
  try {
    let replacements = 0;
    const memory = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      replacements += 1;
      writeFileSync(target, replacements === 2 ? "{mismatch" : readFileSync(temporary));
    }, () => { throw new Error("injected rollback failure"); });
    memory.read();
    const result = await memory.complete(f.key("a"), 1, () => true, "terminal");
    assert.deepEqual(result, { ok: false, diagnostic: "restore_failed" });
    assert.equal(readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8"), "{mismatch");
  } finally { f.close(); }
});

test("mismatch recovery does not overwrite a newer future-version record", async () => {
  const f = fixture();
  try {
    let replacements = 0;
    const future = JSON.stringify({ version: 2, epoch: "f".repeat(32), revision: 99, payload: { entries: [] } });
    const memory = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      replacements += 1;
      writeFileSync(target, replacements === 2 ? future : readFileSync(temporary));
    });
    memory.read();
    assert.equal((await memory.complete(f.key("a"), 1, () => true, "review")).ok, false);
    assert.equal(readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8"), future);
  } finally { f.close(); }
});

test("candidate bytes published before replacer throws restore prior bytes and invalidate successors", async () => {
  const f = fixture();
  try {
    let replacements = 0;
    const memory = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      replacements += 1;
      writeFileSync(target, readFileSync(temporary));
      if (replacements === 2) throw new Error("injected post-publication failure");
    });
    memory.read();
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory));
    const first = memory.complete(f.key("a"), 1, () => true, "terminal");
    const successor = memory.complete(f.key("b"), 1, () => true, "review");
    assert.equal((await first).ok, false);
    assert.equal((await successor).ok, false);
    assert.equal(replacements, 2, "the injected publication failure must be reached");
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
    assert.deepEqual(memory.read().entries, []);
  } finally { f.close(); }
});

test("two instances share the first creation epoch instead of reinitializing", () => {
  const f = fixture();
  try {
    const first = createWorkspaceNavigationMemory(f.directory);
    const second = createWorkspaceNavigationMemory(f.directory);
    first.read();
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8");
    second.read();
    assert.equal(readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8"), source);
  } finally { f.close(); }
});

test("external reconstruction changes epoch and rejects an older queued intent", async () => {
  const f = fixture();
  try {
    const first = createWorkspaceNavigationMemory(f.directory);
    const second = createWorkspaceNavigationMemory(f.directory);
    first.read();
    const pending = first.complete(f.key("a"), 1, () => true, "review");
    assert.equal((await second.rebuild(true)).ok, true);
    assert.equal((await pending).ok, false);
    assert.deepEqual(first.read().entries, []);
  } finally { f.close(); }
});

test("two processes racing first use converge on one initialized record", async () => {
  const f = fixture();
  try {
    const moduleUrl = new URL("../electron/workspaceNavigationMemory.ts", import.meta.url).href;
    const script = `import { createWorkspaceNavigationMemory } from ${JSON.stringify(moduleUrl)};
const result = createWorkspaceNavigationMemory(process.argv[1]).read();
if (result.diagnostic || result.revision !== 0) process.exitCode = 1;`;
    const children = [0, 1].map(() => spawn(process.execPath, ["--experimental-strip-types", "--input-type=module", "--eval", script, f.directory]));
    const codes = await Promise.all(children.map(async (child) => (await once(child, "close"))[0]));
    assert.deepEqual(codes, [0, 0]);
    const record = JSON.parse(readFileSync(workspaceNavigationMemoryPath(f.directory), "utf8"));
    assert.equal(record.revision, 0);
    assert.match(record.epoch, /^[0-9a-f]{32}$/);
  } finally { f.close(); }
});

test("byte-budget eviction keeps the written entry and removes older entries", async () => {
  const f = fixture();
  try {
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    const older = f.key("a".repeat(38_000));
    const newer = f.key("b".repeat(38_000));
    assert.equal((await memory.complete(older, 1, () => true, "terminal")).ok, true);
    assert.equal((await memory.complete(newer, 1, () => true, "review")).ok, true);
    assert.deepEqual(memory.read().entries, [{ workspaceIdentity: newer, lastCentralSurface: "review" }]);
    assert.ok(readFileSync(workspaceNavigationMemoryPath(f.directory)).byteLength <= 64 * 1024);
  } finally { f.close(); }
});

test("another instance's deletion creates a revision gap for an older intent", async () => {
  const f = fixture();
  try {
    const first = createWorkspaceNavigationMemory(f.directory);
    const second = createWorkspaceNavigationMemory(f.directory);
    first.read(); second.read();
    const deletion = second.delete(f.key("a"), 1, () => true);
    const stale = first.complete(f.key("a"), 1, () => true, "terminal");
    assert.equal((await deletion).ok, true);
    assert.equal((await stale).ok, false);
    assert.deepEqual(first.read().entries, []);
  } finally { f.close(); }
});

test("revision overflow preserves the record", async () => {
  const f = fixture();
  try {
    const path = workspaceNavigationMemoryPath(f.directory);
    const memory = createWorkspaceNavigationMemory(f.directory);
    memory.read();
    const record = JSON.parse(readFileSync(path, "utf8"));
    record.revision = Number.MAX_SAFE_INTEGER;
    const source = JSON.stringify(record);
    writeFileSync(path, source);
    memory.read();
    assert.deepEqual(await memory.complete(f.key("a"), 1, () => true, "terminal"), { ok: false, diagnostic: "write_failed" });
    assert.equal(readFileSync(path, "utf8"), source);
  } finally { f.close(); }
});

test("forgetting a non-current canonical workspace removes only its navigation entry", async () => {
  const f = fixture();
  try {
    const older = join(f.directory, "older");
    const current = join(f.directory, "current");
    mkdirSync(older); mkdirSync(current);
    const olderIdentity = realpathSync.native(older);
    const currentIdentity = realpathSync.native(current);
    rememberWorkspacePath(f.directory, olderIdentity);
    rememberWorkspacePath(f.directory, currentIdentity);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(olderIdentity, 1, () => true, "review");
    await navigation.complete(currentIdentity, 1, () => true, "terminal");

    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, olderIdentity, navigation);

    assert.equal(result.history.diagnostic, null);
    assert.equal(result.navigation?.ok, true);
    assert.deepEqual(navigation.read().entries, [{ workspaceIdentity: currentIdentity, lastCentralSurface: "terminal" }]);
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, [currentIdentity]);
  } finally { f.close(); }
});

test("unrecognized, alias, and failed history forgets preserve navigation entries", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    const alias = join(f.directory, "alias");
    mkdirSync(workspace); symlinkSync(workspace, alias, "dir");
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(identity, 1, () => true, "review");
    const source = readFileSync(workspaceNavigationMemoryPath(f.directory));

    assert.equal((await forgetRememberedWorkspaceWithNavigation(f.directory, alias, navigation)).navigation, null);
    assert.equal((await forgetRememberedWorkspaceWithNavigation(f.directory, join(f.directory, "unknown"), navigation)).navigation, null);
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
    writeFileSync(workspaceMemoryPath(f.directory), "{corrupt");
    assert.equal((await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation)).history.diagnostic?.code, "corrupt_history");
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), source);
  } finally { f.close(); }
});

test("an exact remembered shortcut stays removable if its old path is retargeted", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    const movedWorkspace = join(f.directory, "workspace-moved");
    const replacementTarget = join(f.directory, "replacement-target");
    mkdirSync(workspace);
    mkdirSync(replacementTarget);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(identity, 1, () => true, "review");

    renameSync(workspace, movedWorkspace);
    symlinkSync(replacementTarget, workspace, "dir");

    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation);

    assert.equal(result.navigation?.ok, true);
    assert.equal(result.history.lastWorkspacePath, null);
    assert.deepEqual(result.history.recentWorkspacePaths, []);
    assert.deepEqual(navigation.read().entries, []);
  } finally { f.close(); }
});

test("missing but retained canonical workspace identity can be pruned after invalid destination", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "removed");
    mkdirSync(workspace);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(identity, 1, () => true, "review");
    rmSync(workspace, { recursive: true });
    const result = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation);
    assert.equal(result.navigation?.ok, true);
    assert.deepEqual(navigation.read().entries, []);
  } finally { f.close(); }
});

test("forget retry clears exactly one navigation entry after the first deletion fails", async () => {
  const f = fixture();
  try {
    const older = join(f.directory, "older");
    const current = join(f.directory, "current");
    mkdirSync(older); mkdirSync(current);
    const olderIdentity = realpathSync.native(older);
    const currentIdentity = realpathSync.native(current);
    rememberWorkspacePath(f.directory, olderIdentity);
    rememberWorkspacePath(f.directory, currentIdentity);
    let failNext = false;
    const navigation = createWorkspaceNavigationMemory(f.directory, (temporary, target) => {
      if (failNext) { failNext = false; throw new Error("injected navigation save failure"); }
      writeFileSync(target, readFileSync(temporary));
    });
    navigation.read();
    await navigation.complete(olderIdentity, 1, () => true, "review");
    await navigation.complete(currentIdentity, 1, () => true, "terminal");

    failNext = true;
    const first = await forgetRememberedWorkspaceWithNavigation(f.directory, olderIdentity, navigation);
    assert.equal(first.history.diagnostic, null);
    assert.deepEqual(first.navigation, { ok: false, diagnostic: "write_failed" });
    assert.deepEqual(first.history.recentWorkspacePaths, [currentIdentity, olderIdentity],
      "a rejected IPC leaves the existing visible history snapshot retryable");
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, [currentIdentity, olderIdentity]);
    assert.deepEqual(navigation.read().entries.map((entry) => entry.workspaceIdentity), [currentIdentity, olderIdentity]);

    const retried = await forgetRememberedWorkspaceWithNavigation(f.directory, olderIdentity, navigation);
    assert.equal(retried.navigation?.ok, true);
    assert.deepEqual(retried.history.recentWorkspacePaths, [currentIdentity]);
    assert.deepEqual(readWorkspaceMemory(f.directory).recentWorkspacePaths, [currentIdentity]);
    assert.deepEqual(navigation.read().entries, [{ workspaceIdentity: currentIdentity, lastCentralSurface: "terminal" }]);
  } finally { f.close(); }
});

test("navigation-only exact-key retry survives a prior partial forget", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    mkdirSync(workspace);
    const identity = realpathSync.native(workspace);
    rememberWorkspacePath(f.directory, identity);
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(identity, 1, () => true, "review");
    forgetWorkspacePath(f.directory, identity);

    const read = navigation.read;
    navigation.read = () => ({ entries: [], revision: 0, diagnostic: "lock_timeout" });
    const unreadableRetry = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation);
    assert.deepEqual(unreadableRetry.navigation, { ok: false, diagnostic: "lock_timeout" });
    navigation.read = read;
    assert.deepEqual(navigation.read().entries.map((entry) => entry.workspaceIdentity), [identity]);

    const retried = await forgetRememberedWorkspaceWithNavigation(f.directory, identity, navigation);
    assert.equal(retried.navigation?.ok, true);
    assert.deepEqual(navigation.read().entries, []);
  } finally { f.close(); }
});

test("navigation-only alias cannot be pruned through the forget retry path", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    const alias = join(f.directory, "alias");
    mkdirSync(workspace); symlinkSync(workspace, alias, "dir");
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(alias, 1, () => true, "review");
    const before = readFileSync(workspaceNavigationMemoryPath(f.directory));

    assert.equal((await forgetRememberedWorkspaceWithNavigation(f.directory, alias, navigation)).navigation, null);
    assert.deepEqual(readFileSync(workspaceNavigationMemoryPath(f.directory)), before);
  } finally { f.close(); }
});

test("navigation-only aliases are canonicalized before forgetting", async () => {
  const f = fixture();
  try {
    const workspace = join(f.directory, "workspace");
    const alias = join(f.directory, "alias");
    mkdirSync(workspace);
    symlinkSync(workspace, alias, "dir");
    const navigation = createWorkspaceNavigationMemory(f.directory);
    navigation.read();
    await navigation.complete(alias, 1, () => true, "review");
    const canonicalized: string[] = [];

    const result = await forgetRememberedWorkspaceWithNavigation(
      f.directory,
      alias,
      navigation,
      undefined,
      (path) => { canonicalized.push(path); return canonicalWorkspacePath(path); },
    );

    assert.equal(result.navigation, null);
    assert.deepEqual(canonicalized, [alias]);
  } finally { f.close(); }
});
