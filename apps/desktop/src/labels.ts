import type { AttentionReason, MemoryState, ResumeOption, ResumeStrategy, SessionInfo } from "./api";
import { isHistoricalSession } from "./sessionRuntimeState.ts";

const SECOND_MS = 1000;
const MINUTE_MS = 60 * SECOND_MS;
const HOUR_MS = 60 * MINUTE_MS;
export const DAY_MS = 24 * HOUR_MS;

/** Clamp a scheduled wake-up to always be in the future (min 1ms). Shared by both refresh schedulers. */
export function delayUntil(targetMs: number, nowMs: number): number {
  return Math.max(1, targetMs - nowMs);
}

/** Smaller of two nullable scheduled delays, treating null as "no constraint". Shared by both refresh schedulers. */
export function minDelay(current: number | null, candidate: number | null): number | null {
  if (candidate === null) return current;
  if (current === null) return candidate;
  return Math.min(current, candidate);
}

/** Canonical vocabulary. One word per concept. */
export const VOCAB = {
  workspace: "Workspace",
  openWorkspace: "Open workspace…",
  switchWorkspace: "Switch workspace",
  workspaceHistoryPinnedSection: "Pinned",
  workspaceHistoryRecentSection: "Recent",
  workspaceHistoryEmpty: "No remembered workspaces yet.",
  workspaceHistoryOpenOtherFolder: "Open other folder…",
  workspaceHistoryRetry: "Retry history",
  workspaceHistoryRetrying: "Retrying history…",
  workspaceHistoryCurrent: "Current",
  pinWorkspace: "Pin workspace",
  unpinWorkspace: "Unpin workspace",
  removeWorkspace: "Remove from history",
  session: "Session",
  terminal: "Terminal",
  newSession: "New session",
  resumeChooserTitle: "Ways to resume",
  resumeBestTag: "Best",
  resumeNoteRemembered: "Not live · OrkWorks kept the memory, not the process.",
  cueReplyInTerminal: "Reply in the terminal to continue.",
  cueApproveInTerminal: "Approve or reject in the terminal to continue.",
  cueAnswerInTerminal: "Answer in the terminal to continue.",
  reviewDiffAction: "Review diff",
  diffReviewComingSoon: "Diff review isn't wired up yet — tracked as a follow-up.",
} as const;

/** Plain-language attention label. Pairs with attentionTone() for visual weight. */
export function attentionLabel(status: string): string {
  switch (status) {
    case "needs_you":         return "Needs you";
    case "waiting_for_input": return "Needs you";
    case "checking_capacity": return "Checking capacity";
    case "capped":            return "Capped";
    case "blocked":           return "Blocked";
    case "failed":            return "Failed";
    case "done":              return "Done";
    case "stale":             return "Idle";
    case "idle":              return "Idle";
    case "working":           return "Working";
    case "running":           return "Running";
    case "creating":          return "Starting";
    case "ended":             return "Ended";
    case "killed":            return "Killed";
    case "error":             return "Error";
    case "neutral":           return "";
    default:                  return "Unknown";
  }
}

/**
 * Returns the verified live wait reason only for a live session currently in
 * `needs_you` (`waiting_for_input`). Historical/non-waiting rows stay generic.
 */
export function liveAttentionReason(
  session: Pick<SessionInfo, "lifecycle" | "status" | "sessionState" | "attentionReason">,
  status: string,
): AttentionReason | undefined {
  if (isHistoricalSession(session)) return undefined;
  if (status !== "needs_you" && status !== "waiting_for_input") return undefined;
  if (session.attentionReason === "approval" || session.attentionReason === "question") {
    return session.attentionReason;
  }
  return undefined;
}

/** Compact attention wording for list rows and Actions overview items. */
export function attentionRowLabel(status: string, reason?: AttentionReason): string {
  if (status === "needs_you" || status === "waiting_for_input") {
    if (reason === "approval") return "Needs approval";
    if (reason === "question") return "Question";
  }
  return attentionLabel(status);
}

