import type { WorkflowRecommendation } from "./api.ts";
import type { BrainAnalysisSnapshot, BrainAnalysisStatus } from "./brainAnalysisApi.ts";
import type { RecommendationOrigin } from "./taskmaster.ts";

export type PanelTab = "analysis" | "observations" | "history";

export const CANONICAL_CONCEPT_IDS = [
  "context-discovery",
  "progressive-disclosure",
  "instruction-scoping",
  "architecture-awareness",
  "domain-knowledge",
  "environment-reproducibility",
  "tool-accessibility",
  "task-decomposition",
  "verification",
  "observability",
  "change-safety",
  "feedback-loops",
  "durable-memory",
  "human-oversight",
] as const;

export const TERMINAL_STATUSES = new Set(["completed", "dismissed", "superseded", "expired"]);
export const ACTIVE_STATUSES = new Set(["proposed", "accepted", "executing"]);
const CANONICAL_CONCEPT_SET = new Set<string>(CANONICAL_CONCEPT_IDS);

export interface BreakdownLinkedRecommendation {
  id: string;
  title: string;
  status: "proposed" | "accepted" | "executing";
}

export function indexActiveRecommendationsByConcept(
  recommendations: readonly WorkflowRecommendation[],
): ReadonlyMap<string, BreakdownLinkedRecommendation[]> {
  const indexed = new Map<string, BreakdownLinkedRecommendation[]>();
  const seenPerConcept = new Map<string, Set<string>>();
  for (const recommendation of recommendations) {
    if (!ACTIVE_STATUSES.has(recommendation.status)) continue;
    const conceptIds = recommendation.brainAnalysis?.conceptIds;
    if (!conceptIds || conceptIds.length === 0) continue;
    const entry: BreakdownLinkedRecommendation = {
      id: recommendation.id,
      title: recommendation.title,
      status: recommendation.status as BreakdownLinkedRecommendation["status"],
    };
    for (const conceptId of conceptIds) {
      if (!CANONICAL_CONCEPT_SET.has(conceptId)) continue;
      let seen = seenPerConcept.get(conceptId);
      if (!seen) {
        seen = new Set<string>();
        seenPerConcept.set(conceptId, seen);
      }
      if (seen.has(recommendation.id)) continue;
      seen.add(recommendation.id);
      let list = indexed.get(conceptId);
      if (!list) {
        list = [];
        indexed.set(conceptId, list);
      }
      list.push(entry);
    }
  }
  return indexed;
}

export const ORIGIN_BADGE_LABELS: Record<RecommendationOrigin, string> = {
  analysis: "Analysis",
  observations: "Observations",
  cleanup: "Cleanup",
};

export function formatConceptLabel(conceptId: string): string {
  const words = conceptId.split("-").filter(Boolean);
  if (words.length === 0) return conceptId;
  return words
    .map((word, index) => (index === 0 ? word[0].toUpperCase() + word.slice(1) : word.toLowerCase()))
    .join(" ");
}

export function formatProviderLabel(provider: string | null | undefined): string {
  if (!provider) return "coding tool";
  if (provider === "codex") return "Codex";
  if (provider === "claude-code") return "Claude Code";
  return provider;
}

export function formatRelativeTime(iso: string, nowMs: number): string {
  const parsed = Date.parse(iso);
  if (!Number.isFinite(parsed)) return iso;
  const diffSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (diffSec < 60) return "just now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDays = Math.floor(diffHr / 24);
  if (diffDays < 7) return `${diffDays}d ago`;
  return iso.slice(0, 10);
}

export function formatElapsed(startedAt: string | null | undefined, nowMs: number): string {
  if (!startedAt) return "0s";
  const parsed = Date.parse(startedAt);
  if (!Number.isFinite(parsed)) return "0s";
  const totalSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const minutes = Math.floor(totalSec / 60);
  const seconds = totalSec % 60;
  return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
}

export function orderSnapshotsNewestFirst(status: BrainAnalysisStatus | null): BrainAnalysisSnapshot[] {
  if (!status) return [];
  const byId = new Map<string, { snapshot: BrainAnalysisSnapshot; index: number }>();
  const raw = [...status.snapshots];
  for (const extra of [status.previousSnapshot, status.latestSnapshot]) {
    if (extra && !raw.some((item) => item.id === extra.id)) raw.push(extra);
  }
  raw.forEach((snapshot, index) => {
    byId.set(snapshot.id, { snapshot, index });
  });
  const latestId = status.latestSnapshot?.id ?? null;
  return [...byId.values()]
    .sort((left, right) => {
      const leftTime = Date.parse(left.snapshot.completedAt);
      const rightTime = Date.parse(right.snapshot.completedAt);
      if (Number.isFinite(leftTime) && Number.isFinite(rightTime) && leftTime !== rightTime) {
        return rightTime - leftTime;
      }
      if (latestId && left.snapshot.id === latestId) return -1;
      if (latestId && right.snapshot.id === latestId) return 1;
      return right.index - left.index;
    })
    .map((entry) => entry.snapshot);
}

export function findPreviousScoredSnapshot(
  orderedSnapshots: BrainAnalysisSnapshot[],
  activeIndex: number,
  fallbackPrevious?: BrainAnalysisSnapshot | null,
): BrainAnalysisSnapshot | null {
  const earlier = orderedSnapshots
    .slice(activeIndex + 1)
    .find((item) => item.overallScore !== null);
  if (earlier) return earlier;
  if (
    activeIndex === 0
    && fallbackPrevious
    && fallbackPrevious.id !== orderedSnapshots[0]?.id
    && fallbackPrevious.overallScore !== null
  ) {
    return fallbackPrevious;
  }
  return null;
}

