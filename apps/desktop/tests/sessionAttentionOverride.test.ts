import assert from "node:assert/strict";
import test from "node:test";
import {
  requestSessionAttentionOverride,
  validateSessionAttentionOverrideRequest,
} from "../electron/sessionAttentionOverride.ts";

test("validateSessionAttentionOverrideRequest accepts valid set and automatic payloads", () => {
  for (const attention of ["working", "idle", "needs_you", "blocked", "failed"] as const) {
    assert.doesNotThrow(() =>
      validateSessionAttentionOverrideRequest({
        sessionId: "session_1-abc",
        workspaceIdentity: "/workspace/repo",
        action: "set",
        attention,
      }),
    );
  }
  assert.doesNotThrow(() =>
    validateSessionAttentionOverrideRequest({
      sessionId: "session_1-abc",
      workspaceIdentity: "/workspace/repo",
      action: "automatic",
    }),
  );
});

test("validateSessionAttentionOverrideRequest rejects invalid statuses, fields, and IDs", () => {
  const invalidPayloads: unknown[] = [
    null,
    {},
    { sessionId: "../bad", workspaceIdentity: "/repo", action: "automatic" },
    { sessionId: "ok", workspaceIdentity: "", action: "automatic" },
    { sessionId: "ok", workspaceIdentity: "/repo\n", action: "automatic" },
    { sessionId: "ok", workspaceIdentity: "/repo", action: "set" },
    { sessionId: "ok", workspaceIdentity: "/repo", action: "set", attention: "capped" },
    { sessionId: "ok", workspaceIdentity: "/repo", action: "set", attention: "done" },
    { sessionId: "ok", workspaceIdentity: "/repo", action: "automatic", attention: "working" },
    { sessionId: "ok", workspaceIdentity: "/repo", action: "read" },
  ];
  for (const payload of invalidPayloads) {
    assert.throws(
      () => validateSessionAttentionOverrideRequest(payload),
      /Invalid status override request/,
    );
  }
});

test("requestSessionAttentionOverride sends privileged token, validates response, and surfaces errors", async () => {
  let seenUrl = "";
  let seenToken = "";
  let seenBody = "";
  const fetchOk = (async (url: string | URL | Request, init?: RequestInit) => {
    seenUrl = String(url);
    seenToken = (init?.headers as Record<string, string>)["x-orkworks-open-plan-token"] ?? "";
    seenBody = String(init?.body ?? "");
    return new Response(JSON.stringify({ attention: "blocked", automatic: false }), {
      status: 200,
      headers: { "Content-Type": "application/json" },
    });
  }) as typeof fetch;

  const result = await requestSessionAttentionOverride(
    "http://127.0.0.1:4123",
    {
      sessionId: "sess-1",
      workspaceIdentity: "/repo",
      action: "set",
      attention: "blocked",
    },
    "desktop-secret-token",
    fetchOk,
    new AbortController().signal,
  );
  assert.equal(seenUrl, "http://127.0.0.1:4123/sessions/sess-1/attention-override");
  assert.equal(seenToken, "desktop-secret-token");
  assert.deepEqual(JSON.parse(seenBody), {
    workspaceIdentity: "/repo",
    action: "set",
    attention: "blocked",
  });
  assert.deepEqual(result, { attention: "blocked", automatic: false });

  const fetchErr = (async () =>
    new Response("Manual status override is only available for live sessions.", {
      status: 409,
    })) as typeof fetch;
  await assert.rejects(
    requestSessionAttentionOverride(
      "http://127.0.0.1:4123",
      { sessionId: "sess-1", workspaceIdentity: "/repo", action: "automatic" },
      "desktop-secret-token",
      fetchErr,
      new AbortController().signal,
    ),
    /only available for live sessions/,
  );

  const fetchMalformed = (async () =>
    new Response(JSON.stringify({ attention: 42, automatic: "no" }), {
      status: 200,
    })) as typeof fetch;
  await assert.rejects(
    requestSessionAttentionOverride(
      "http://127.0.0.1:4123",
      { sessionId: "sess-1", workspaceIdentity: "/repo", action: "automatic" },
      "desktop-secret-token",
      fetchMalformed,
      new AbortController().signal,
    ),
    /Invalid session status override response/,
  );
});

test("dismiss sends only the displayed Peon alert timestamp and rejects ambiguous requests", async () => {
  const request = { action: "dismiss_peon", sessionId: "live", workspaceIdentity: "/repo", attentionUpdatedAt: "2026-12-20T09:00:00Z" };
  for (const invalid of [{attentionUpdatedAt: undefined}, {attentionUpdatedAt: ""}, {attention: "idle"}, {action: "automatic"}]) {
    assert.throws(() => validateSessionAttentionOverrideRequest({...request, ...invalid}));
  }
  const result = await requestSessionAttentionOverride("http://localhost", request, "token", async (_, init) => {
    assert.deepEqual(JSON.parse(String(init?.body)), { action: request.action, workspaceIdentity: "/repo", attentionUpdatedAt: request.attentionUpdatedAt });
    return Response.json({ attention: null, automatic: true });
  }, new AbortController().signal);
  assert.equal(result.automatic, true);
});