/** Full attention wording for Details badges and Actions inspection headers. */
export function attentionDetailLabel(status: string, reason?: AttentionReason): string {
  if (status === "needs_you" || status === "waiting_for_input") {
    if (reason === "approval") return "Needs you · Approval";
    if (reason === "question") return "Needs you · Question";
  }
  return attentionLabel(status);
}

/** Accessible screen-reader label pairing the wait state with any verified reason. */
export function attentionAccessibleLabel(status: string, reason?: AttentionReason): string {
  if (status === "needs_you" || status === "waiting_for_input") {
    if (reason === "approval") return "Needs you — approval";
    if (reason === "question") return "Needs you — question";
  }
  return attentionLabel(status);
}

/** Optional tooltip clarifying why a live session needs attention. */
export function attentionReasonTitle(reason?: AttentionReason): string | undefined {
  if (reason === "approval") return "Needs you — awaiting approval";
  if (reason === "question") return "Needs you — awaiting answer";
  return undefined;
}

export type AttentionTone =
  | "needs-you"
  | "blocked"
  | "failed"
  | "done"
  | "working"
  | "idle"
  | "unknown"
  | "neutral";

/**
 * Tones that interrupt: only these spell the attention word out on the
 * session row. For working/done/idle the indicator glyph already says it —
 * repeating the word was clutter.
 */
export function isLoudTone(tone: AttentionTone): boolean {
  return tone === "needs-you" || tone === "failed" || tone === "blocked";
}

export function attentionTone(status: string): AttentionTone {
  switch (status) {
    case "needs_you":
    case "waiting_for_input":
      return "needs-you";
    case "failed":
    case "error":
      return "failed";
    case "checking_capacity":
    case "capped":
    case "blocked":
      return "blocked";
    case "done":
      return "done";
    case "working":
    case "running":
    case "creating":
      return "working";
    case "unknown":
      return "unknown";
    case "stale":
    case "idle":
      return "idle";
    default:
      return "neutral";
  }
}

export function memoryStateLabel(s: MemoryState): string {
  switch (s) {
    case "live":        return "Live";
    case "resumable":   return "Resumable";
    case "remembered":  return "Remembered";
    case "unsupported": return "—";
  }
}

export function workPhaseLabel(phase: SessionInfo["workPhase"]): string {
  switch (phase) {
    case "ideation":       return "Ideation";
    case "implementation": return "Implementation";
    case "review":         return "Review";
    case "debugging":      return "Debugging";
    case "unknown":
    case undefined:
      return "Unknown";
  }
}

export function lifecyclePhaseLabel(phase: SessionInfo["lifecyclePhase"]): string {
  switch (phase) {
    case "creating": return "Creating";
    case "active":   return "Active";
    case "ending":   return "Ending";
    case "ended":    return "Ended";
    case undefined:  return "Unknown";
  }
}

export function resumeActionLabel(strategy: ResumeStrategy): string {
  switch (strategy) {
    case "exact":       return "Resume session";
    case "latest_cwd":  return "Resume latest in folder";
    case "latest_repo": return "Resume latest in repo";
    case "none":        return "Resume unavailable";
  }
}

export function sourceLabel(source: string | undefined): string {
  if (source === "agent") return "Agent";
  if (source === "peon")  return "Peon";
  if (source === "codex_hook") return "Codex hook";
  if (!source)            return "Unknown";
  return source.charAt(0).toUpperCase() + source.slice(1);
}

/** "Agent · 95% confidence" or "Agent" when confidence is unknown. */
export function sourceWithConfidence(
  source: string | undefined,
  confidence: number | undefined,
): string {
  if (confidence === undefined) return sourceLabel(source);
  const c = Math.round(confidence * 100);
  return `${sourceLabel(source)} · ${c}% confidence`;
}

/** Relative-time formatting for "last activity". Local-only; no library. */
export function relativeTime(iso: string | undefined, now: Date = new Date()): string {
  if (!iso) return "";
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return "";
  const diffSec = Math.max(0, Math.round((now.getTime() - t) / 1000));
  if (diffSec < 10)    return "just now";
  if (diffSec < 60)    return "<1m ago";
  if (diffSec < 3600)  return `${Math.round(diffSec / 60)}m ago`;
  if (diffSec < 86400) return `${Math.round(diffSec / 3600)}h ago`;
  return `${Math.round(diffSec / 86400)}d ago`;
}

