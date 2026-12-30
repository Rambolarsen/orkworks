import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import { workspaceInterest } from "../electron/orklorePreference.ts";

function fixture(t: TestContext) {
  const root = mkdtempSync(join(tmpdir(), "ork-interest-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const profile = join(root, "profile");
  mkdirSync(profile);
  const a = join(root, "atlas");
  const b = join(root, "fern");
  for (const dir of [a, b]) mkdirSync(join(dir, ".git"), { recursive: true });
  const access = (workspaceIdentity: string, generation = 1, isCurrent = () => true) =>
    (change?: unknown) => workspaceInterest(profile, { workspaceIdentity, generation, isCurrent }, workspaceIdentity, change);
  return { a, b, profile, access };
}

test("interest defaults off, survives reopening and clears only the current checkout", async t => {
  const { a, b, profile, access } = fixture(t);
  const initial = await access(a)();
  assert.equal(initial.interested, false);
  assert.deepEqual(readdirSync(profile), []);
  await access(a)({ ...initial, interested: true });
  const [name] = readdirSync(profile);
  assert.ok(!name.includes("atlas") && !readFileSync(join(profile, name), "utf8").includes(a));
  const second = await access(b)();
  assert.equal(second.interested, false);
  await access(b)({ ...second, interested: true });
  const reopened = await access(a, 3)();
  assert.equal(reopened.interested, true);
  await access(a, 3)({ ...reopened, interested: false });
  assert.equal((await access(a)()).interested, false);
  assert.equal((await access(b)()).interested, true);
  assert.deepEqual(readdirSync(a), [".git"]);
});

test("a stale panel, mismatched path or malformed request cannot save a choice", async t => {
  const { a, b, profile, access } = fixture(t);
  const change = { ...await access(a)(), interested: true };
  await assert.rejects(access(b)(change));
  await assert.rejects(access(a, 2)(change));
  await assert.rejects(access(a, 1, () => false)(change));
  await assert.rejects(access(a)({ ...change, interested: "yes" }));
  await assert.rejects(workspaceInterest(profile, { workspaceIdentity: a, generation: 1, isCurrent: () => true }, b, change));
  assert.deepEqual(readdirSync(profile), []);
});

test("missing and replaced Git metadata cannot inherit the previous choice", async t => {
  const { a, access } = fixture(t);
  const saved = await access(a)({ ...await access(a)(), interested: true });
  renameSync(join(a, ".git"), join(a, "previous"));
  await assert.rejects(access(a)());
  mkdirSync(join(a, ".git"));
  assert.equal((await access(a)()).interested, false);
  await assert.rejects(access(a)(saved));
});

test("wrong scope and damaged settings are off and a failed removal cannot report success", async t => {
  const { a, profile, access } = fixture(t);
  const on = await access(a)({ ...await access(a)(), interested: true });
  const file = join(profile, readdirSync(profile)[0]);
  for (const old of ["interest-v0", "invalid"]) {
    writeFileSync(file, old);
    assert.equal((await access(a)()).interested, false);
  }
  rmSync(file);
  mkdirSync(file);
  await assert.rejects(access(a)({ ...on, interested: false }));
});

test("retargeting a linked worktree in place invalidates the old preference", async t => {
  const { a, access } = fixture(t);
  const pointer = join(a, ".git");
  rmSync(pointer, { recursive: true });
  writeFileSync(pointer, "gitdir: /example/first");
  await access(a)({ ...await access(a)(), interested: true });
  assert.equal((await access(a)()).interested, true);
  writeFileSync(pointer, "gitdir: /example/another");
  assert.equal((await access(a)()).interested, false);
});
