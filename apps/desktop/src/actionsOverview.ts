import { adviceIsSupported, isUnverifiedAdvice } from './advice.ts';
import { isHistoricalSession } from "./sessionRuntimeState.ts";
import type { AttentionReason, SessionInfo, WorkflowRecommendation } from "./api.ts";
import { liveAttentionReason } from "./labels.ts";
import { sessionAttentionStatus } from "./sessionSort.ts";
import { filterPanelRecommendations } from "./taskmaster.ts";

export type ActionsSourceStatus = "loading" | "ready" | "partial" | "unavailable";
export interface ActionRow {
  key: string;
  source: "session" | "recommendation";
  id: string;
  group: string;
  title: string;
  summary: string;
  attentionReason?: AttentionReason;
  revision: string;
  unavailable: boolean;
  unverifiedAdvice?: boolean;
}

const GROUPS: Record<string, string> = {
  needs_you: "Needs You", waiting_for_input: "Needs You", blocked: "Blocked", failed: "Failed",
  done: "Done", stale: "Stale", working: "Working", idle: "Idle", unknown: "Unknown",
};
const ATTENTION_GROUPS = ["Needs You", "Blocked", "Failed"] as const;
const ORDER = ["Needs You", "Blocked", "Failed", "Done", "Stale", "Working", "Idle", "Unknown"];

export function canonicalAttentionSessionIds(sessions: readonly SessionInfo[]): string[] {
  const seen = new Set<string>();
  const entries: Array<{ id: string; rank: number }> = [];
  for (const session of sessions) {
    if (isHistoricalSession(session) || seen.has(session.id)) continue;
    seen.add(session.id);
    const group = GROUPS[sessionAttentionStatus(session)];
    const rank = ATTENTION_GROUPS.indexOf(group as (typeof ATTENTION_GROUPS)[number]);
    if (rank === -1) continue;
    entries.push({ id: session.id, rank });
  }
  // Stable sort preserves existing session order within each canonical attention group.
  entries.sort((a, b) => a.rank - b.rank);
  return entries.map((entry) => entry.id);
}

export function selectNextAttentionSessionId(
  sessions: readonly SessionInfo[],
  activeSessionId: string | null | undefined,
): string | null {
  const ordered = canonicalAttentionSessionIds(sessions);
  if (ordered.length === 0) return null;
  const currentIndex = activeSessionId ? ordered.indexOf(activeSessionId) : -1;
  if (currentIndex === -1) return ordered[0];
  return ordered[(currentIndex + 1) % ordered.length];
}

function countValue(count: number, status: ActionsSourceStatus): string {
  return String(status === "ready" ? count : status === "partial" ? `${count} known (partial)` : status);
}

export function buildActionsOverview(
  sessions: readonly SessionInfo[], sessionsStatus: ActionsSourceStatus,
  recommendations: WorkflowRecommendation[], recommendationsStatus: ActionsSourceStatus,
) {
  const seen = new Set<string>();
  const sessionRows: ActionRow[] = [];
  for (const session of sessions) {
    // Remembered attention is historical; usage limits remain on session surfaces.
    if (isHistoricalSession(session) || seen.has(session.id)) continue;
    seen.add(session.id);
    const status = sessionAttentionStatus(session);
    const group = GROUPS[status];
    if (!group) continue;
    const attentionReason = liveAttentionReason(session, status);
    const summary = session.detectedQuestion || session.blockerDescription || session.summary || session.nextAction || "";
    sessionRows.push({
      key: `session:${session.id}`, source: "session", id: session.id, group, title: session.label, summary,
      ...(attentionReason ? { attentionReason } : {}),
      revision: JSON.stringify([session.lifecycle, session.attention, attentionReason ?? null, session.status, session.label, summary, session.lastActivityAt]),
      unavailable: sessionsStatus === "loading" || sessionsStatus === "unavailable",
    });
  }
  // Stable sorting preserves the existing session order within each attention group.
  sessionRows.sort((a, b) => ORDER.indexOf(a.group) - ORDER.indexOf(b.group));
  seen.clear();
  const recommendationRows: ActionRow[] = [];
  for (const recommendation of filterPanelRecommendations(recommendations, "all")) {
    if (seen.has(recommendation.id) || !adviceIsSupported(recommendation)) continue;
    seen.add(recommendation.id);
    recommendationRows.push({
      key: `recommendation:${recommendation.id}`, source: "recommendation", id: recommendation.id,
      group: "Recommendations", title: recommendation.title, summary: recommendation.summary,
      unverifiedAdvice: isUnverifiedAdvice(recommendation),
      revision: JSON.stringify([recommendation.updatedAt, recommendation.status, recommendation.title, recommendation.summary, recommendation.assessment?.improvementReference, recommendation.protocolVersion, recommendation.verificationStatus]),
      unavailable: recommendationsStatus === "loading" || recommendationsStatus === "unavailable",
    });
  }
  const attentionCount = sessionRows.filter(row => ["Needs You", "Blocked", "Failed"].includes(row.group)).length;
  const sessionCountValue = countValue(attentionCount, sessionsStatus);
  const recommendationCountValue = countValue(recommendationRows.length, recommendationsStatus);
  return {
    rows: [...sessionRows, ...recommendationRows],
    sessionsStatus,
    recommendationsStatus,
    sessionCount: sessionsStatus === "ready" ? attentionCount : null,
    recommendationCount: recommendationsStatus === "ready" ? recommendationRows.length : null,
    sessionCountValue,
    recommendationCountValue,
    sessionCountLabel: `Session attention: ${sessionCountValue}`,
    recommendationCountLabel: `Recommendations: ${recommendationCountValue}`,
  };
}
export type ActionsOverviewModel = ReturnType<typeof buildActionsOverview>;