/** Next moment relativeTime()'s output for this timestamp can change, matching its bucket edges. */
export function nextRelativeTimeRefreshMs(
  iso: string | undefined,
  now: Date = new Date(),
): number | null {
  if (!iso) return null;
  const t = new Date(iso).getTime();
  if (Number.isNaN(t)) return null;

  const nowMs = now.getTime();
  const elapsedSeconds = Math.max(0, Math.round((nowMs - t) / SECOND_MS));

  let nextDisplaySecond: number;
  if (elapsedSeconds < 10) {
    nextDisplaySecond = 10;
  } else if (elapsedSeconds < 60) {
    nextDisplaySecond = 60;
  } else if (elapsedSeconds < 3600) {
    nextDisplaySecond = Math.min(Math.round(elapsedSeconds / 60) * 60 + 30, 3600);
  } else if (elapsedSeconds < 86400) {
    nextDisplaySecond = Math.min(Math.round(elapsedSeconds / 3600) * 3600 + 1800, 86400);
  } else {
    nextDisplaySecond = Math.round(elapsedSeconds / 86400) * 86400 + 43200;
  }

  return delayUntil(t + (nextDisplaySecond - 0.5) * SECOND_MS, nowMs);
}

/**
 * Keeps the earlier relative-time deadline across rerenders so unrelated
 * session polls do not reset "just now" back to zero.
 */
export function nextRelativeTimeDeadlineMs(
  currentDeadlineMs: number | null,
  nextDelayMs: number | null,
  nowMs: number,
): number | null {
  if (nextDelayMs === null) return null;
  const nextDeadlineMs = nowMs + nextDelayMs;
  if (currentDeadlineMs !== null && currentDeadlineMs <= nextDeadlineMs) return currentDeadlineMs;
  return nextDeadlineMs;
}

export function lastActivity(s: SessionInfo, now: Date = new Date()): string {
  return relativeTime(lastActivityTimestamp(s), now);
}

export function lastActivityTimestamp(s: SessionInfo): string | undefined {
  // Antigravity repaints its quota warning on focus. Keep the row at the
  // rejection until a fresh recheck changes or clears the session's cap.
  if (s.harnessId === "antigravity" && s.lifecycle === "alive" && s.atUsageLimit
      && !s.usageLimitInherited && s.usageLimitLatchedAt
      && Number.isFinite(Date.parse(s.usageLimitLatchedAt))) {
    return s.usageLimitLatchedAt;
  }
  // Focusing a live terminal can repaint it in any attention state. Raw PTY
  // output and Peon polls alone do not establish that the agent did work.
  if (s.lifecycle === "alive" && s.lastActivityAt && Number.isFinite(Date.parse(s.lastActivityAt))) {
    return s.lastActivityAt;
  }
  const candidates = [s.lastOutputAt, s.lastActivityAt]
    .map((timestamp) => ({ timestamp, milliseconds: timestamp ? Date.parse(timestamp) : Number.NaN }))
    .filter((candidate) => !Number.isNaN(candidate.milliseconds));
  if (candidates.length > 0) {
    return candidates.reduce((latest, candidate) =>
      candidate.milliseconds > latest.milliseconds ? candidate : latest,
    ).timestamp;
  }
  return [s.peonLastInference, s.created_at].find(
    (timestamp) => timestamp && !Number.isNaN(Date.parse(timestamp)),
  );
}

/** Distilled "what's going on" sentence for the Detail panel's situation hero. */
export function situationHeadline(session: SessionInfo): string {
  return (
    session.detectedQuestion ||
    session.blockerDescription ||
    session.summary ||
    session.nextAction ||
    "No additional detail recorded."
  );
}

/**
 * Raw terminal-excerpt quote for the situation hero — the peon's detected options for a live
 * question, or the raw failing command/test. Gated on tone, not just field presence: the backend
 * keeps suggestedOptions/failedTest/failedCommand sticky across peon updates (each merges via
 * `.or(previous)`), so a session that answered its question and later failed would otherwise still
 * show the stale prompt options instead of the fresh failure.
 */
