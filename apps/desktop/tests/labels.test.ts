import test from "node:test";
import assert from "node:assert/strict";

import type { SessionInfo } from "../src/api.ts";
import {
  attentionAccessibleLabel,
  attentionDetailLabel,
  attentionLabel,
  attentionReasonTitle,
  attentionRowLabel,
  attentionTone,
  detailActionZone,
  lastActivity,
  lastActivityTimestamp,
  lifecyclePhaseLabel,
  liveAttentionReason,
  memoryStateLabel,
  nextRelativeTimeRefreshMs,
  nextRelativeTimeDeadlineMs,
  relativeTime,
  resumeActionLabel,
  resumeChoices,
  brainPrivacyBlockedNotice,
  peonPrivacyBlockedNotice,
  peonTimeoutNotice,
  situationHeadline,
  situationTail,
  sourceLabel,
  sourceWithConfidence,
  VOCAB,
  workPhaseLabel,
} from "../src/labels.ts";

function baseSession(overrides: Partial<SessionInfo> = {}): SessionInfo {
  return {
    id: "s1",
    label: "session",
    status: "running",
    cwd: "/home/user/orkworks",
    created_at: "2026-06-19T12:00:00Z",
    memoryState: "live",
    resumeStrategy: "none",
    ...overrides,
  };
}

test("peonTimeoutNotice explains which provider and model need attention", () => {
  const notice = peonTimeoutNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "failed",
      reason: "provider_exhausted",
      lastAttemptAt: "2026-09-03T16:58:04Z",
      lastSuccessfulInferenceAt: null,
      providerId: "ollama",
      providerModel: "gemma4:latest",
      attemptCount: 3,
      errorSummary: "Ollama generate request timed out",
      observationCount: 0,
    },
  }));

  assert.deepEqual(notice, {
    providerLabel: "Ollama",
    model: "gemma4:latest",
    message: "Peon couldn't analyze this session because Ollama / gemma4:latest timed out. Check the provider or choose another model in Settings.",
  });
});

test("peonTimeoutNotice stays quiet for successful or non-timeout diagnostics", () => {
  assert.equal(peonTimeoutNotice(baseSession()), null);
  assert.equal(peonTimeoutNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "failed",
      reason: "provider_exhausted",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "ollama",
      providerModel: "gemma4:latest",
      attemptCount: 1,
      errorSummary: "model returned invalid JSON",
      observationCount: 0,
    },
  })), null);
});

test("peonTimeoutNotice keeps the historical Aider display label", () => {
  const notice = peonTimeoutNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "failed",
      reason: "provider_exhausted",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "aider",
      providerModel: null,
      attemptCount: 1,
      errorSummary: "request timed out",
      observationCount: 0,
    },
  }));

  assert.equal(notice?.message, "Peon couldn't analyze this session because Aider timed out. Check the provider or choose another model in Settings.");
});

test("peonTimeoutNotice uses the built-in Codex display label", () => {
  const notice = peonTimeoutNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "failed",
      reason: "timeout",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "codex",
      providerModel: "gpt-5",
      attemptCount: 1,
      errorSummary: "provider inference timed out",
      observationCount: 0,
    },
  }));

  assert.equal(notice?.message, "Peon couldn't analyze this session because Codex / gpt-5 timed out. Check the provider or choose another model in Settings.");
});

