import test from "node:test";
import assert from "node:assert/strict";
import {
  normalizeManagedWorktreeCreation,
  normalizeRemoveManagedWorktree,
  submitManagedWorktreeSession,
  submitRemoveManagedWorktree,
} from "../electron/managedWorktree.ts";

const png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

test("normalizeManagedWorktreeCreation validates worktreeMode, workspace path, baseRef, and optional images", () => {
  const basic = normalizeManagedWorktreeCreation({
    harnessId: "codex",
    expectedWorkspacePath: "/tmp/repo",
    worktreeMode: "new",
    baseRef: "  main  ",
    initialPrompt: "Investigate worktree support",
  });
  assert.equal(basic.worktreeMode, "new");
  assert.equal(basic.expectedWorkspacePath, "/tmp/repo");
  assert.equal(basic.baseRef, "main");
  assert.equal(basic.initialImages, undefined);

  const withImages = normalizeManagedWorktreeCreation({
    harnessId: "codex",
    expectedWorkspacePath: "/tmp/repo",
    worktreeMode: "new",
    baseRef: "origin/main",
    initialImages: [{ name: "shot.png", mimeType: "image/png", dataBase64: png }],
  });
  assert.equal(withImages.initialImages?.length, 1);
  assert.equal(normalizeManagedWorktreeCreation({ ...basic, terminalColorMode: "dark" }).terminalColorMode, "dark");
  assert.equal(normalizeManagedWorktreeCreation({ ...basic, terminalColorMode: "dark", terminalColorReplyVersion: 1 }).terminalColorReplyVersion, 1);
  assert.equal(normalizeManagedWorktreeCreation({ ...basic, terminalColorMode: "dark", terminalColorReplyVersion: 2 }).terminalColorReplyVersion, undefined);
  assert.equal(normalizeManagedWorktreeCreation({ ...basic, terminalColorMode: ["dark"] }).terminalColorMode, undefined);

  assert.throws(() => normalizeManagedWorktreeCreation({ worktreeMode: "current", expectedWorkspacePath: "/tmp/repo" }));
  assert.throws(() => normalizeManagedWorktreeCreation({ worktreeMode: "new", expectedWorkspacePath: "" }));
  assert.throws(() => normalizeManagedWorktreeCreation({ worktreeMode: "new", expectedWorkspacePath: "/tmp/repo", baseRef: "   " }));
  assert.throws(() => normalizeManagedWorktreeCreation({ worktreeMode: "new", expectedWorkspacePath: "/tmp/repo", initialPrompt: "x".repeat(65537) }));
});

test("submitManagedWorktreeSession sends desktop token without acceptance-ambiguous timeout and preserves errors", async () => {
  const controller = new AbortController();
  const calls: Array<{ url: string; init?: RequestInit }> = [];
  const fetchImpl = async (url: string, init?: RequestInit) => {
    calls.push({ url, init });
    return new Response(JSON.stringify({ id: "wt-1", status: "creating" }), { status: 200 });
  };
  const request = normalizeManagedWorktreeCreation({
    harnessId: "claude-code",
    expectedWorkspacePath: "/tmp/repo",
    worktreeMode: "new",
    baseRef: "main",
  });
  const result = await submitManagedWorktreeSession(4321, "desktop-secret", request, controller.signal, fetchImpl);
  assert.deepEqual(result, { id: "wt-1", status: "creating" });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "http://127.0.0.1:4321/sessions");
  assert.equal((calls[0].init?.headers as Record<string, string>)["x-orkworks-open-plan-token"], "desktop-secret");
  assert.equal(calls[0].init?.signal, controller.signal);
  const body = JSON.parse(calls[0].init?.body as string);
  assert.equal(body.worktreeMode, "new");
  assert.equal(body.baseRef, "main");
  assert.equal(body.expectedWorkspacePath, "/tmp/repo");

  for (const errorBody of ["Base branch does not exist locally.", JSON.stringify({ error: "Base branch does not exist locally." })]) {
    const failingFetch = async () => new Response(errorBody, { status: 400 });
    await assert.rejects(
      () => submitManagedWorktreeSession(4321, "desktop-secret", request, undefined, failingFetch),
      /Base branch does not exist locally\./,
    );
  }
});