export function situationTail(session: SessionInfo, tone: AttentionTone): string | undefined {
  if (tone === "failed") return session.failedTest || session.failedCommand;
  if (tone === "needs-you" && session.suggestedOptions?.length) return session.suggestedOptions.join("  ·  ");
  return undefined;
}

export interface PeonTimeoutNotice {
  providerLabel: string;
  model: string | null;
  message: string;
}

function providerLabel(providerId: string): string {
  switch (providerId) {
    case "ollama": return "Ollama";
    case "opencode": return "OpenCode";
    case "claude-code": return "Claude Code";
    case "codex": return "Codex";
    case "copilot": return "GitHub Copilot CLI";
    case "aider": return "Aider";
    default: return providerId;
  }
}

/** A user-facing recovery cue for the latest Peon provider timeout. */
export function peonTimeoutNotice(session: SessionInfo): PeonTimeoutNotice | null {
  const diagnostics = session.peonDiagnostics;
  const errorSummary = diagnostics?.errorSummary?.toLowerCase() ?? "";
  if (diagnostics?.schedulerState !== "failed" || !/\b(?:timed out|timeout)\b/.test(errorSummary)) {
    return null;
  }

  const label = providerLabel(diagnostics.providerId ?? "configured provider");
  const model = diagnostics.providerModel;
  const target = model ? `${label} / ${model}` : label;
  return {
    providerLabel: label,
    model,
    message: `Peon couldn't analyze this session because ${target} timed out. Check the provider or choose another model in Settings.`,
  };
}

export interface PeonPrivacyBlockedNotice {
  reason: string;
  providerLabel: string;
  model: string | null;
  title: string;
  message: string;
  actionLabel: string;
}

/** A non-error user-facing notice when Peon model dispatch is paused by privacy authority. */
export function peonPrivacyBlockedNotice(session: SessionInfo): PeonPrivacyBlockedNotice | null {
  if (isHistoricalSession(session)) {
    return null;
  }
  const diagnostics = session.peonDiagnostics;
  if (diagnostics?.schedulerState !== "blocked") {
    return null;
  }

  const rawProviderId = diagnostics.providerId?.trim();
  const label = rawProviderId
    ? providerLabel(rawProviderId)
    : "the configured model provider";
  const model = diagnostics.providerModel?.trim() || null;
  const target = model ? `${label} / ${model}` : label;
  const reason = diagnostics.reason?.trim() || "blocked";

  switch (reason) {
    case "privacy_awaiting_acknowledgement":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon model analysis paused",
        message: `Peon didn't send terminal output to ${target} because provider authorization hasn't been reviewed and approved for this workspace. Deterministic session tracking continues.`,
        actionLabel: "Review authorization",
      };
    case "privacy_changed_route_or_scope":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon authorization needs review",
        message: `Peon paused sending terminal output to ${target} because the model, endpoint, or workspace scope changed since approval. Deterministic session tracking continues.`,
        actionLabel: "Review authorization",
      };
    case "privacy_revoked":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon model analysis paused",
        message: `Peon isn't sending terminal output to ${target} because provider authorization was revoked. Deterministic session tracking continues.`,
        actionLabel: "Review authorization",
      };
    case "privacy_recovery_unavailable":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Provider authorization needs recovery",
        message: `Peon paused sending terminal output to ${target} because the local provider authorization store needs recovery before sending data. Deterministic session tracking continues.`,
        actionLabel: "Open provider settings",
      };
    case "privacy_proxy_unqualified":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon blocked by proxy configuration",
        message: `Peon paused sending terminal output to ${target} because a proxy environment variable prevents direct endpoint verification. Deterministic session tracking continues.`,
        actionLabel: "Open provider settings",
      };
    case "privacy_authority_unavailable":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Provider authorization unavailable",
        message: `Peon paused sending terminal output to ${target} because local provider authorization couldn't be verified. Deterministic session tracking continues.`,
        actionLabel: "Open provider settings",
      };
    case "privacy_discarded_after_send":
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon result discarded",
        message: `Peon discarded a reply from ${target} because provider authorization or route changed after the request was sent. Deterministic session tracking continues.`,
        actionLabel: "Review authorization",
      };
    default:
      return {
        reason,
        providerLabel: label,
        model,
        title: "Peon model analysis paused",
        message: `Peon paused sending terminal output to ${target} until provider authorization is confirmed. Deterministic session tracking continues.`,
        actionLabel: "Open provider settings",
      };
  }
}