test("peonPrivacyBlockedNotice maps every typed privacy_* blocked reason without error framing", () => {
  const cases: Array<[string | null, string, string, RegExp]> = [
    [
      "privacy_awaiting_acknowledgement",
      "Peon model analysis paused",
      "Review authorization",
      /Ollama \/ qwen-peon.*hasn't been reviewed and approved.*Deterministic session tracking continues/,
    ],
    [
      "privacy_changed_route_or_scope",
      "Peon authorization needs review",
      "Review authorization",
      /Ollama \/ qwen-peon.*model, endpoint, or workspace scope changed.*Deterministic session tracking continues/,
    ],
    [
      "privacy_revoked",
      "Peon model analysis paused",
      "Review authorization",
      /Ollama \/ qwen-peon.*authorization was revoked.*Deterministic session tracking continues/,
    ],
    [
      "privacy_recovery_unavailable",
      "Provider authorization needs recovery",
      "Open provider settings",
      /Ollama \/ qwen-peon.*needs recovery.*Deterministic session tracking continues/,
    ],
    [
      "privacy_proxy_unqualified",
      "Peon blocked by proxy configuration",
      "Open provider settings",
      /Ollama \/ qwen-peon.*proxy environment variable.*Deterministic session tracking continues/,
    ],
    [
      "privacy_authority_unavailable",
      "Provider authorization unavailable",
      "Open provider settings",
      /Ollama \/ qwen-peon.*couldn't be verified.*Deterministic session tracking continues/,
    ],
    [
      "privacy_discarded_after_send",
      "Peon result discarded",
      "Review authorization",
      /Ollama \/ qwen-peon.*changed after the request was sent.*Deterministic session tracking continues/,
    ],
    [
      null,
      "Peon model analysis paused",
      "Open provider settings",
      /Ollama \/ qwen-peon.*until provider authorization is confirmed.*Deterministic session tracking continues/,
    ],
    [
      "privacy_future_unknown_code",
      "Peon model analysis paused",
      "Open provider settings",
      /Ollama \/ qwen-peon.*until provider authorization is confirmed.*Deterministic session tracking continues/,
    ],
  ];

  for (const [reason, expectedTitle, expectedAction, expectedMessage] of cases) {
    const session = baseSession({
      peonDiagnostics: {
        schedulerState: "blocked",
        reason,
        lastAttemptAt: "2026-12-07T12:00:00Z",
        lastSuccessfulInferenceAt: null,
        providerId: "ollama",
        providerModel: "qwen-peon",
        attemptCount: 1,
        errorSummary: null,
        observationCount: 0,
      },
    });
    const notice = peonPrivacyBlockedNotice(session);
    assert.ok(notice, `expected notice for blocked reason ${String(reason)}`);
    assert.equal(notice.reason, reason ?? "blocked");
    assert.equal(notice.providerLabel, "Ollama");
    assert.equal(notice.model, "qwen-peon");
    assert.equal(notice.title, expectedTitle);
    assert.equal(notice.actionLabel, expectedAction);
    assert.match(notice.message, expectedMessage);
    // Privacy-blocked sessions must never be misclassified as provider timeout errors.
    assert.equal(peonTimeoutNotice(session), null);
  }
});

test("peonPrivacyBlockedNotice stays quiet for non-blocked scheduler states and formats missing provider/model cleanly", () => {
  assert.equal(peonPrivacyBlockedNotice(baseSession()), null);
  for (const state of ["idle", "candidate", "in_flight", "completed", "failed"] as const) {
    assert.equal(peonPrivacyBlockedNotice(baseSession({
      peonDiagnostics: {
        schedulerState: state,
        reason: "privacy_awaiting_acknowledgement",
        lastAttemptAt: null,
        lastSuccessfulInferenceAt: null,
        providerId: "ollama",
        providerModel: "qwen-peon",
        attemptCount: 1,
        errorSummary: null,
        observationCount: 0,
      },
    })), null);
  }

  const noModel = peonPrivacyBlockedNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "blocked",
      reason: "privacy_awaiting_acknowledgement",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: null,
      providerModel: null,
      attemptCount: 1,
      errorSummary: null,
      observationCount: 0,
    },
  }));
  assert.ok(noModel);
  assert.equal(noModel.providerLabel, "the configured model provider");
  assert.equal(noModel.model, null);
  assert.match(noModel.message, /the configured model provider/);

  const blankFields = peonPrivacyBlockedNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "blocked",
      reason: "   ",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "  ",
      providerModel: "   ",
      attemptCount: 1,
      errorSummary: null,
      observationCount: 0,
    },
  }));
  assert.ok(blankFields);
  assert.equal(blankFields.reason, "blocked");
  assert.equal(blankFields.providerLabel, "the configured model provider");
  assert.equal(blankFields.model, null);
  assert.doesNotMatch(blankFields.message, /\//);

  const paddedReason = peonPrivacyBlockedNotice(baseSession({
    peonDiagnostics: {
      schedulerState: "blocked",
      reason: "  privacy_revoked  ",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "ollama",
      providerModel: "qwen-peon",
      attemptCount: 1,
      errorSummary: null,
      observationCount: 0,
    },
  }));
  assert.ok(paddedReason);
  assert.equal(paddedReason.reason, "privacy_revoked");
  assert.equal(paddedReason.actionLabel, "Review authorization");
  assert.match(paddedReason.message, /authorization was revoked/);

  // Dead/historical sessions must not show a live Peon privacy-blocked notice.
  assert.equal(peonPrivacyBlockedNotice(baseSession({
    status: "ended",
    lifecycle: "dead",
    memoryState: "remembered",
    peonDiagnostics: {
      schedulerState: "blocked",
      reason: "privacy_awaiting_acknowledgement",
      lastAttemptAt: null,
      lastSuccessfulInferenceAt: null,
      providerId: "ollama",
      providerModel: "qwen-peon",
      attemptCount: 1,
      errorSummary: null,
      observationCount: 0,
    },
  })), null);
});