test("submitManagedWorktreeSession negotiates image capability when images and new worktree are combined", async () => {
  const calls: Array<{ url: string; init?: RequestInit }> = [];
  const fetchImpl = async (url: string, init?: RequestInit) => {
    calls.push({ url, init });
    if (init?.method === "POST") {
      return new Response(JSON.stringify({ id: "wt-img-1" }), { status: 200 });
    }
    return new Response(JSON.stringify({ version: 1, supportedHarnesses: ["codex"] }), { status: 200 });
  };
  const request = normalizeManagedWorktreeCreation({
    harnessId: "codex",
    expectedWorkspacePath: "/tmp/repo",
    worktreeMode: "new",
    baseRef: "main",
    initialImages: [{ name: "a.png", mimeType: "image/png", dataBase64: png }],
  });
  const created = await submitManagedWorktreeSession(4321, "desktop-secret", request, undefined, fetchImpl);
  assert.deepEqual(created, { id: "wt-img-1" });
  assert.equal(calls.length, 2);
  assert.equal(calls[0].url, "http://127.0.0.1:4321/session-image-context");
  assert.equal(calls[1].url, "http://127.0.0.1:4321/sessions");
  const payload = JSON.parse(calls[1].init?.body as string);
  assert.equal(payload.worktreeMode, "new");
  assert.equal(payload.initialImages.length, 1);
});

test("normalizeRemoveManagedWorktree and submitRemoveManagedWorktree authenticate and forward action token", async () => {
  assert.throws(() => normalizeRemoveManagedWorktree("", "sess-1", "tok-1"));
  assert.throws(() => normalizeRemoveManagedWorktree("/tmp/repo", "", "tok-1"));
  assert.throws(() => normalizeRemoveManagedWorktree("/tmp/repo", "sess-1", ""));

  const req = normalizeRemoveManagedWorktree("/tmp/repo", "sess/1", "action-tok");
  const calls: Array<{ url: string; init?: RequestInit }> = [];
  const fetchImpl = async (url: string, init?: RequestInit) => {
    calls.push({ url, init });
    return new Response(JSON.stringify({ sessionState: "archived" }), { status: 200 });
  };
  await submitRemoveManagedWorktree(5555, "desktop-secret", req, undefined, fetchImpl);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].url, "http://127.0.0.1:5555/sessions/sess%2F1/managed-worktree/remove");
  assert.equal((calls[0].init?.headers as Record<string, string>)["x-orkworks-open-plan-token"], "desktop-secret");
  assert.deepEqual(JSON.parse(calls[0].init?.body as string), { token: "action-tok" });

  const conflictFetch = async () => new Response("Managed worktree still has uncommitted changes.", { status: 409 });
  await assert.rejects(
    () => submitRemoveManagedWorktree(5555, "desktop-secret", req, undefined, conflictFetch),
    /uncommitted changes/i,
  );
});

test("explicit transfer uses the protected route and never forwards unrelated launch options", async () => {
  const transfer = { workspace: "/ws", root: "/linked", branch: "work", closedToken: "token", backgroundJobsStopped: true };
  const options = {
    transfer, harnessId: "claude-code", initialPrompt: "reviewed", expectedWorkspacePath: "/ws",
    continuationLineage: { predecessorSessionId: "source", lineageId: "source", continuationIndex: 1, handoverDigest: "a".repeat(64) },
  };
  assert.throws(() => normalizeManagedWorktreeCreation({ ...options, transfer: { ...transfer, backgroundJobsStopped: false } }));
  assert.throws(() => normalizeManagedWorktreeCreation({ ...options, harnessId: "codex" }));
  const request = normalizeManagedWorktreeCreation(options);
  await submitManagedWorktreeSession(1234, "authority", request, undefined, async (url, init) => {
    assert.ok(String(url).endsWith("/sessions/worktree-transfer"));
    const body = JSON.parse(String(init?.body));
    assert.deepEqual(body.transfer, transfer);
    assert.equal(body.worktreeMode, undefined);
    assert.equal(body.harnessId, undefined);
    return new Response(JSON.stringify({ id: "successor" }));
  });
});