export interface BrainPrivacyBlockedNotice {
  reason: string;
  scope: "manual" | "background" | "run_discarded";
  title: string;
  message: string;
  actionLabel: string;
}

/** A non-error user-facing notice when Taskmaster Brain analysis is paused or discarded by privacy authority. */
export function brainPrivacyBlockedNotice(
  status: {
    configured: boolean;
    provider: string | null;
    model: string | null;
    backgroundEnabled: boolean;
    unavailableReason: string | null;
    privacyBlockedReason?: string | null;
    backgroundPrivacyBlockedReason?: string | null;
    run: { state: string; blockedReason?: string | null } | null;
  } | null,
): BrainPrivacyBlockedNotice | null {
  if (!status || !status.configured || status.unavailableReason) {
    return null;
  }
  const rawProviderId = status.provider?.trim();
  const label = rawProviderId ? providerLabel(rawProviderId) : "the configured coding tool";
  const model = status.model?.trim() || null;
  const target = model ? `${label} / ${model}` : label;

  const discardedReason = status.run?.state === "blocked" && status.run.blockedReason === "privacy_discarded_after_send"
    ? status.run.blockedReason
    : null;
  if (discardedReason) {
    return {
      reason: discardedReason,
      scope: "run_discarded",
      title: "Brain analysis result discarded",
      message: `Taskmaster discarded a Brain analysis result from ${target} because provider authorization, configuration, or workspace changed while analysis was running.`,
      actionLabel: "Review authorization",
    };
  }

  const manualReason = status.privacyBlockedReason?.trim() || null;
  if (manualReason) {
    switch (manualReason) {
      case "privacy_awaiting_acknowledgement":
        return {
          reason: manualReason,
          scope: "manual",
          title: "Brain analysis awaiting authorization",
          message: `Taskmaster didn't run ${target} because explicit analysis authorization hasn't been reviewed and approved for this workspace.`,
          actionLabel: "Review authorization",
        };
      case "privacy_changed_route_or_scope":
        return {
          reason: manualReason,
          scope: "manual",
          title: "Brain analysis authorization needs review",
          message: `Taskmaster paused ${target} because the provider, model, reasoning effort, CLI executable, or workspace changed since approval.`,
          actionLabel: "Review authorization",
        };
      case "privacy_revoked":
        return {
          reason: manualReason,
          scope: "manual",
          title: "Brain analysis paused",
          message: `Taskmaster isn't running ${target} because provider authorization was revoked for this workspace.`,
          actionLabel: "Review authorization",
        };
      case "privacy_recovery_unavailable":
        return {
          reason: manualReason,
          scope: "manual",
          title: "Provider authorization needs recovery",
          message: `Taskmaster paused ${target} because the local provider authorization store needs recovery before running analysis.`,
          actionLabel: "Open provider settings",
        };
      case "privacy_authority_unavailable":
        return {
          reason: manualReason,
          scope: "manual",
          title: "Provider authorization unavailable",
          message: `Taskmaster paused ${target} because local provider authorization couldn't be verified.`,
          actionLabel: "Open provider settings",
        };
      default:
        return {
          reason: manualReason,
          scope: "manual",
          title: "Brain analysis paused",
          message: `Taskmaster paused ${target} until provider authorization is confirmed.`,
          actionLabel: "Review authorization",
        };
    }
  }

  const bgReason = status.backgroundEnabled
    ? status.backgroundPrivacyBlockedReason?.trim() || null
    : null;
  if (bgReason) {
    switch (bgReason) {
      case "privacy_awaiting_acknowledgement":
        return {
          reason: bgReason,
          scope: "background",
          title: "Automatic Brain analysis awaiting authorization",
          message: `Manual analysis is authorized, but automatic background Brain analysis with ${target} is paused until automatic analysis authorization is reviewed and approved for this workspace.`,
          actionLabel: "Review authorization",
        };
      case "privacy_changed_route_or_scope":
        return {
          reason: bgReason,
          scope: "background",
          title: "Automatic Brain analysis authorization needs review",
          message: `Manual analysis is authorized, but automatic background Brain analysis with ${target} is paused because the route, CLI executable, or background settings changed since approval.`,
          actionLabel: "Review authorization",
        };
      case "privacy_revoked":
        return {
          reason: bgReason,
          scope: "background",
          title: "Automatic Brain analysis paused",
          message: `Manual analysis is authorized, but automatic background Brain analysis with ${target} is paused because automatic analysis authorization was revoked.`,
          actionLabel: "Review authorization",
        };
      case "privacy_recovery_unavailable":
        return {
          reason: bgReason,
          scope: "background",
          title: "Provider authorization needs recovery",
          message: `Automatic background Brain analysis with ${target} is paused because the local provider authorization store needs recovery.`,
          actionLabel: "Open provider settings",
        };
      case "privacy_authority_unavailable":
        return {
          reason: bgReason,
          scope: "background",
          title: "Provider authorization unavailable",
          message: `Automatic background Brain analysis with ${target} is paused because local provider authorization couldn't be verified.`,
          actionLabel: "Open provider settings",
        };
      default:
        return {
          reason: bgReason,
          scope: "background",
          title: "Automatic Brain analysis paused",
          message: `Automatic background Brain analysis with ${target} is paused until automatic analysis authorization is confirmed.`,
          actionLabel: "Review authorization",
        };
    }
  }

  return null;
}