test("brainPrivacyBlockedNotice maps manual, background, and discarded-after-send privacy reasons cleanly", () => {
  const base = {
    configured: true,
    provider: "codex",
    model: "gpt-5.4",
    backgroundEnabled: true,
    unavailableReason: null,
    privacyBlockedReason: null as string | null,
    backgroundPrivacyBlockedReason: null as string | null,
    run: null as { state: string; blockedReason?: string | null } | null,
  };
  assert.equal(brainPrivacyBlockedNotice(null), null);
  assert.equal(brainPrivacyBlockedNotice(base), null);
  assert.equal(brainPrivacyBlockedNotice({ ...base, configured: false, privacyBlockedReason: "privacy_awaiting_acknowledgement" }), null);

  const awaiting = brainPrivacyBlockedNotice({ ...base, privacyBlockedReason: "privacy_awaiting_acknowledgement" });
  assert.equal(awaiting?.scope, "manual");
  assert.equal(awaiting?.actionLabel, "Review authorization");
  assert.match(awaiting?.message ?? "", /Codex \/ gpt-5\.4/);

  const changed = brainPrivacyBlockedNotice({ ...base, privacyBlockedReason: "privacy_changed_route_or_scope" });
  assert.equal(changed?.scope, "manual");
  assert.match(changed?.message ?? "", /changed since approval/i);

  const recovery = brainPrivacyBlockedNotice({ ...base, privacyBlockedReason: "privacy_recovery_unavailable" });
  assert.equal(recovery?.actionLabel, "Open provider settings");

  const bgOnly = brainPrivacyBlockedNotice({ ...base, backgroundPrivacyBlockedReason: "privacy_awaiting_acknowledgement" });
  assert.equal(bgOnly?.scope, "background");
  assert.match(bgOnly?.message ?? "", /automatic background Brain analysis/i);
  const bgChanged = brainPrivacyBlockedNotice({ ...base, backgroundPrivacyBlockedReason: "privacy_changed_route_or_scope" });
  assert.equal(bgChanged?.scope, "background");
  assert.match(bgChanged?.title ?? "", /needs review/i);
  const bgRevoked = brainPrivacyBlockedNotice({ ...base, backgroundPrivacyBlockedReason: "privacy_revoked" });
  assert.equal(bgRevoked?.scope, "background");
  assert.match(bgRevoked?.message ?? "", /revoked/i);
  assert.equal(brainPrivacyBlockedNotice({ ...base, backgroundEnabled: false, backgroundPrivacyBlockedReason: "privacy_awaiting_acknowledgement" }), null);

  const discarded = brainPrivacyBlockedNotice({
    ...base,
    privacyBlockedReason: "privacy_revoked",
    run: { state: "blocked", blockedReason: "privacy_discarded_after_send" },
  });
  assert.equal(discarded?.scope, "run_discarded");
  assert.match(discarded?.message ?? "", /discarded/i);
});

test("VOCAB uses 'Workspace' consistently (no 'Folder' drift)", () => {
  assert.equal(VOCAB.workspace, "Workspace");
  assert.equal(VOCAB.openWorkspace, "Open workspace…");
  assert.equal(VOCAB.switchWorkspace, "Switch workspace");
});

test("attentionLabel maps every known status to plain English", () => {
  assert.equal(attentionLabel("waiting_for_input"), "Needs you");
  assert.equal(attentionLabel("blocked"), "Blocked");
  assert.equal(attentionLabel("failed"), "Failed");
  assert.equal(attentionLabel("done"), "Done");
  assert.equal(attentionLabel("stale"), "Idle");
  assert.equal(attentionLabel("idle"), "Idle");
  assert.equal(attentionLabel("working"), "Working");
  assert.equal(attentionLabel("running"), "Running");
  assert.equal(attentionLabel("creating"), "Starting");
  assert.equal(attentionLabel("ended"), "Ended");
  assert.equal(attentionLabel("killed"), "Killed");
  assert.equal(attentionLabel("error"), "Error");
  assert.equal(attentionLabel("anything-else"), "Unknown");
});

