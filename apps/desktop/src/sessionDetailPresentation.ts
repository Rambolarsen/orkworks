import type { SessionInfo } from "./api.ts";
import { gitLocationLabel } from "./gitLocationLabel.ts";
import { attentionDetailLabel, relativeTime } from "./labels.ts";
import type { liveAttentionReason } from "./labels.ts";

/** Names the timestamp that supplied the displayed activity time. */
export function activityLabel(
  session: Pick<SessionInfo, "lastOutputAt" | "lastActivityAt" | "peonLastInference" | "usageLimitLatchedAt">,
  activityAt: string | undefined,
): string {
  if (activityAt && activityAt === session.usageLimitLatchedAt) return "Quota detected";
  if (activityAt === session.lastOutputAt) return "Last output";
  if (activityAt === session.lastActivityAt) return "Last activity";
  if (activityAt === session.peonLastInference) return "Last Peon observation";
  return "Created";
}

/** The Git location the session recorded, if any; callers fall back to the launch directory. */
export function recordedGitPath(
  session: Pick<SessionInfo, "managedWorktree" | "worktreeBinding" | "repoRoot">,
): string | undefined {
  if (session.managedWorktree?.cleanupStatus === "removed") return session.managedWorktree.root;
  return session.worktreeBinding?.root || session.repoRoot || session.managedWorktree?.root;
}

/**
 * A failed Git lookup can retain its effective-directory source but omit the
 * resolved root. Never attribute the launch-directory fallback to that source.
 */
export function gitSourceLabel(
  session: Pick<SessionInfo, "worktreeBinding" | "repoRoot" | "gitContextSource" | "managedWorktree">,
  recordedPath: string | undefined,
): string {
  if (!recordedPath) return "Launch directory (Git location unavailable)";
  if (session.worktreeBinding) {
    return session.gitContextSource === "agent" ? gitLocationLabel("agent") : "Recorded worktree binding";
  }
  if (session.repoRoot) {
    return session.gitContextSource
      ? `Git root from ${gitLocationLabel(session.gitContextSource).toLowerCase()}`
      : "Repository location";
  }
  return "Recorded managed worktree";
}

type CappedSession = Pick<
  SessionInfo,
  "usageLimitLatchedAt" | "usageLimitInherited" | "usageLimitResetHint" | "capacityCheckPending"
>;

function cappedHeader(
  session: CappedSession,
  attention: string,
  waitReason: ReturnType<typeof liveAttentionReason>,
  now: Date,
): string {
  // The latch is sticky until the next input/recheck; once its timestamp is
  // old, the verbatim hint must not read as a present-tense fact (issue
  // #1082): the badge reports when the limit was detected instead.
  const cappedAge = attention === "capped" ? relativeTime(session.usageLimitLatchedAt, now) : "";
  return attention === "capped" && cappedAge
    ? `Capped · detected ${cappedAge}`
    : attentionDetailLabel(attention, waitReason);
}

/**
 * Badge text for the attention state. A harness-wide projected Capped state
 * must not read as this session's own evidence (issue #1083), and a resumed
 * session's usage-limit determination is unverified until fresh output
 * settles it (issue #1081).
 */
export function attentionBadgeText(
  session: CappedSession,
  attention: string,
  waitReason: ReturnType<typeof liveAttentionReason>,
  now: Date,
): string {
  const header = cappedHeader(session, attention, waitReason, now);
  const parts = [header];
  if (attention === "capped" && session.usageLimitResetHint) parts.push(session.usageLimitResetHint);
  if (attention === "capped" && session.usageLimitInherited === true) parts.push("inherited from another session");
  if (session.capacityCheckPending === true) parts.push("Checking capacity");
  return parts.join(" · ");
}

export function sessionStateLabel(state: SessionInfo["sessionState"]): string {
  if (state === "archived") return "Archived";
  if (state === "closed") return "Closed";
  if (state === "active") return "Active";
  return "Unavailable";
}

export function enrichmentNotice(state: "pending" | "ready" | "stale" | "unavailable"): string {
  if (state === "pending") return "Checking Git and documents…";
  if (state === "unavailable") return "Some Git or document information is unavailable";
  return "Git and document information may be out of date";
}

export function fileCountLabel(count: number): string {
  return `${count} ${count === 1 ? "file" : "files"}`;
}

type ProvenanceSession = Pick<
  SessionInfo,
  "attentionSource" | "attentionConfidence" | "metadataSource" | "metadataConfidence"
>;

/** A user-set Capped state carries no source tag: the user, not a detector, is the authority. */
export function attentionProvenance(session: ProvenanceSession, attention: string) {
  if (attention === "capped" && session.attentionSource === "user") {
    return { tag: undefined, confidence: undefined };
  }
  return {
    tag: session.attentionSource ?? session.metadataSource,
    confidence: session.attentionSource === undefined ? session.metadataConfidence : session.attentionConfidence,
  };
}

/** Tooltip and description for the Changes menu item. */
export function changesMenuText(hasGitContext: boolean, worktreeRemoved: boolean, branch: string | undefined) {
  if (worktreeRemoved) {
    return {
      title: `Managed worktree was removed on archive; Git branch ${branch ?? ""} is preserved in the repository.`,
      description: "Worktree removed on archive",
    };
  }
  return hasGitContext
    ? { title: "Inspect this worktree and committed branch changes", description: "Worktree and branch diff" }
    : { title: "No available Git context for this session", description: "Git context unavailable" };
}

export function gitDirtyState(
  session: Pick<SessionInfo, "dirty">,
  detailsCurrent: boolean,
): "unknown" | "dirty" | "clean" {
  if (!detailsCurrent || session.dirty == null) return "unknown";
  return session.dirty ? "dirty" : "clean";
}
