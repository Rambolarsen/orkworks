import test from "node:test";
import assert from "node:assert/strict";
import { createCreationDraftRecovery, type CreationDraftSnapshot, type CreationDraftScope } from "../src/creationDraftRecovery.ts";

const scope = (workspaceIdentity: string, generation: number): CreationDraftScope => ({ workspaceIdentity, generation });
const draft = (prompt = "  Original task\nwith exact spacing  "): CreationDraftSnapshot => ({
  prompt, harnessId: "codex", model: "fixture-model", reasoningEffort: "high", customModel: false,
});
function reserve(owner: ReturnType<typeof createCreationDraftRecovery>, at: CreationDraftScope, value = draft()) {
  const result = owner.begin(at, value);
  assert.equal(result.kind, "reserved");
  return result.id;
}

const a = scope("/one/project", 1);
const b = scope("/two/project", 2);
const reopened = scope(a.workspaceIdentity, 3);

test("a pre-dispatch attempt parks on transition and only the original ready workspace can recover it", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  assert.equal(owner.view(a).entry, null, "the current draft is already visible");
  owner.transition(b);
  assert.equal(owner.view(b).entry, null);
  assert.equal(owner.restore(a, id), null, "old generation cannot recover");
  assert.equal(owner.restore(b, id), null);
  owner.transition(reopened);
  const entry = owner.view(reopened).entry;
  assert.equal(entry?.id, id);
  assert.equal(entry?.outcome, "not-submitted");
  assert.deepEqual(owner.restore(reopened, id), draft());
  assert.equal(owner.view(reopened).entry, null);
  assert.deepEqual(owner.view(reopened).restored, { id, outcome: "not-submitted" });
  owner.transition(null);
  owner.transition(scope(a.workspaceIdentity, 4));
  assert.deepEqual(owner.view(scope(a.workspaceIdentity, 4)).entry?.draft, draft(), "switch without Start preserves the attempted version");
});

test("late definitive rejection and late acceptance update only the relevant retained attempt", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  owner.observe(id, "unconfirmed");
  owner.transition(b);
  owner.transition(reopened);
  assert.equal(owner.view(reopened).entry?.outcome, "unconfirmed");
  assert.deepEqual(owner.restore(reopened, id), draft());
  owner.observe(id, "workspace-unavailable");
  assert.deepEqual(owner.view(reopened).restored, { id, outcome: "workspace-unavailable" });
  const fresh = reserve(owner, reopened, draft("new"));
  owner.observe(fresh, "unconfirmed");
  owner.observe(id, "accepted");
  owner.transition(null);
  owner.transition(scope(a.workspaceIdentity, 4));
  assert.equal(owner.view(scope(a.workspaceIdentity, 4)).entry?.draft.prompt, "new");
  owner.restore(scope(a.workspaceIdentity, 4), fresh);
  owner.observe(fresh, "accepted");
  assert.deepEqual(owner.view(scope(a.workspaceIdentity, 4)).restored, { id: fresh, outcome: "accepted" });
  owner.transition(null);
  owner.transition(scope(a.workspaceIdentity, 5));
  assert.equal(owner.view(scope(a.workspaceIdentity, 5)).entry, null, "accepted receipt clears stored content");
});

test("explicit abandonment clears only the visible attempt and discard is identity fenced", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  owner.transition(null);
  owner.transition(reopened);
  owner.abandon(reopened);
  assert.equal(owner.view(reopened).entry?.id, id, "leaving an unrelated composer preserves recovery");
  owner.restore(reopened, id);
  owner.abandon(a);
  assert.equal(owner.view(reopened).restored?.id, id);
  owner.abandon(reopened);
  owner.transition(scope(a.workspaceIdentity, 4));
  assert.equal(owner.view(scope(a.workspaceIdentity, 4)).entry, null);
  const second = reserve(owner, scope(a.workspaceIdentity, 4));
  owner.transition(null);
  owner.transition(scope(a.workspaceIdentity, 5));
  owner.discard(scope(a.workspaceIdentity, 4), second);
  assert.equal(owner.view(scope(a.workspaceIdentity, 5)).entry?.id, second);
  owner.discard(scope(a.workspaceIdentity, 5), second);
  assert.equal(owner.view(scope(a.workspaceIdentity, 5)).entry, null);
});

test("budget exhaustion preserves older entries, and explicit bypass does not evict them", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  owner.transition(reopened);
  assert.equal(owner.begin(reopened, draft("é".repeat(150_000))).kind, "unavailable");
  assert.equal(owner.view(reopened).entry?.id, id);
  assert.equal(owner.begin(reopened, draft("é".repeat(150_000)), true).kind, "proceed");
  assert.equal(owner.view(reopened).entry?.id, id);
  for (let index = 1; index < 8; index++) {
    const next = scope(`/workspaces/${index}`, index + 3);
    owner.transition(next);
    reserve(owner, next);
  }
  const ninth = scope("/ninth", 12);
  owner.transition(ninth);
  assert.equal(owner.begin(ninth, draft()).kind, "unavailable");
  owner.transition(scope(a.workspaceIdentity, 13));
  assert.equal(owner.view(scope(a.workspaceIdentity, 13)).entry?.id, id);
  owner.dispose();
  assert.equal(owner.view(scope(a.workspaceIdentity, 13)).entry, null);
});

test("aggregate bytes are bounded independently of the workspace count", () => {
  const owner = createCreationDraftRecovery();
  for (let index = 0; index < 4; index++) {
    const next = scope(`/size/${index}`, index + 1);
    owner.transition(next);
    reserve(owner, next, draft("x".repeat(250_000)));
  }
  const next = scope("/size/overflow", 5);
  owner.transition(next);
  assert.equal(owner.begin(next, draft("x".repeat(60_000))).kind, "unavailable");
});

test("excluded starts and stale generations cannot retain or dispatch recovery data", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  owner.transition(reopened);
  assert.equal(owner.begin(a, draft()).kind, "stale");
  assert.equal(owner.begin(reopened, null).kind, "proceed");
  assert.equal(owner.view(reopened).entry, null);
  owner.observe(id, "accepted");
  assert.equal(owner.view(reopened).restored, null);
  owner.transition(null);
  assert.equal(owner.begin(reopened, draft()).kind, "stale");
});


test("the owner requires acknowledgment of the latest restored outcome even before the UI rerenders", () => {
  const owner = createCreationDraftRecovery();
  owner.transition(a);
  const id = reserve(owner, a);
  owner.observe(id, "unconfirmed");
  owner.transition(reopened);
  owner.restore(reopened, id);
  assert.equal(owner.begin(reopened, draft()).kind, "acknowledgment-required");
  const ack = { id, outcome: "unconfirmed" as const };
  owner.observe(id, "accepted");
  assert.equal(owner.begin(reopened, draft(), false, ack).kind, "acknowledgment-required");
  assert.equal(owner.begin(reopened, null, false, ack).kind, "acknowledgment-required");
  const next = owner.begin(reopened, draft(), false, { id, outcome: "accepted" });
  assert.equal(next.kind, "reserved");
  assert.equal(owner.ownsAttempt(reopened, next.id), true);
  owner.abandon(reopened);
  assert.equal(owner.ownsAttempt(reopened, next.id), false);
});
