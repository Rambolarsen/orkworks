import assert from "node:assert/strict";
import test from "node:test";
import { isOpeningSettled, storageNotices, type StorageOpening } from "../src/storageNotices.ts";

const clean: StorageOpening = {
  legacyFiles: { status: "checked", changed: 0, missing: 0, examples: [] },
  cleanup: { status: "finished", pendingDeletions: 0 },
  keptWorktrees: [],
};

test("a clean opening, or a JSON workspace, has nothing to report", () => {
  assert.deepEqual(storageNotices(clean), []);
  assert.deepEqual(storageNotices(null), []);
  assert.equal(isOpeningSettled(null), true);
  assert.equal(isOpeningSettled(clean), true);
});

test("a check that still runs reports nothing and is asked again", () => {
  const pending: StorageOpening = { ...clean, legacyFiles: { status: "pending" }, cleanup: { status: "pending" } };
  assert.deepEqual(storageNotices(pending), []);
  assert.equal(isOpeningSettled(pending), false);
});

test("leftovers name what happened and where", () => {
  const notices = storageNotices({
    legacyFiles: { status: "checked", changed: 2, missing: 1, examples: ["sessions/a.json"] },
    cleanup: { status: "finished", pendingDeletions: 1 },
    keptWorktrees: [{ preservedWorktreePath: "/work/kept", reason: "uncommitted changes" }],
  });
  assert.deepEqual(notices.map(notice => notice.key), ["legacy-files", "deletions", "worktrees"]);
  assert.match(notices[0].message, /2 files changed, 1 file is missing/);
  assert.deepEqual(notices[0].items, ["sessions/a.json"]);
  assert.match(notices[1].message, /1 session deletion isn't finished/);
  assert.deepEqual(notices[2].items, ["/work/kept: uncommitted changes"]);
});

test("a check that failed is not shown as clean", () => {
  const notices = storageNotices({ ...clean, legacyFiles: { status: "unavailable" }, cleanup: { status: "unavailable" } });
  assert.deepEqual(notices.map(notice => notice.key), ["legacy-files", "deletions"]);
  for (const notice of notices) assert.match(notice.message, /couldn't check/);
});
