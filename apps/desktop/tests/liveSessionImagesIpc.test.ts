import test from "node:test";
import assert from "node:assert/strict";
import {
  normalizeLiveImageAttachment,
  submitLiveSessionImages,
} from "../electron/sessionImages.ts";

// Minimal valid 1x1 PNG bytes (with valid PNG signature and IHDR).
const TINY_PNG_BASE64 = Buffer.from([
  137, 80, 78, 71, 13, 10, 26, 10,
  0, 0, 0, 13, 73, 72, 68, 82,
  0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
  31, 21, 196, 137,
]).toString("base64");

const SESSION_ID = "aaaaaaaa-1111-4111-8111-111111111111";

test("normalizeLiveImageAttachment validates canonical UUID, workspace, and image entries", () => {
  const valid = normalizeLiveImageAttachment({
    sessionId: SESSION_ID,
    workspacePath: "/Users/alice/repo",
    images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
  });
  assert.equal(valid.sessionId, SESSION_ID);
  assert.equal(valid.expectedWorkspacePath, "/Users/alice/repo");
  assert.equal(valid.images.length, 1);

  assert.throws(
    () =>
      normalizeLiveImageAttachment({
        sessionId: SESSION_ID.toUpperCase(),
        workspacePath: "/Users/alice/repo",
        images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
      }),
    /Invalid session ID/,
  );

  assert.throws(
    () =>
      normalizeLiveImageAttachment({
        sessionId: "../escape",
        workspacePath: "/Users/alice/repo",
        images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
      }),
    /Invalid session ID/,
  );

  assert.throws(
    () =>
      normalizeLiveImageAttachment({
        sessionId: SESSION_ID,
        workspacePath: "",
        images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
      }),
    /Open a workspace/,
  );

  assert.throws(
    () =>
      normalizeLiveImageAttachment({
        sessionId: SESSION_ID,
        workspacePath: "/Users/alice/repo",
        images: [],
      }),
    /Attach between one and eight images/,
  );

  assert.throws(
    () =>
      normalizeLiveImageAttachment({
        sessionId: SESSION_ID,
        workspacePath: "/Users/alice/repo",
        images: [{ name: "fake.png", mimeType: "image/png", dataBase64: Buffer.from("not-png").toString("base64") }],
      }),
    /does not match its contents/,
  );
});

test("submitLiveSessionImages uses ?scope=live fast path, sends main token, and validates paths", async () => {
  const calls: Array<{ url: string; method: string; token: string | null; body: unknown }> = [];
  const fetchImpl = async (input: string | URL, init?: RequestInit): Promise<Response> => {
    const url = String(input);
    const headers = new Headers(init?.headers);
    calls.push({
      url,
      method: init?.method ?? "GET",
      token: headers.get("x-orkworks-open-plan-token"),
      body: init?.body ? JSON.parse(String(init.body)) : null,
    });
    if (url.endsWith("/session-image-context?scope=live")) {
      return new Response(JSON.stringify({ version: 1, liveAttach: true }), { status: 200 });
    }
    if (url.endsWith(`/sessions/${SESSION_ID}/images`)) {
      return new Response(
        JSON.stringify({ paths: [`/tmp/session-images/${SESSION_ID}/live-22222222-2222-4222-8222-222222222222.png`] }),
        { status: 200 },
      );
    }
    return new Response("unexpected", { status: 404 });
  };

  const request = normalizeLiveImageAttachment({
    sessionId: SESSION_ID,
    workspacePath: "/Users/alice/repo",
    images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
  });

  const result = await submitLiveSessionImages(4321, "main-secret", request, undefined, fetchImpl);
  assert.deepEqual(result, {
    paths: [`/tmp/session-images/${SESSION_ID}/live-22222222-2222-4222-8222-222222222222.png`],
  });
  assert.equal(calls.length, 2);
  assert.equal(calls[0].url, "http://127.0.0.1:4321/session-image-context?scope=live");
  assert.equal(calls[1].url, `http://127.0.0.1:4321/sessions/${SESSION_ID}/images`);
  assert.equal(calls[1].method, "POST");
  assert.equal(calls[1].token, "main-secret");
  assert.deepEqual(calls[1].body, {
    expectedWorkspacePath: "/Users/alice/repo",
    images: request.images,
  });
});

test("submitLiveSessionImages rejects older sidecar without liveAttach, false liveAttach, aborts, and malformed responses", async () => {
  const request = normalizeLiveImageAttachment({
    sessionId: SESSION_ID,
    workspacePath: "/Users/alice/repo",
    images: [{ name: "shot.png", mimeType: "image/png", dataBase64: TINY_PNG_BASE64 }],
  });

  await assert.rejects(
    () =>
      submitLiveSessionImages(4321, "main-secret", request, undefined, async () =>
        new Response(JSON.stringify({ version: 1, supportedHarnesses: ["codex"] }), { status: 200 }),
      ),
    /does not support live terminal image attachments/,
  );

  await assert.rejects(
    () =>
      submitLiveSessionImages(4321, "main-secret", request, undefined, async () =>
        new Response(JSON.stringify({ version: 1, liveAttach: false }), { status: 200 }),
      ),
    /unavailable for this workspace storage/,
  );

  const controller = new AbortController();
  let postCalled = false;
  await assert.rejects(
    () =>
      submitLiveSessionImages(4321, "main-secret", request, controller.signal, async (input) => {
        if (String(input).includes("scope=live")) {
          controller.abort();
          return new Response(JSON.stringify({ version: 1, liveAttach: true }), { status: 200 });
        }
        postCalled = true;
        return new Response(JSON.stringify({ paths: ["/tmp/x.png"] }), { status: 200 });
      }),
  );
  assert.equal(postCalled, false);

  await assert.rejects(
    () =>
      submitLiveSessionImages(4321, "main-secret", request, undefined, async (input) => {
        if (String(input).includes("scope=live")) {
          return new Response(JSON.stringify({ version: 1, liveAttach: true }), { status: 200 });
        }
        return new Response(JSON.stringify({ paths: [] }), { status: 200 });
      }),
    /invalid image attachment response/,
  );
});