export function formatScoreDelta(
  current: BrainAnalysisSnapshot,
  previous: BrainAnalysisSnapshot | null,
  isLatest: boolean,
): string | null {
  if (current.overallScore === null) return null;
  if (!previous || previous.overallScore === null) return "First assessment";
  const diff = current.overallScore - previous.overallScore;
  const label = isLatest ? "since last run" : "vs earlier run";
  if (diff > 0) return `+${diff} ${label}`;
  if (diff < 0) return `${diff} ${label}`;
  return `No change ${label}`;
}

export function mergeUniqueById(items: WorkflowRecommendation[]): WorkflowRecommendation[] {
  const seen = new Set<string>();
  const result: WorkflowRecommendation[] = [];
  for (const item of items) {
    if (seen.has(item.id)) continue;
    seen.add(item.id);
    result.push(item);
  }
  return result;
}

export function extractEvidencePaths(recommendation: WorkflowRecommendation): string[] {
  const seen = new Set<string>();
  const paths: string[] = [];
  for (const path of recommendation.brainAnalysis?.evidencePaths ?? []) {
    if (path && !seen.has(path)) {
      seen.add(path);
      paths.push(path);
    }
  }
  for (const item of recommendation.repositoryEvidence ?? []) {
    if (item.path && !seen.has(item.path)) {
      seen.add(item.path);
      paths.push(item.path);
    }
  }
  return paths;
}

export function tabForOrigin(origin: RecommendationOrigin | null): PanelTab {
  return origin === "observations" ? "observations" : "analysis";
}

export function emptyTabMessage(tab: PanelTab, legacyInbox: boolean): string {
  if (tab === "analysis") {
    return "No Brain analysis recommendations yet. Run Analyze repo to inspect this repository.";
  }
  if (tab === "observations") {
    return "No session observations yet. Recurring workflow friction from Peon will appear here.";
  }
  return legacyInbox
    ? "History is unavailable on this sidecar."
    : "No completed or dismissed recommendations yet.";
}

export function historyBadgeCount({
  legacyInbox,
  historyLoaded,
  historyTotal,
  loadedCount,
}: {
  legacyInbox: boolean;
  historyLoaded: boolean;
  historyTotal: number;
  loadedCount: number;
}): number {
  if (legacyInbox) return loadedCount;
  return historyLoaded ? Math.max(historyTotal, loadedCount) : historyTotal;
}

export function fixButtonTitle(unsupportedIntent: boolean, canFixWithAi: boolean): string | undefined {
  if (unsupportedIntent) return "This recommendation uses an unsupported improvement intent";
  return canFixWithAi ? undefined : "Open a live coding-tool session to send this fix to";
}

export function inProgressMessage(status: string): string {
  return status === "accepted"
    ? "Approved / delivered; awaiting completion."
    : "Delivery reserved; completion not recorded.";
}

export interface FocusResolution {
  mergedActive: WorkflowRecommendation[];
  terminalDetail: WorkflowRecommendation | null;
  tab: PanelTab | null;
}

/**
 * Locates a deep-linked recommendation among the fetched lists, falling back to
 * one detail lookup. `tab` is only set when the focus request matches the
 * focused id, mirroring when the panel should switch tabs.
 */
export async function resolveFocusedRecommendation({
  focusedId,
  focusRequestId,
  mergedActive,
  fetchedHistory,
  fetchDetail,
  originOf,
}: {
  focusedId: string;
  focusRequestId: string | null | undefined;
  mergedActive: WorkflowRecommendation[];
  fetchedHistory: WorkflowRecommendation[] | null;
  fetchDetail: (id: string) => Promise<WorkflowRecommendation>;
  originOf: (dedupeKey: string) => RecommendationOrigin | null;
}): Promise<FocusResolution> {
  const switching = focusRequestId === focusedId;
  const inActive = mergedActive.find((item) => item.id === focusedId);
  if (inActive) {
    return { mergedActive, terminalDetail: null, tab: switching ? tabForOrigin(originOf(inActive.dedupeKey)) : null };
  }
  if (fetchedHistory?.some((item) => item.id === focusedId)) {
    return { mergedActive, terminalDetail: null, tab: switching ? "history" : null };
  }
  try {
    const detail = await fetchDetail(focusedId);
    if (TERMINAL_STATUSES.has(detail.status)) {
      return { mergedActive, terminalDetail: detail, tab: switching ? "history" : null };
    }
    return {
      mergedActive: mergeUniqueById([...mergedActive, detail]),
      terminalDetail: null,
      tab: switching ? tabForOrigin(originOf(detail.dedupeKey)) : null,
    };
  } catch {
    // A stale deep link should not break the panel.
    return { mergedActive, terminalDetail: null, tab: null };
  }
}

export interface CardFlags {
  unsupportedIntent: boolean;
  hasRichEvidence: boolean;
}

export function cardFlags(
  recommendation: WorkflowRecommendation,
  intent: unknown,
  referenceVersion: number,
): CardFlags {
  const packetBlocksIntent = [2, 3].includes(referenceVersion) && Boolean(recommendation.completionPacket);
  const hasEvidence = recommendation.evidence.length > 0
    || (recommendation.knowledgeEvidence?.length ?? 0) > 0
    || recommendation.rollupMemberIds.length > 0;
  return {
    unsupportedIntent: intent === null || packetBlocksIntent,
    hasRichEvidence: hasEvidence
      || (recommendation.repositoryEvidence ?? []).some((item) => Boolean(item.excerpt || item.sha256)),
  };
}