test("attentionTone collapses statuses into the visual-weight axis", () => {
  assert.equal(attentionTone("waiting_for_input"), "needs-you");
  assert.equal(attentionTone("failed"), "failed");
  assert.equal(attentionTone("blocked"), "blocked");
  assert.equal(attentionTone("capped"), "blocked");
  assert.equal(attentionTone("done"), "done");
  assert.equal(attentionTone("working"), "working");
  assert.equal(attentionTone("running"), "working");
  assert.equal(attentionTone("creating"), "working");
  assert.equal(attentionTone("stale"), "idle");
  assert.equal(attentionTone("idle"), "idle");
  assert.equal(attentionTone("ended"), "neutral");
  assert.equal(attentionTone("error"), "failed");
  assert.equal(attentionTone("anything-else"), "neutral");
});

test("memoryStateLabel maps every memory state to a single word", () => {
  assert.equal(memoryStateLabel("live"), "Live");
  assert.equal(memoryStateLabel("resumable"), "Resumable");
  assert.equal(memoryStateLabel("remembered"), "Remembered");
  assert.equal(memoryStateLabel("unsupported"), "—");
});

test("workPhaseLabel and lifecyclePhaseLabel format session lifecycle fields", () => {
  assert.equal(workPhaseLabel("ideation"), "Ideation");
  assert.equal(workPhaseLabel("implementation"), "Implementation");
  assert.equal(workPhaseLabel("review"), "Review");
  assert.equal(workPhaseLabel("debugging"), "Debugging");
  assert.equal(workPhaseLabel("unknown"), "Unknown");
  assert.equal(workPhaseLabel(undefined), "Unknown");

  assert.equal(lifecyclePhaseLabel("creating"), "Creating");
  assert.equal(lifecyclePhaseLabel("active"), "Active");
  assert.equal(lifecyclePhaseLabel("ending"), "Ending");
  assert.equal(lifecyclePhaseLabel("ended"), "Ended");
  assert.equal(lifecyclePhaseLabel(undefined), "Unknown");
});

test("resumeActionLabel produces button-ready prose for every resume strategy", () => {
  assert.equal(resumeActionLabel("exact"), "Resume session");
  assert.equal(resumeActionLabel("latest_cwd"), "Resume latest in folder");
  assert.equal(resumeActionLabel("latest_repo"), "Resume latest in repo");
  assert.equal(resumeActionLabel("none"), "Resume unavailable");
});

test("sourceLabel handles the typed sources and falls back for unknowns", () => {
  assert.equal(sourceLabel("agent"), "Agent");
  assert.equal(sourceLabel("peon"), "Peon");
  assert.equal(sourceLabel("codex_hook"), "Codex hook");
  assert.equal(sourceLabel("process"), "Process");
  assert.equal(sourceLabel(undefined), "Unknown");
});

test("sourceWithConfidence renders the confidence as a percentage", () => {
  assert.equal(sourceWithConfidence("agent", 1), "Agent · 100% confidence");
  assert.equal(sourceWithConfidence("agent", 0.95), "Agent · 95% confidence");
  assert.equal(sourceWithConfidence("peon", 0.512), "Peon · 51% confidence");
  assert.equal(sourceWithConfidence("agent", undefined), "Agent");
  assert.equal(sourceWithConfidence(undefined, undefined), "Unknown");
});

test("relativeTime buckets recent timestamps into human-readable spans", () => {
  const now = new Date("2026-06-19T12:00:00Z");
  assert.equal(relativeTime("2026-06-19T11:59:59Z", now), "just now");
  assert.equal(relativeTime("2026-06-19T11:59:51Z", now), "just now");
  assert.equal(relativeTime("2026-06-19T11:59:30Z", now), "<1m ago");
  assert.equal(relativeTime("2026-06-19T11:55:00Z", now), "5m ago");
  assert.equal(relativeTime("2026-06-19T10:00:00Z", now), "2h ago");
  assert.equal(relativeTime("2026-06-17T12:00:00Z", now), "2d ago");
  assert.equal(relativeTime(undefined, now), "");
  assert.equal(relativeTime("not-a-date", now), "");
});