export interface ResumeChoice {
  strategy: ResumeStrategy;
  label: string;
  sub: string;
  recommended?: boolean;
  unavailable?: boolean;
}

/** Plain-language sub-text for an available resume strategy. */
function resumeStrategySub(strategy: ResumeStrategy, session: SessionInfo): string {
  const folder = session.cwd.split("/").pop() || session.cwd;
  switch (strategy) {
    case "exact":       return "Reattach to this exact session";
    case "latest_cwd":  return `Newest session in ${folder}`;
    case "latest_repo": return "Newest session across the repo";
    case "none":        return "";
  }
}

/** Maps the backend's resumeOptions (or a synthesized fallback) into chooser rows. */
export function resumeChoices(session: SessionInfo): ResumeChoice[] {
  if (session.sessionState === "archived" || session.sessionState === null) return [];
  const options: ResumeOption[] = session.resumeOptions?.length
    ? session.resumeOptions
    : session.resumeStrategy !== "none"
      ? [{ strategy: session.resumeStrategy, label: resumeActionLabel(session.resumeStrategy), available: true, preferred: true }]
      : [];

  return options.map((o) => ({
    strategy: o.strategy,
    label: o.label,
    sub: o.available ? resumeStrategySub(o.strategy, session) : (o.reason ?? "Not available"),
    recommended: o.available && o.preferred,
    unavailable: !o.available,
  }));
}

/** The Detail panel's single "action zone" surface — at most one move per session. */
export type DetailActionZone =
  | { kind: "none" }
  | { kind: "cue"; text: string }
  | { kind: "plan" }
  | { kind: "resume"; options: ResumeChoice[]; note?: string };

export function detailActionZone(session: SessionInfo, tone: AttentionTone): DetailActionZone {
  if (session.attention === "needs_you" && session.hasOpenablePlan === true) return { kind: "plan" };
  if (session.memoryState === "resumable" || session.memoryState === "remembered" || session.memoryState === "unsupported") {
    const options = resumeChoices(session);
    if (options.length === 0) return { kind: "none" };
    return {
      kind: "resume",
      options,
      note: session.memoryState === "remembered" ? VOCAB.resumeNoteRemembered : undefined,
    };
  }
  if (tone === "needs-you") {
    const reason = liveAttentionReason(session, "needs_you");
    const text = reason === "approval"
      ? VOCAB.cueApproveInTerminal
      : reason === "question"
        ? VOCAB.cueAnswerInTerminal
        : VOCAB.cueReplyInTerminal;
    return { kind: "cue", text };
  }
  return { kind: "none" };
}
