import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as qualification from "../scripts/qualifyPackagedPrivacyRecovery.mjs";

function fixture(t, fault) {
  const root = fs.mkdtempSync(join(tmpdir(), "packaged-rights-"));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const workspace = fs.realpathSync.native(root);
  const data = join(root, "workspaces", "1234567890abcdef");
  for (const dir of ["sessions", "events"]) fs.mkdirSync(join(data, dir), { recursive: true });
  fs.writeFileSync(join(data, "origin.json"), JSON.stringify({ canonical_path: workspace }));
  let starts = 0;
  const calls = [];
  const reopen = async () => {
    starts++;
    const rows = fs.readdirSync(join(data, "sessions")).map(name =>
      JSON.parse(fs.readFileSync(join(data, "sessions", name), "utf8")));
    return async (path, method = "GET") => {
      calls.push(method + " " + path);
      if (path === "/sessions") return rows;
      const [, , id, operation] = path.split("/");
      const replay = join(data, "events", id + ".terminal");
      if (operation === "forget") {
        assert.equal(method, "DELETE");
        assert.equal(rows.find(row => row.id === id).label, "Rights target");
        fs.unlinkSync(join(data, "sessions", id + ".json"));
        if (fault !== "leftover") fs.unlinkSync(replay);
        return null;
      }
      assert.equal(operation, "terminal-output");
      if (fault === "mixed") return { lines: ["UNRELATED_PRIVATE_CONTENT"] };
      if (starts === 2 && fault === "lost control") return { lines: [] };
      return { lines: fs.existsSync(replay) ? [fs.readFileSync(replay, "utf8").trim()] : [] };
    };
  };
  return { run: () => qualification.exercisePackagedRights(root, workspace, reopen), data, calls, starts: () => starts };
}

test("packaged rights drill reopens, forgets only the target and emits aggregate evidence", async t => {
  const f = fixture(t);
  const receipt = await f.run();
  assert.equal(f.starts(), 2);
  assert.equal(f.calls.filter(call => call.startsWith("DELETE")).length, 1);
  assert.ok(Number.isSafeInteger(receipt.elapsedMs) && receipt.elapsedMs >= 0);
  assert.deepEqual(receipt, {
    access: "passed", forgetAfterRestart: "passed", unrelatedSession: "preserved",
    simulatedRecipient: "erased-after-handoff", elapsedMs: receipt.elapsedMs,
  });
});

test("a mixed access response stops before Forget and stays out of diagnostics", async t => {
  const f = fixture(t, "mixed");
  await assert.rejects(f.run(), error => /replay/.test(error.message) && !String(error).includes("UNRELATED_PRIVATE_CONTENT"));
  assert.ok(!f.calls.some(call => call.startsWith("DELETE")));
});

test("the drill rejects retained replay and loss of the unrelated session", async t => {
  await assert.rejects(fixture(t, "leftover").run(), /replay|remains/);
  await assert.rejects(fixture(t, "lost control").run(), /replay/);
});

test("the drill refuses a workspace with a different origin before writing", async t => {
  const f = fixture(t);
  fs.writeFileSync(join(f.data, "origin.json"), JSON.stringify({ canonical_path: tmpdir() }));
  await assert.rejects(f.run(), /origin/);
  assert.deepEqual(fs.readdirSync(join(f.data, "sessions")), []);
});