test("Antigravity quota redraws keep the detection time until the cap clears", () => {
  const session = baseSession({
    harnessId: "antigravity", lifecycle: "alive", atUsageLimit: true, attention: "capped",
    usageLimitLatchedAt: "2026-06-19T12:00:00Z",
    lastOutputAt: "2026-06-19T12:59:55Z",
    lastActivityAt: "2026-06-19T12:59:59Z",
  });
  assert.equal(lastActivityTimestamp(session), session.usageLimitLatchedAt);
  assert.equal(lastActivityTimestamp({ ...session, atUsageLimit: false }), session.lastActivityAt);
  assert.equal(lastActivityTimestamp({ ...session, usageLimitLatchedAt: "bad" }), session.lastActivityAt);
  assert.equal(lastActivityTimestamp({ ...session, harnessId: "codex" }), session.lastActivityAt);
});

test("selecting a live terminal and repainting it does not reset its age", () => {
  const now = new Date("2026-06-19T13:00:00Z");
  for (const attention of ["working", "idle", "needs_you", "blocked", "failed", "capped"] as const) {
    const session = baseSession({ lifecycle: "alive", attention, lastActivityAt: "2026-06-19T12:00:00Z" });
    const repaint = { ...session, lastOutputAt: now.toISOString(), peonLastInference: now.toISOString() };
    assert.equal(lastActivity(repaint, now), "1h ago", attention);
    assert.equal(lastActivity({ ...repaint, lastActivityAt: now.toISOString() }, now), "just now");
    assert.equal(lastActivityTimestamp({ ...repaint, lastActivityAt: "invalid" }), repaint.lastOutputAt);
  }
});

test("lastActivity uses the newest valid output or meaningful-activity timestamp", () => {
  const now = new Date("2026-06-19T13:00:00Z");
  // peonLastInference advances on every Peon tick even without real session
  // activity, so it must not drive the displayed "last updated" time.
  const session = baseSession({
    peonLastInference: "2026-06-19T12:59:55Z",
    lastActivityAt: "2026-06-19T12:00:00Z",
    lastOutputAt: "2026-06-19T12:59:55Z",
  });
  assert.equal(lastActivity(session, now), "just now");
  assert.equal(lastActivityTimestamp(session), "2026-06-19T12:59:55Z");

  const laterActivity = { ...session, lastActivityAt: "2026-06-19T13:00:00Z" };
  assert.equal(lastActivityTimestamp(laterActivity), "2026-06-19T13:00:00Z");
});

test("lastActivity falls back to created_at when lastActivityAt is missing", () => {
  const now = new Date("2026-06-19T12:00:05Z");
  const session = baseSession({ created_at: "2026-06-19T12:00:00Z" });
  assert.equal(lastActivity(session, now), "just now");
  assert.equal(lastActivityTimestamp(session), "2026-06-19T12:00:00Z");
});

test("lastActivity ignores invalid fallback timestamps", () => {
  const session = baseSession({
    created_at: "2026-06-19T12:00:00Z",
    peonLastInference: "not-a-date",
  });
  assert.equal(lastActivityTimestamp(session), "2026-06-19T12:00:00Z");
});

test("nextRelativeTimeRefreshMs wakes only when relativeTime()'s bucket edge is reached", () => {
  const now = new Date("2026-06-19T12:00:00Z");

  // 4s elapsed ("just now"): wakes at the 9.5s edge into "<1m ago"
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T11:59:56Z", now), 5_500);
  // 30s elapsed ("<1m ago"): wakes at the 59.5s edge into "Xm ago"
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T11:59:30Z", now), 29_500);
  // 5m elapsed ("5m ago"): wakes when rounding would tip to "6m ago"
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T11:55:00Z", now), 29_500);
  // 2h elapsed ("2h ago"): wakes when rounding would tip to "3h ago"
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T10:00:00Z", now), 1_799_500);
  // 2d elapsed ("2d ago"): wakes when rounding would tip to "3d ago"
  assert.equal(nextRelativeTimeRefreshMs("2026-06-17T12:00:00Z", now), 43_199_500);
});

test("nextRelativeTimeRefreshMs refreshes at rounded-second display boundaries", () => {
  const now = new Date("2026-06-19T12:00:00Z");

  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T11:54:30.501Z", now), 1);
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T09:30:00.501Z", now), 1);
  assert.equal(nextRelativeTimeRefreshMs("2026-06-17T00:00:00.501Z", now), 1);
  assert.equal(nextRelativeTimeRefreshMs("2026-06-19T11:00:00.501Z", now), 1);
  assert.equal(nextRelativeTimeRefreshMs("2026-06-18T12:00:00.501Z", now), 1);
});

test("nextRelativeTimeRefreshMs ignores missing or invalid timestamps", () => {
  const now = new Date("2026-06-19T12:00:00Z");
  assert.equal(nextRelativeTimeRefreshMs(undefined, now), null);
  assert.equal(nextRelativeTimeRefreshMs("not-a-date", now), null);
});

test("nextRelativeTimeDeadlineMs keeps the existing deadline across unrelated rerenders", () => {
  const nowMs = new Date("2026-06-19T12:00:00Z").getTime();

  // A 2s polling rerender should keep the timer that is already due at 9.5s.
  assert.equal(nextRelativeTimeDeadlineMs(nowMs + 9_500, 7_500, nowMs + 2_000), nowMs + 9_500);

  // A genuinely sooner deadline still preempts the existing timer.
  assert.equal(nextRelativeTimeDeadlineMs(nowMs + 9_500, 500, nowMs + 2_000), nowMs + 2_500);

  // Missing state still behaves like a fresh schedule.
  assert.equal(nextRelativeTimeDeadlineMs(null, 9_500, nowMs), nowMs + 9_500);
  assert.equal(nextRelativeTimeDeadlineMs(nowMs + 9_500, null, nowMs), null);
});

test("situationHeadline falls back through question, blocker, summary, next action", () => {
  assert.equal(situationHeadline(baseSession({ detectedQuestion: "Q?" })), "Q?");
  assert.equal(situationHeadline(baseSession({ blockerDescription: "B" })), "B");
  assert.equal(situationHeadline(baseSession({ summary: "S" })), "S");
  assert.equal(situationHeadline(baseSession({ nextAction: "N" })), "N");
  assert.equal(situationHeadline(baseSession({})), "No additional detail recorded.");
  assert.equal(
    situationHeadline(baseSession({ detectedQuestion: "Q?", blockerDescription: "B" })),
    "Q?",
  );
});

test("situationTail quotes the peon's detected options or the raw failure text, never the headline fields", () => {
  assert.equal(
    situationTail(baseSession({ suggestedOptions: ["lazy migrate", "one-shot migrate"] }), "needs-you"),
    "lazy migrate  ·  one-shot migrate",
  );
  assert.equal(situationTail(baseSession({ failedTest: "test::foo" }), "failed"), "test::foo");
  assert.equal(situationTail(baseSession({ failedCommand: "cargo test" }), "failed"), "cargo test");
  assert.equal(
    situationTail(baseSession({ failedTest: "test::foo", failedCommand: "cargo test" }), "failed"),
    "test::foo",
  );
  assert.equal(situationTail(baseSession({ summary: "S" }), "idle"), undefined);
});

test("situationTail ignores stale suggestedOptions once a session has moved past needs-you (backend keeps the field sticky across peon updates)", () => {
  const staleSession = baseSession({
    suggestedOptions: ["lazy migrate", "one-shot migrate"],
    failedTest: "test::foo",
  });
  assert.equal(situationTail(staleSession, "failed"), "test::foo");
  assert.equal(situationTail(staleSession, "blocked"), undefined);
  assert.equal(situationTail(staleSession, "done"), undefined);
});

test("resumeChoices maps backend resumeOptions into chooser rows", () => {
  const session = baseSession({
    memoryState: "resumable",
    resumeStrategy: "latest_cwd",
    cwd: "/home/user/orkworks/specs",
    resumeOptions: [
      { strategy: "latest_cwd", label: "Resume latest in folder", available: true, preferred: true },
      { strategy: "exact", label: "Resume this exact session", available: false, preferred: false, reason: "not available — process ended" },
    ],
  });
  const choices = resumeChoices(session);
  assert.equal(choices.length, 2);
  assert.deepEqual(choices[0], { strategy: "latest_cwd", label: "Resume latest in folder", sub: "Newest session in specs", recommended: true, unavailable: false });
  assert.deepEqual(choices[1], { strategy: "exact", label: "Resume this exact session", sub: "not available — process ended", recommended: false, unavailable: true });
});

test("resumeChoices synthesizes a single row when the backend sends no resumeOptions", () => {
  const session = baseSession({ memoryState: "resumable", resumeStrategy: "exact" });
  const choices = resumeChoices(session);
  assert.deepEqual(choices, [{ strategy: "exact", label: "Resume session", sub: "Reattach to this exact session", recommended: true, unavailable: false }]);
});

test("resumeChoices is empty when there is no resume strategy at all", () => {
  assert.deepEqual(resumeChoices(baseSession({ memoryState: "unsupported", resumeStrategy: "none" })), []);
});

test("detailActionZone prefers the resume chooser for non-live sessions", () => {
  const session = baseSession({
    memoryState: "remembered",
    resumeStrategy: "latest_repo",
  });
  const zone = detailActionZone(session, "idle");
  assert.equal(zone.kind, "resume");
  if (zone.kind === "resume") {
    assert.equal(zone.note, VOCAB.resumeNoteRemembered);
    assert.equal(zone.options.length, 1);
  }
});

test("detailActionZone shows a cue for a live needs-you session and no placeholder when done", () => {
  assert.deepEqual(detailActionZone(baseSession(), "needs-you"), { kind: "cue", text: VOCAB.cueReplyInTerminal });
  assert.deepEqual(detailActionZone(baseSession({ attentionReason: "approval" }), "needs-you"), { kind: "cue", text: VOCAB.cueApproveInTerminal });
  assert.deepEqual(detailActionZone(baseSession({ attentionReason: "question" }), "needs-you"), { kind: "cue", text: VOCAB.cueAnswerInTerminal });
  assert.deepEqual(detailActionZone(baseSession(), "done"), { kind: "none" });
  assert.deepEqual(detailActionZone(baseSession(), "working"), { kind: "none" });
  assert.deepEqual(detailActionZone(baseSession(), "neutral"), { kind: "none" });
});

test("live attention reason helpers distinguish approval and question only for live waiting sessions", () => {
  assert.equal(liveAttentionReason(baseSession({ attentionReason: "approval" }), "needs_you"), "approval");
  assert.equal(liveAttentionReason(baseSession({ attentionReason: "question" }), "waiting_for_input"), "question");
  assert.equal(liveAttentionReason(baseSession({ attentionReason: "approval" }), "working"), undefined);
  assert.equal(liveAttentionReason(baseSession({ lifecycle: "dead", status: "ended", attentionReason: "approval" }), "needs_you"), undefined);
  assert.equal(liveAttentionReason(baseSession({ sessionState: "archived", attentionReason: "question" }), "needs_you"), undefined);

  assert.equal(attentionRowLabel("needs_you", "approval"), "Needs approval");
  assert.equal(attentionRowLabel("needs_you", "question"), "Question");
  assert.equal(attentionRowLabel("needs_you"), "Needs you");
  assert.equal(attentionDetailLabel("needs_you", "approval"), "Needs you · Approval");
  assert.equal(attentionDetailLabel("needs_you", "question"), "Needs you · Question");
  assert.equal(attentionDetailLabel("needs_you"), "Needs you");
  assert.equal(attentionAccessibleLabel("needs_you", "approval"), "Needs you — approval");
  assert.equal(attentionAccessibleLabel("needs_you", "question"), "Needs you — question");
  assert.equal(attentionAccessibleLabel("needs_you"), "Needs you");
  assert.equal(attentionReasonTitle("approval"), "Needs you — awaiting approval");
  assert.equal(attentionReasonTitle("question"), "Needs you — awaiting answer");
  assert.equal(attentionReasonTitle(undefined), undefined);
});

test("detailActionZone omits the resume chooser when resumable but nothing to offer", () => {
  const session = baseSession({ memoryState: "resumable", resumeStrategy: "none" });
  assert.deepEqual(detailActionZone(session, "idle"), { kind: "none" });
});

test("detailActionZone shows resume chooser for unsupported sessions when backend sends unavailable options", () => {
  const session = baseSession({
    memoryState: "unsupported",
    resumeStrategy: "none",
    resumeOptions: [
      { strategy: "exact", label: "Resume exact session", available: false, preferred: false, reason: "No harness session id was captured" },
    ],
  });
  const zone = detailActionZone(session, "idle");
  assert.equal(zone.kind, "resume");
  if (zone.kind === "resume") {
    assert.equal(zone.options.length, 1);
    assert.equal(zone.options[0].unavailable, true);
  }
});
