import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Settings } from "lucide-react";
import { adviceIsSupported, isUnverifiedAdvice, unverifiedAdviceWarning } from "../advice.ts";
import { getAdviceRecommendationInbox } from "../adviceApi.ts";
import {
  ApiError,
  dismissTaskmasterRecommendation,
  getAdviceRecommendation as getTaskmasterRecommendation,
  type ObservationDiagnostic,
  type ProposedChange,
  type RecommendationInboxResponse,
  type WorkflowRecommendation,
} from "../api.ts";
import {
  cancelBrainAnalysis,
  getBrainAnalysis,
  runBrainAnalysis,
  type BrainAnalysisConceptRating,
  type BrainAnalysisSnapshot,
  type BrainAnalysisStatus,
} from "../brainAnalysisApi.ts";
import { brainPrivacyBlockedNotice } from "../labels.ts";
import {
  formatImpact,
  formatPacketEvidence,
  formatPacketReadiness,
  formatProposedChange,
  formatRecommendationUpdateTime,
  formatRecurrence,
  formatTargetSurface,
  improvementHandoffLabel,
  readImprovementIntent,
  readImprovementReference,
  recommendationOrigin,
  retainedCompletionEvidence,
  retainedResurfacingReasons,
  type RecommendationOrigin,
} from "../taskmaster.ts";
import { useActionsRecommendations, type ActionsRecommendationSnapshot } from "../useActionsRecommendations.ts";
import EmptyState from "./EmptyState";
import RecommendationEvidence, { EvidenceSessionLink } from "./RecommendationEvidence";
import { RecommendationOutcomeDetails, RecommendationOutcomeSummary } from "./RecommendationOutcome";

export interface RecommendationsPanelProps {
  recommendationSource?: ActionsRecommendationSnapshot;
  hasWorkspace: boolean;
  workspacePath: string | null;
  taskmasterReady: boolean;
  canFixWithAi: boolean;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: ReadonlySet<string>;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  onRunCleanup?: (recommendation: WorkflowRecommendation) => void | PromiseLike<unknown>;
  focusedRecommendationId?: string | null;
  expandedRecommendationId?: string | null;
  onToggleRecommendation?: (id: string) => void;
  focusRecommendationId?: string | null;
  onRecommendationFocusHandled?: (id: string) => void;
  onOpenSettings?: () => void;
  onOpenPrivacySettings?: () => void;
}

type PanelTab = "analysis" | "observations" | "history";

const CANONICAL_CONCEPT_IDS = [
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

const TERMINAL_STATUSES = new Set(["completed", "dismissed", "superseded", "expired"]);
const ACTIVE_STATUSES = new Set(["proposed", "accepted", "executing"]);
const POLL_RUNNING_MS = 2_500;
const ELAPSED_TICK_MS = 1_000;

const ORIGIN_BADGE_LABELS: Record<RecommendationOrigin, string> = {
  analysis: "Analysis",
  observations: "Observations",
  cleanup: "Cleanup",
};

function formatConceptLabel(conceptId: string): string {
  const words = conceptId.split("-").filter(Boolean);
  if (words.length === 0) return conceptId;
  return words
    .map((word, index) => (index === 0 ? word[0].toUpperCase() + word.slice(1) : word.toLowerCase()))
    .join(" ");
}

function formatProviderLabel(provider: string | null | undefined): string {
  if (!provider) return "coding tool";
  if (provider === "codex") return "Codex";
  if (provider === "claude-code") return "Claude Code";
  return provider;
}

function formatRelativeTime(iso: string, nowMs: number): string {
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

function formatElapsed(startedAt: string | null | undefined, nowMs: number): string {
  if (!startedAt) return "0s";
  const parsed = Date.parse(startedAt);
  if (!Number.isFinite(parsed)) return "0s";
  const totalSec = Math.max(0, Math.floor((nowMs - parsed) / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const minutes = Math.floor(totalSec / 60);
  const seconds = totalSec % 60;
  return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
}

function orderSnapshotsNewestFirst(status: BrainAnalysisStatus | null): BrainAnalysisSnapshot[] {
  if (!status) return [];
  const byId = new Map<string, { snapshot: BrainAnalysisSnapshot; index: number }>();
  const raw = [...status.snapshots];
  if (status.previousSnapshot && !raw.some((item) => item.id === status.previousSnapshot!.id)) {
    raw.push(status.previousSnapshot);
  }
  if (status.latestSnapshot && !raw.some((item) => item.id === status.latestSnapshot!.id)) {
    raw.push(status.latestSnapshot);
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

function findPreviousScoredSnapshot(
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

function formatScoreDelta(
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

function mergeUniqueById(items: WorkflowRecommendation[]): WorkflowRecommendation[] {
  const seen = new Set<string>();
  const result: WorkflowRecommendation[] = [];
  for (const item of items) {
    if (seen.has(item.id)) continue;
    seen.add(item.id);
    result.push(item);
  }
  return result;
}

function extractEvidencePaths(recommendation: WorkflowRecommendation): string[] {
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

function DiagnosticList({ diagnostics }: { diagnostics: ObservationDiagnostic[] }) {
  if (diagnostics.length === 0) return null;
  return (
    <div className="recommendations-diagnostics" role="status">
      <strong>Evidence diagnostics</strong>
      {diagnostics.map((diagnostic) => (
        <p key={`${diagnostic.code}-${diagnostic.sessionId ?? "workspace"}`}>{diagnostic.message}</p>
      ))}
    </div>
  );
}

function ProposedChangeBlock({ change }: { change: ProposedChange }) {
  const view = formatProposedChange(change);
  return (
    <section className="recommendation-proposed-change" aria-label="Proposed change">
      <strong>
        Proposed change <span className="recommendation-proposed-change-note">(model-written hypothesis)</span>
      </strong>
      <p>{view.summary}</p>
      <ul>
        {view.targets.map((target, index) => (
          <li key={`${index}:${target.label}`}>
            {target.label}: {target.instruction}
            {target.sensitive && (
              <span className="recommendation-sensitive-badge" title="Can change hooks, permissions, or CI">
                {" "}Sensitive
              </span>
            )}
          </li>
        ))}
      </ul>
      <p>Verify: {view.verification}</p>
    </section>
  );
}

function BrainReadinessCard({
  status,
  loading,
  loadError,
  actionError,
  isRunning,
  startingRun,
  nowMs,
  selectedSnapshotId,
  onSelectSnapshot,
  onRetry,
}: {
  status: BrainAnalysisStatus | null;
  loading: boolean;
  loadError?: string;
  actionError?: string;
  isRunning: boolean;
  startingRun: boolean;
  nowMs: number;
  selectedSnapshotId: string | null;
  onSelectSnapshot: (id: string | null) => void;
  onRetry: () => void;
}) {
  const [breakdownOpen, setBreakdownOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);

  const orderedSnapshots = useMemo(() => orderSnapshotsNewestFirst(status), [status]);
  const selectedIndex = useMemo(() => {
    if (!selectedSnapshotId) return 0;
    const found = orderedSnapshots.findIndex((item) => item.id === selectedSnapshotId);
    return found >= 0 ? found : 0;
  }, [orderedSnapshots, selectedSnapshotId]);

  const activeSnapshot = orderedSnapshots[selectedIndex] ?? null;
  const isViewingLatest = selectedIndex === 0;
  const comparisonSnapshot = activeSnapshot
    ? findPreviousScoredSnapshot(orderedSnapshots, selectedIndex, status?.previousSnapshot)
    : null;
  const deltaText = activeSnapshot
    ? formatScoreDelta(activeSnapshot, comparisonSnapshot, isViewingLatest)
    : null;

  const conceptMap = useMemo(() => {
    const map = new Map<string, BrainAnalysisConceptRating>();
    for (const rating of activeSnapshot?.concepts ?? []) {
      map.set(rating.conceptId, rating);
    }
    return map;
  }, [activeSnapshot]);

  const run = status?.run ?? null;
  const activeProviderLabel = formatProviderLabel(
    run?.state === "running" ? run.provider : status?.provider,
  );
  const failedError = !isRunning && run?.state === "failed"
    ? (run.error || "Brain analysis failed.")
    : null;
  const cancelledNotice = !isRunning && run?.state === "cancelled";

  return (
    <section className="brain-readiness-card" aria-label="Agent readiness">
      <div className="brain-readiness-main">
        <div
          className={`brain-readiness-score${activeSnapshot && activeSnapshot.overallScore !== null ? "" : " brain-readiness-score--empty"}`}
        >
          <strong>
            {activeSnapshot && activeSnapshot.overallScore !== null
              ? `${activeSnapshot.overallScore} / 100`
              : "—"}
          </strong>
        </div>

        <div className="brain-readiness-meta">
          <div className="brain-readiness-title-row">
            <h3>Agent readiness</h3>
            {activeSnapshot && (
              <>
                <span className="brain-readiness-coverage">{`${activeSnapshot.coverage}/14 areas`}</span>
                <span className="brain-readiness-updated">
                  Updated{" "}
                  <time dateTime={activeSnapshot.completedAt} title={activeSnapshot.completedAt}>
                    {formatRelativeTime(activeSnapshot.completedAt, nowMs)}
                  </time>
                </span>
              </>
            )}
            {!isViewingLatest && activeSnapshot && (
              <span className="brain-readiness-historical-badge">
                Saved snapshot{" "}
                <button type="button" className="brain-readiness-link" onClick={() => onSelectSnapshot(null)}>
                  Back to latest
                </button>
              </span>
            )}
          </div>

          {deltaText && <p className="brain-readiness-delta">{deltaText}</p>}

          {activeSnapshot ? (
            activeSnapshot.summary ? (
              <p className="brain-readiness-summary">{activeSnapshot.summary}</p>
            ) : null
          ) : !loading && !isRunning ? (
            <p className="brain-readiness-summary">
              No repo analysis yet. Run Analyze repo to score agent readiness and get improvement suggestions.
            </p>
          ) : loading ? (
            <p className="brain-readiness-summary" role="status">Loading agent readiness…</p>
          ) : null}
        </div>

        {activeSnapshot && (
          <div className="brain-readiness-toggles">
            <button
              type="button"
              className="brain-readiness-toggle"
              aria-expanded={breakdownOpen}
              onClick={() => setBreakdownOpen((open) => !open)}
            >
              Breakdown
            </button>
            <button
              type="button"
              className="brain-readiness-toggle"
              aria-expanded={historyOpen}
              onClick={() => setHistoryOpen((open) => !open)}
            >
              History
            </button>
          </div>
        )}
      </div>

      {isRunning && (
        <p className="brain-readiness-activity" role="status" aria-live="polite">
          {`Inspecting repository with ${activeProviderLabel}…${run?.startedAt && !startingRun ? ` (${formatElapsed(run.startedAt, nowMs)})` : ""}`}
        </p>
      )}

      {failedError && (
        <p className="brain-readiness-error" role="alert">
          {failedError}
        </p>
      )}

      {cancelledNotice && (
        <p className="brain-readiness-notice" role="status">
          Brain analysis was cancelled.
        </p>
      )}

      {actionError && (
        <p className="brain-readiness-error" role="alert">
          {actionError}
        </p>
      )}

      {loadError && (
        <div className="brain-readiness-error" role="alert">
          <span>{loadError}</span>{" "}
          <button type="button" className="brain-readiness-link" onClick={onRetry}>
            Retry
          </button>
        </div>
      )}

      {breakdownOpen && activeSnapshot && (
        <div className="brain-breakdown" aria-label="Agent readiness breakdown">
          <ol className="brain-breakdown-list">
            {CANONICAL_CONCEPT_IDS.map((conceptId) => {
              const rating = conceptMap.get(conceptId);
              const maturityLabel = rating && rating.maturity !== null
                ? `${rating.maturity} / 4`
                : "Unassessed";
              return (
                <li key={conceptId} className="brain-breakdown-item">
                  <div className="brain-breakdown-row">
                    <span className="brain-breakdown-concept">{formatConceptLabel(conceptId)}</span>
                    <span
                      className={`brain-breakdown-maturity${rating && rating.maturity !== null ? "" : " brain-breakdown-maturity--unassessed"}`}
                    >
                      {maturityLabel}
                    </span>
                  </div>
                  {rating?.rationale && <p className="brain-breakdown-rationale">{rating.rationale}</p>}
                  {rating?.nextStep && (
                    <p className="brain-breakdown-next">
                      <strong>Next step:</strong> {rating.nextStep}
                    </p>
                  )}
                  {rating && rating.evidencePaths.length > 0 && (
                    <p className="brain-breakdown-paths">
                      {rating.evidencePaths.map((path) => (
                        <code key={path}>{path}</code>
                      ))}
                    </p>
                  )}
                </li>
              );
            })}
          </ol>
        </div>
      )}

      {historyOpen && orderedSnapshots.length > 0 && (
        <div className="brain-history" aria-label="Saved readiness snapshots">
          <ul className="brain-history-list">
            {orderedSnapshots.map((snapshot, index) => {
              const isSelected = snapshot.id === activeSnapshot?.id;
              const prevScored = findPreviousScoredSnapshot(orderedSnapshots, index);
              const rowDelta = formatScoreDelta(snapshot, prevScored, index === 0);
              const shortSha = snapshot.gitHead ? snapshot.gitHead.slice(0, 7) : null;
              return (
                <li key={snapshot.id} className="brain-history-item">
                  <button
                    type="button"
                    className={`brain-history-option${isSelected ? " brain-history-option--selected" : ""}`}
                    aria-pressed={isSelected}
                    onClick={() => onSelectSnapshot(index === 0 ? null : snapshot.id)}
                  >
                    <span className="brain-history-score">
                      {snapshot.overallScore !== null ? `${snapshot.overallScore} / 100` : "—"}
                    </span>
                    <span className="brain-history-coverage">{`${snapshot.coverage}/14 areas`}</span>
                    <span className="brain-history-date">
                      {formatRecommendationUpdateTime(snapshot.completedAt)}
                    </span>
                    <span className="brain-history-model">
                      {formatProviderLabel(snapshot.provider)} · {snapshot.model}
                    </span>
                    {shortSha && <code className="brain-history-sha">{shortSha}</code>}
                    {rowDelta && <span className="brain-history-delta">{rowDelta}</span>}
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </section>
  );
}

function ResurfacedLineage({
  recommendation,
  refreshing,
  evidenceRevision,
}: {
  recommendation: WorkflowRecommendation;
  refreshing: boolean;
  evidenceRevision: number;
}) {
  const supersedesRecommendationId = recommendation.workflowImprovement.supersedesRecommendationId;
  const redacted = recommendation.assessment?.accessRedacted === true;
  const key = JSON.stringify([
    recommendation.workspaceId,
    recommendation.id,
    recommendation.updatedAt,
    supersedesRecommendationId,
    redacted,
    evidenceRevision,
  ]);
  const [lookup, setLookup] = useState<{ key: string; predecessor: WorkflowRecommendation | null } | null>(null);

  useEffect(() => {
    setLookup(null);
    if (!supersedesRecommendationId || refreshing || redacted) return;
    let cancelled = false;
    void (async () => {
      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (cancelled) return;
        const detail = await getTaskmasterRecommendation(baseUrl, supersedesRecommendationId, recommendation.workspaceId);
        if (cancelled) return;
        if (detail.id !== supersedesRecommendationId) throw new Error("Invalid lineage detail");
        setLookup({ key, predecessor: detail });
      } catch {
        if (!cancelled) setLookup({ key, predecessor: null });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [key, refreshing, redacted]);

  if (!supersedesRecommendationId) return null;
  const predecessor = !refreshing && lookup?.key === key ? lookup.predecessor : null;
  if (redacted) {
    return (
      <p className="recommendation-lineage" role="status">
        Evidence access changed; earlier recommendation details unavailable. Recorded predecessor: {supersedesRecommendationId}.
      </p>
    );
  }
  if (predecessor?.assessment?.accessRedacted) {
    return (
      <p className="recommendation-lineage" role="status">
        Earlier recommendation evidence access changed. Recorded predecessor: {supersedesRecommendationId}.
      </p>
    );
  }
  if (refreshing || lookup?.key !== key) {
    return (
      <p className="recommendation-lineage" role="status">
        Loading earlier recommendation ({supersedesRecommendationId})…
      </p>
    );
  }
  if (predecessor?.status === "dismissed") {
    const reasons = retainedResurfacingReasons(recommendation, predecessor);
    const dismissedAt = predecessor.workflowImprovement.dismissalWatermark?.dismissedAt;
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && (
          <>
            <span className="advice-warning">{unverifiedAdviceWarning}</span>{" "}
          </>
        )}
        Resurfaced after a recorded dismissal of “{predecessor.title}”
        {dismissedAt ? ` at ${dismissedAt}` : " (dismissal time unavailable)"}. Replaces {supersedesRecommendationId}.{" "}
        {reasons.length ? reasons.join(" ") : "Qualifying new evidence is not established by the retained record."}
      </p>
    );
  }
  if (predecessor) {
    const laterEvidence = retainedCompletionEvidence(recommendation, predecessor);
    return (
      <p className="recommendation-lineage" role="status">
        {isUnverifiedAdvice(predecessor) && (
          <>
            <span className="advice-warning">{unverifiedAdviceWarning}</span>{" "}
          </>
        )}
        Replaces “{predecessor.title}” ({predecessor.status}, {supersedesRecommendationId}).
        {laterEvidence === null && " Later evidence not established from this retained record."}
        {laterEvidence && (
          <>
            {" "}Retained evidence dated after recorded completion: {laterEvidence.count} retained observation
            {laterEvidence.count === 1 ? "" : "s"} in this successor (recorded completion {laterEvidence.completedAt}; latest qualifying observation {laterEvidence.latestObservedAt}). This compares recorded dates only, not evidence of effectiveness or when friction occurred.
          </>
        )}
      </p>
    );
  }
  return (
    <p className="recommendation-lineage" role="status">
      Replaces an earlier recommendation ({supersedesRecommendationId}). Earlier recommendation details unavailable.
    </p>
  );
}

function RecommendationCard({
  recommendation,
  showOriginBadge,
  onDismiss,
  onSelectSession,
  knownSessionIds,
  onFixWithAi,
  canFixWithAi,
  dismissing,
  error,
  focused,
  expanded,
  onToggle,
  focusRequested,
  onFocusHandled,
  refreshing,
  evidenceRevision,
}: {
  recommendation: WorkflowRecommendation;
  showOriginBadge: boolean;
  onDismiss: (id: string) => void;
  onSelectSession?: (id: string) => void;
  knownSessionIds?: ReadonlySet<string>;
  onFixWithAi?: (recommendation: WorkflowRecommendation) => void;
  canFixWithAi: boolean;
  dismissing: boolean;
  error?: string;
  focused?: boolean;
  expanded: boolean;
  onToggle: () => void;
  focusRequested: boolean;
  onFocusHandled: () => void;
  refreshing: boolean;
  evidenceRevision: number;
}) {
  const detailId = useId();
  const disclosure = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!focusRequested) return;
    const active = typeof document !== "undefined" ? document.activeElement : null;
    if (
      disclosure.current
      && (active === document.body || active?.matches?.("[data-shell-page-heading]"))
    ) {
      disclosure.current.focus?.({ preventScroll: true });
      disclosure.current.scrollIntoView?.({ block: "nearest" });
    }
    onFocusHandled();
  }, [focusRequested, onFocusHandled]);

  if (!adviceIsSupported(recommendation)) {
    return (
      <article className="recommendation-card">
        <p role="alert">This recommendation requires an updated advice protocol.</p>
      </article>
    );
  }

  const improvement = recommendation.workflowImprovement;
  const origin = recommendationOrigin(recommendation.dedupeKey);
  const isBrainV2 = recommendation.dedupeKey.startsWith("brain:v2:") || Boolean(recommendation.brainAnalysis);
  const conceptIds = recommendation.brainAnalysis?.conceptIds ?? [];
  const evidencePaths = extractEvidencePaths(recommendation);
  const verificationHint = recommendation.brainAnalysis?.verificationHint ?? null;
  const intent = readImprovementIntent(recommendation.assessment);
  const unsupportedIntent = intent === null
    || ([2, 3].includes(readImprovementReference(recommendation.assessment)?.version ?? 0)
      && Boolean(recommendation.completionPacket));
  const redacted = recommendation.assessment?.accessRedacted === true;
  const summaryText = recommendation.summary?.trim() || improvement.expectedBenefit?.trim() || "";
  const benefitText = improvement.expectedBenefit?.trim() || "";
  const showNonProposedStatus = recommendation.status !== "proposed";
  const isInProgress = recommendation.status === "accepted" || recommendation.status === "executing";
  const hasRichEvidence = recommendation.evidence.length > 0
    || (recommendation.knowledgeEvidence?.length ?? 0) > 0
    || (recommendation.repositoryEvidence ?? []).some((item) => Boolean(item.excerpt || item.sha256))
    || recommendation.rollupMemberIds.length > 0;

  return (
    <article
      data-recommendation-id={recommendation.id}
      aria-busy={refreshing}
      className={`recommendation-card${focused ? " recommendation-card--focused" : ""}${refreshing ? " recommendation-card--refreshing" : ""}`}
    >
      {isUnverifiedAdvice(recommendation) && (
        <p className="advice-warning" role="note">{unverifiedAdviceWarning}</p>
      )}

      <header className="recommendation-card-header">
        <div className="recommendation-card-heading">
          <h3>{recommendation.title}</h3>
          <div className="recommendation-card-badges">
            {showOriginBadge && origin && (
              <span className={`recommendation-origin recommendation-origin--${origin}`}>
                {ORIGIN_BADGE_LABELS[origin]}
              </span>
            )}
            {showNonProposedStatus && (
              <span className={`recommendation-status recommendation-status--${recommendation.status}`}>
                {recommendation.status}
              </span>
            )}
          </div>
        </div>
        <span className={`recommendation-impact recommendation-impact--${recommendation.priority}`}>
          {formatImpact(recommendation.priority)}
        </span>
      </header>

      <div className="recommendation-card-meta">
        {conceptIds.length > 0 ? (
          <span className="recommendation-concepts">
            Improves: {conceptIds.map(formatConceptLabel).join(", ")}
          </span>
        ) : (
          <span className="recommendation-target">{formatTargetSurface(improvement.targetSurface)}</span>
        )}
        {origin === "observations" && improvement.recurrenceCount > 0 && (
          <span className="recommendation-recurrence">{formatRecurrence(recommendation)}</span>
        )}
        <span className="recommendation-updated">
          Updated {formatRecommendationUpdateTime(recommendation.updatedAt)}
        </span>
      </div>

      {summaryText && <p className="recommendation-summary">{summaryText}</p>}

      {isInProgress && (
        <div className="recommendation-handling-session">
          <p>
            {recommendation.status === "accepted"
              ? "Approved / delivered; awaiting completion."
              : "Delivery reserved; completion not recorded."}
          </p>
          {recommendation.targetSessionId && knownSessionIds?.has(recommendation.targetSessionId) && onSelectSession ? (
            <button type="button" onClick={() => onSelectSession(recommendation.targetSessionId!)}>
              Open handling session
            </button>
          ) : (
            <p>Handling session unavailable</p>
          )}
        </div>
      )}

      <RecommendationOutcomeSummary recommendation={recommendation} />

      {redacted && (
        <p className="recommendation-card-warning" role="note">
          Evidence access changed. This recommendation cannot be approved or dismissed.
        </p>
      )}

      {unsupportedIntent && (
        <p className="recommendation-card-warning" role="alert">
          Unsupported improvement intent. This recommendation cannot be approved.
        </p>
      )}

      {error && <p className="recommendation-error" role="alert">{error}</p>}
      {dismissing && <p role="status">Dismissing…</p>}

      <div className="recommendation-card-footer">
        <button
          ref={disclosure}
          className="recommendation-expand"
          type="button"
          aria-expanded={expanded}
          aria-controls={detailId}
          aria-label={refreshing
            ? `${expanded ? "Hide" : "Show"} details`
            : `${expanded ? "Hide" : "Show"} details for ${recommendation.title}`}
          onClick={onToggle}
        >
          {expanded ? "Hide details" : "Show details"}
        </button>

        {recommendation.status === "proposed" && !redacted && (
          <div className="recommendation-actions">
            <button
              className="recommendation-fix"
              type="button"
              disabled={refreshing || dismissing || !canFixWithAi || unsupportedIntent}
              title={
                unsupportedIntent
                  ? "This recommendation uses an unsupported improvement intent"
                  : canFixWithAi
                    ? undefined
                    : "Open a session to send this fix to"
              }
              onClick={() => onFixWithAi?.(recommendation)}
            >
              {unsupportedIntent ? "Unsupported recommendation" : improvementHandoffLabel(intent ?? undefined)}
            </button>
            <button
              className="recommendation-dismiss"
              type="button"
              disabled={refreshing || dismissing}
              onClick={() => onDismiss(recommendation.id)}
            >
              {dismissing ? "Dismissing…" : "Dismiss"}
            </button>
          </div>
        )}
      </div>

      <div id={detailId} className="recommendation-details" hidden={!expanded}>
        {expanded && (
          <>
            <RecommendationOutcomeDetails
              recommendation={recommendation}
              knownSessionIds={knownSessionIds}
              onSelectSession={onSelectSession}
            />
            <ResurfacedLineage
              recommendation={recommendation}
              refreshing={refreshing}
              evidenceRevision={evidenceRevision}
            />

            {improvement.proposedImprovement && (
              <div className="recommendation-detail-section">
                <strong>Proposed improvement</strong>
                <p className="recommendation-proposal">{improvement.proposedImprovement}</p>
              </div>
            )}

            {benefitText && benefitText !== summaryText && (
              <div className="recommendation-detail-section">
                <strong>
                  {recommendation.status === "completed" ? "Originally expected benefit" : "Expected benefit"}
                </strong>
                <p>{benefitText}</p>
              </div>
            )}

            {verificationHint && (
              <div className="recommendation-detail-section">
                <strong>Verification</strong>
                <p>{verificationHint}</p>
              </div>
            )}

            {isBrainV2 && evidencePaths.length > 0 && (
              <div className="recommendation-detail-section">
                <strong>Repository evidence</strong>
                <ul className="recommendation-evidence-paths">
                  {evidencePaths.map((path) => (
                    <li key={path}><code>{path}</code></li>
                  ))}
                </ul>
              </div>
            )}

            {recommendation.reason.length > 0 && (
              <div className="recommendation-detail-section">
                <strong>Rationale</strong>
                <p className="recommendation-reason">{recommendation.reason.join(" ")}</p>
              </div>
            )}

            {recommendation.proposedChange && <ProposedChangeBlock change={recommendation.proposedChange} />}

            {recommendation.status !== "completed" && recommendation.completionPacket && (
              <section className="completion-packet" aria-label="Completion packet">
                <div className="completion-packet-header">
                  <strong>Completion packet</strong>
                  <span className="recommendation-status">
                    {formatPacketReadiness(recommendation.completionPacket.readiness)}
                  </span>
                </div>
                <p>{formatPacketEvidence(recommendation.completionPacket)}</p>
                <p>
                  Observed {recommendation.completionPacket.observedAt} · revision {recommendation.completionPacket.revision}
                </p>
              </section>
            )}

            {!isBrainV2 && recommendation.rollupMemberIds.length > 0 && (
              <p className="recommendation-rollup-meta">
                Rollup of {recommendation.rollupMemberIds.length} exact families · {formatRecurrence(recommendation)}
                {recommendation.rollupGeneration === null ? "" : ` · Generation ${recommendation.rollupGeneration}`}
              </p>
            )}

            {!isInProgress && (recommendation.sourceSessionIds.length > 0 || improvement.affectedSessionIds.length > 0) && (
              <div className="recommendation-sessions" aria-label="Source sessions">
                {[...new Set([...recommendation.sourceSessionIds, ...improvement.affectedSessionIds])].map((sessionId) => (
                  <EvidenceSessionLink
                    key={sessionId}
                    sessionId={sessionId}
                    label="Source session"
                    knownSessionIds={knownSessionIds}
                    onSelectSession={onSelectSession}
                  />
                ))}
              </div>
            )}

            {(!isBrainV2 || hasRichEvidence) && (
              <RecommendationEvidence
                recommendation={recommendation}
                onSelectSession={onSelectSession}
                knownSessionIds={knownSessionIds}
                refreshing={refreshing}
                evidenceRevision={evidenceRevision}
              />
            )}
          </>
        )}
      </div>
    </article>
  );
}

function RecommendationsPanel({
  recommendationSource,
  hasWorkspace,
  workspacePath,
  taskmasterReady,
  canFixWithAi,
  onSelectSession,
  knownSessionIds,
  onFixWithAi,
  focusedRecommendationId,
  expandedRecommendationId: controlledExpandedId,
  onToggleRecommendation,
  focusRecommendationId,
  onRecommendationFocusHandled,
  onOpenSettings,
  onOpenPrivacySettings,
}: RecommendationsPanelProps) {
  const ownSource = useActionsRecommendations(
    workspacePath ?? "",
    !recommendationSource && hasWorkspace && taskmasterReady,
    workspacePath ?? "",
  );
  const source = recommendationSource ?? ownSource;
  const refreshSourceList = source.refresh;

  const [localExpandedId, setLocalExpandedId] = useState<string | null>(null);
  const expandedRecommendationId = onToggleRecommendation
    ? (controlledExpandedId ?? null)
    : localExpandedId;
  const toggleRecommendation = useCallback(
    (id: string) => {
      if (onToggleRecommendation) {
        onToggleRecommendation(id);
      } else {
        setLocalExpandedId((current) => (current === id ? null : id));
      }
    },
    [onToggleRecommendation],
  );

  const [activeTab, setActiveTab] = useState<PanelTab>("analysis");
  const activeTabRef = useRef<PanelTab>(activeTab);
  activeTabRef.current = activeTab;

  const [brainStatus, setBrainStatus] = useState<BrainAnalysisStatus | null>(null);
  const [brainLoading, setBrainLoading] = useState(false);
  const [brainLoadError, setBrainLoadError] = useState<string>();
  const [brainActionError, setBrainActionError] = useState<string>();
  const [startingRun, setStartingRun] = useState(false);
  const [cancellingRun, setCancellingRun] = useState(false);
  const [selectedSnapshotId, setSelectedSnapshotId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const [activeRecommendations, setActiveRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [historyRecommendations, setHistoryRecommendations] = useState<WorkflowRecommendation[]>([]);
  const [historyTotal, setHistoryTotal] = useState<number>(0);
  const [historyWindow, setHistoryWindow] = useState<RecommendationInboxResponse["historyWindow"]>(null);
  const [historyLoaded, setHistoryLoaded] = useState(false);
  const [diagnostics, setDiagnostics] = useState<ObservationDiagnostic[]>([]);
  const [listLoaded, setListLoaded] = useState(false);
  const [listRefreshing, setListRefreshing] = useState(false);
  const [listError, setListError] = useState<string>();
  const [legacyInbox, setLegacyInbox] = useState(false);
  const [evidenceRevision, setEvidenceRevision] = useState(0);

  const [dismissing, setDismissing] = useState<string>();
  const [dismissErrors, setDismissErrors] = useState<Record<string, string>>({});

  const mountedRef = useRef(true);
  const workspacePathRef = useRef(workspacePath);
  workspacePathRef.current = workspacePath;
  const workspaceScopeRef = useRef(source.scope);
  workspaceScopeRef.current = source.scope;
  const workspaceGenerationRef = useRef(0);
  const brainGenerationRef = useRef(0);
  const refreshGenerationRef = useRef(0);
  const prevRunStateRef = useRef<string | null>(null);
  const attemptedFocusFetchRef = useRef<string | null>(null);
  const trackedScopeRef = useRef<{ path: string | null; scope: string }>({
    path: workspacePath,
    scope: source.scope,
  });

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      ++workspaceGenerationRef.current;
      ++brainGenerationRef.current;
      ++refreshGenerationRef.current;
    };
  }, []);

  const captureWorkspaceGuard = useCallback(() => {
    const generation = workspaceGenerationRef.current;
    const expectedPath = workspacePathRef.current;
    const expectedScope = workspaceScopeRef.current;
    return () =>
      mountedRef.current
      && generation === workspaceGenerationRef.current
      && workspacePathRef.current === expectedPath
      && workspaceScopeRef.current === expectedScope;
  }, []);

  const refreshRecommendations = useCallback(
    async ({
      afterPending = false,
      includeHistory = false,
    }: {
      afterPending?: boolean;
      includeHistory?: boolean;
    } = {}) => {
      if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
      const generation = ++refreshGenerationRef.current;
      const wsGuard = captureWorkspaceGuard();
      const isCurrent = () => wsGuard() && generation === refreshGenerationRef.current;

      setListRefreshing(true);
      setListError(undefined);

      try {
        const baseUrl = await window.orkworks.getBackendUrl();
        if (!isCurrent()) return;

        let mergedActive: WorkflowRecommendation[] = [];
        let fetchedHistory: WorkflowRecommendation[] | null = null;
        let fetchedHistoryWindow: RecommendationInboxResponse["historyWindow"] | undefined;
        let nextHistoryTotal: number | null = null;
        let terminalFocusedDetail: WorkflowRecommendation | null = null;
        let nextDiagnostics: ObservationDiagnostic[] = [];
        let usedLegacy = false;

        try {
          const toReview = await getAdviceRecommendationInbox(baseUrl, workspacePath, "to-review");
          if (!isCurrent()) return;
          nextHistoryTotal = toReview.totals.history;
          nextDiagnostics = toReview.diagnostics;

          const extraCalls: Array<Promise<RecommendationInboxResponse>> = [];
          const fetchInProgress = toReview.totals.inProgress > 0;
          const fetchHistory = includeHistory || activeTabRef.current === "history";
          if (fetchInProgress) {
            extraCalls.push(getAdviceRecommendationInbox(baseUrl, workspacePath, "in-progress"));
          }
          if (fetchHistory) {
            extraCalls.push(getAdviceRecommendationInbox(baseUrl, workspacePath, "history"));
          }
          const extraResults = extraCalls.length > 0 ? await Promise.all(extraCalls) : [];
          if (!isCurrent()) return;

          let idx = 0;
          const inProgressResp = fetchInProgress ? extraResults[idx++] : null;
          const historyResp = fetchHistory ? extraResults[idx++] : null;

          mergedActive = mergeUniqueById([
            ...toReview.recommendations,
            ...(inProgressResp?.recommendations ?? []),
          ]);
          if (historyResp) {
            fetchedHistory = historyResp.recommendations;
            nextHistoryTotal = historyResp.totals.history;
            fetchedHistoryWindow = historyResp.historyWindow;
          }
        } catch (cause) {
          const missingRoute = cause instanceof ApiError && (cause.status === 404 || cause.status === 426);
          if (!missingRoute) throw cause;
          usedLegacy = true;
          const fallback = await refreshSourceList(afterPending);
          if (!isCurrent()) return;
          mergedActive = mergeUniqueById(
            fallback.recommendations.filter((item) => ACTIVE_STATUSES.has(item.status)),
          );
          nextDiagnostics = fallback.diagnostics;
        }

        if (focusedRecommendationId) {
          const inActive = mergedActive.find((item) => item.id === focusedRecommendationId);
          if (inActive) {
            if (focusRecommendationId === focusedRecommendationId) {
              setActiveTab(recommendationOrigin(inActive.dedupeKey) === "observations" ? "observations" : "analysis");
            }
          } else if (fetchedHistory?.some((item) => item.id === focusedRecommendationId)) {
            if (focusRecommendationId === focusedRecommendationId) setActiveTab("history");
          } else {
            try {
              const detail = await getTaskmasterRecommendation(baseUrl, focusedRecommendationId, workspacePath);
              if (!isCurrent()) return;
              if (TERMINAL_STATUSES.has(detail.status)) {
                terminalFocusedDetail = detail;
                if (focusRecommendationId === focusedRecommendationId) setActiveTab("history");
              } else {
                mergedActive = mergeUniqueById([...mergedActive, detail]);
                if (focusRecommendationId === focusedRecommendationId) {
                  setActiveTab(recommendationOrigin(detail.dedupeKey) === "observations" ? "observations" : "analysis");
                }
              }
            } catch {
              // A stale deep link should not break the panel.
            }
          }
        }

        if (!isCurrent()) return;
        setActiveRecommendations(mergedActive);
        if (fetchedHistory !== null) {
          const combinedHistory = terminalFocusedDetail
            ? mergeUniqueById([terminalFocusedDetail, ...fetchedHistory])
            : fetchedHistory;
          setHistoryRecommendations(combinedHistory);
          setHistoryWindow(fetchedHistoryWindow ?? null);
          setHistoryLoaded(true);
        } else {
          setHistoryLoaded(false);
          if (terminalFocusedDetail) {
            const focusedItem = terminalFocusedDetail;
            setHistoryRecommendations((current) => mergeUniqueById([focusedItem, ...current]));
          }
        }
        if (nextHistoryTotal !== null) {
          setHistoryTotal(nextHistoryTotal);
        }
        setDiagnostics(nextDiagnostics);
        setLegacyInbox(usedLegacy);
        setListLoaded(true);
        setListRefreshing(false);
        setListError(undefined);
        setEvidenceRevision(generation);
      } catch (cause) {
        if (!isCurrent()) return;
        setListRefreshing(false);
        setListError(cause instanceof Error ? cause.message : "Couldn't load recommendations.");
      }
    },
    [
      hasWorkspace,
      taskmasterReady,
      workspacePath,
      captureWorkspaceGuard,
      refreshSourceList,
      focusedRecommendationId,
      focusRecommendationId,
    ],
  );

  const refreshRecommendationsRef = useRef(refreshRecommendations);
  refreshRecommendationsRef.current = refreshRecommendations;

  const refreshBrainStatus = useCallback(
    async (silent = false) => {
      if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
      const generation = ++brainGenerationRef.current;
      const wsGuard = captureWorkspaceGuard();
      const isCurrent = () => wsGuard() && generation === brainGenerationRef.current;

      if (!silent) setBrainLoading(true);
      try {
        const next = await getBrainAnalysis(workspacePath);
        if (!isCurrent()) return;
        const previousRunState = prevRunStateRef.current;
        const nextRunState = next.run?.state ?? null;
        prevRunStateRef.current = nextRunState;

        setBrainStatus(next);
        setBrainLoadError(undefined);
        setBrainLoading(false);
        setNowMs(Date.now());

        if (previousRunState === "running" && nextRunState === "succeeded") {
          void refreshRecommendationsRef.current({ afterPending: true });
        }
      } catch (cause) {
        if (!isCurrent()) return;
        setBrainLoading(false);
        setBrainLoadError(cause instanceof Error ? cause.message : "Couldn't load Brain analysis status.");
      }
    },
    [hasWorkspace, taskmasterReady, workspacePath, captureWorkspaceGuard],
  );

  // Reset all workspace-scoped state when workspace changes or disconnects
  useEffect(() => {
    const scopeChanged =
      trackedScopeRef.current.path !== workspacePath
      || trackedScopeRef.current.scope !== source.scope;
    if (!scopeChanged && hasWorkspace && taskmasterReady) return;

    trackedScopeRef.current = { path: workspacePath, scope: source.scope };
    ++workspaceGenerationRef.current;
    ++brainGenerationRef.current;
    ++refreshGenerationRef.current;
    prevRunStateRef.current = null;
    attemptedFocusFetchRef.current = null;

    setActiveTab("analysis");
    setSelectedSnapshotId(null);
    setBrainStatus(null);
    setBrainLoading(false);
    setBrainLoadError(undefined);
    setBrainActionError(undefined);
    setStartingRun(false);
    setCancellingRun(false);
    setActiveRecommendations([]);
    setHistoryRecommendations([]);
    setHistoryTotal(0);
    setHistoryWindow(null);
    setHistoryLoaded(false);
    setDiagnostics([]);
    setListLoaded(false);
    setListRefreshing(false);
    setListError(undefined);
    setLegacyInbox(false);
    setDismissing(undefined);
    setDismissErrors({});
  }, [workspacePath, source.scope, hasWorkspace, taskmasterReady]);

  // Initial load & refresh on source revision change
  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    void refreshBrainStatus(false);
    void refreshRecommendationsRef.current({ afterPending: false });
  }, [hasWorkspace, taskmasterReady, workspacePath, source.scope, source.revision, refreshBrainStatus]);

  // Refresh Brain availability when Taskmaster recommendation settings or privacy authority change
  useEffect(() => {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    const onRefresh = () => {
      void refreshBrainStatus(true);
    };
    window.addEventListener?.("orkworks:taskmaster-settings-saved", onRefresh);
    window.addEventListener?.("orkworks:privacy-authority-changed", onRefresh);
    return () => {
      window.removeEventListener?.("orkworks:taskmaster-settings-saved", onRefresh);
      window.removeEventListener?.("orkworks:privacy-authority-changed", onRefresh);
    };
  }, [hasWorkspace, taskmasterReady, workspacePath, refreshBrainStatus]);

  // Fast polling while a Brain analysis run is active
  const isRunning = brainStatus?.run?.state === "running" || startingRun;

  useEffect(() => {
    if (!isRunning || !hasWorkspace || !taskmasterReady || !workspacePath) return;
    const pollId = window.setInterval(() => {
      void refreshBrainStatus(true);
    }, POLL_RUNNING_MS);
    const tickId = window.setInterval(() => {
      setNowMs(Date.now());
    }, ELAPSED_TICK_MS);
    return () => {
      window.clearInterval(pollId);
      window.clearInterval(tickId);
    };
  }, [isRunning, hasWorkspace, taskmasterReady, workspacePath, refreshBrainStatus]);

  const selectTab = useCallback((tab: PanelTab) => {
    setActiveTab(tab);
  }, []);

  // Load full history whenever History tab becomes active (user click or programmatic deep-link switch)
  useEffect(() => {
    if (
      activeTab !== "history"
      || historyLoaded
      || legacyInbox
      || !hasWorkspace
      || !taskmasterReady
      || !workspacePath
    ) return;
    void refreshRecommendationsRef.current({ includeHistory: true });
  }, [activeTab, historyLoaded, legacyInbox, hasWorkspace, taskmasterReady, workspacePath]);

  // Switch tab or fetch unloaded deep-linked card when focusedRecommendationId / focusRecommendationId changes while mounted
  useEffect(() => {
    const targetId = focusRecommendationId ?? focusedRecommendationId;
    if (!targetId) {
      attemptedFocusFetchRef.current = null;
      return;
    }
    const activeMatch = activeRecommendations.find((item) => item.id === targetId);
    if (activeMatch) {
      if (focusRecommendationId === targetId) {
        setActiveTab(recommendationOrigin(activeMatch.dedupeKey) === "observations" ? "observations" : "analysis");
      }
      return;
    }
    if (historyRecommendations.some((item) => item.id === targetId)) {
      if (focusRecommendationId === targetId) {
        setActiveTab("history");
      }
      return;
    }
    if (
      listLoaded
      && hasWorkspace
      && taskmasterReady
      && workspacePath
      && attemptedFocusFetchRef.current !== targetId
    ) {
      attemptedFocusFetchRef.current = targetId;
      void refreshRecommendationsRef.current({ includeHistory: activeTabRef.current === "history" });
    }
  }, [
    focusRecommendationId,
    focusedRecommendationId,
    activeRecommendations,
    historyRecommendations,
    listLoaded,
    hasWorkspace,
    taskmasterReady,
    workspacePath,
  ]);

  const isUnavailable = Boolean(
    brainStatus && (!brainStatus.configured || Boolean(brainStatus.unavailableReason)),
  );
  const isPrivacyBlocked = Boolean(brainStatus?.privacyBlockedReason);
  const privacyNotice = useMemo(() => brainPrivacyBlockedNotice(brainStatus), [brainStatus]);

  async function handleAnalyze() {
    if (!hasWorkspace || !taskmasterReady || !workspacePath || isRunning || isUnavailable || isPrivacyBlocked) return;
    const isCurrent = captureWorkspaceGuard();
    setStartingRun(true);
    setBrainActionError(undefined);
    try {
      const admission = await runBrainAnalysis(workspacePath);
      if (!isCurrent()) return;
      if (admission.outcome === "blocked") {
        setStartingRun(false);
        await refreshBrainStatus(true);
        return;
      }
      if (admission.outcome === "unavailable") {
        setBrainActionError(admission.reason ?? "Brain analysis is unavailable.");
        setStartingRun(false);
        return;
      }
      prevRunStateRef.current = "running";
      setActiveTab("analysis");
      await refreshBrainStatus(true);
    } catch (cause) {
      if (!isCurrent()) return;
      setBrainActionError(cause instanceof Error ? cause.message : "Couldn't start Brain analysis.");
    } finally {
      if (isCurrent()) setStartingRun(false);
    }
  }

  async function handleCancel() {
    if (
      !hasWorkspace
      || !taskmasterReady
      || !workspacePath
      || cancellingRun
      || startingRun
      || brainStatus?.run?.state !== "running"
    ) return;
    const isCurrent = captureWorkspaceGuard();
    setCancellingRun(true);
    setBrainActionError(undefined);
    try {
      await cancelBrainAnalysis(workspacePath);
      if (!isCurrent()) return;
      await refreshBrainStatus(true);
    } catch (cause) {
      if (!isCurrent()) return;
      setBrainActionError(cause instanceof Error ? cause.message : "Couldn't cancel Brain analysis.");
    } finally {
      if (isCurrent()) setCancellingRun(false);
    }
  }

  async function handleDismiss(id: string) {
    if (!hasWorkspace || !taskmasterReady || !workspacePath) return;
    const isCurrent = captureWorkspaceGuard();
    setDismissing(id);
    setDismissErrors((current) => ({ ...current, [id]: "" }));
    try {
      await dismissTaskmasterRecommendation(id, undefined, workspacePath);
      if (!isCurrent()) return;
      await refreshRecommendationsRef.current({
        afterPending: true,
        includeHistory: historyLoaded || activeTabRef.current === "history",
      });
    } catch (cause) {
      if (!isCurrent()) return;
      setDismissErrors((current) => ({
        ...current,
        [id]: cause instanceof Error ? cause.message : "Couldn't dismiss recommendation.",
      }));
    } finally {
      if (isCurrent()) setDismissing((current) => (current === id ? undefined : current));
    }
  }

  const analysisItems = useMemo(
    () =>
      activeRecommendations.filter((item) => {
        const origin = recommendationOrigin(item.dedupeKey);
        return origin === "analysis" || (origin === null && item.id === focusedRecommendationId);
      }),
    [activeRecommendations, focusedRecommendationId],
  );

  const observationItems = useMemo(
    () => activeRecommendations.filter((item) => recommendationOrigin(item.dedupeKey) === "observations"),
    [activeRecommendations],
  );

  const visibleItems = activeTab === "analysis"
    ? analysisItems
    : activeTab === "observations"
      ? observationItems
      : historyRecommendations;

  const tabLoaded = activeTab === "history" ? (historyLoaded || legacyInbox) : listLoaded;

  const historyBadgeCount = legacyInbox
    ? historyRecommendations.length
    : historyLoaded
      ? Math.max(historyTotal, historyRecommendations.length)
      : historyTotal;

  function renderCard(recommendation: WorkflowRecommendation) {
    return (
      <RecommendationCard
        key={recommendation.id}
        recommendation={recommendation}
        showOriginBadge={activeTab === "history"}
        onDismiss={(id) => void handleDismiss(id)}
        onSelectSession={onSelectSession}
        knownSessionIds={knownSessionIds}
        onFixWithAi={onFixWithAi}
        canFixWithAi={canFixWithAi}
        dismissing={dismissing === recommendation.id}
        error={dismissErrors[recommendation.id] || undefined}
        refreshing={listRefreshing}
        evidenceRevision={evidenceRevision}
        focused={recommendation.id === focusedRecommendationId}
        expanded={recommendation.id === expandedRecommendationId}
        onToggle={() => toggleRecommendation(recommendation.id)}
        focusRequested={recommendation.id === focusRecommendationId}
        onFocusHandled={() => {
          if (recommendation.id === focusRecommendationId) {
            onRecommendationFocusHandled?.(recommendation.id);
          }
        }}
      />
    );
  }

  return (
    <section className="recommendations-panel">
      <div className="recommendations-panel-header">
        <div>
          <h2>Recommendations</h2>
        </div>
        <div className="recommendations-panel-actions">
          <button
            type="button"
            className="recommendation-primary"
            disabled={!hasWorkspace || !taskmasterReady || isUnavailable || isPrivacyBlocked || isRunning}
            onClick={() => void handleAnalyze()}
          >
            {isRunning ? "Analyzing…" : "Analyze repo"}
          </button>
          {isRunning && (
            <button
              type="button"
              className="recommendation-cancel"
              disabled={cancellingRun || startingRun || brainStatus?.run?.state !== "running"}
              onClick={() => void handleCancel()}
            >
              {cancellingRun ? "Cancelling…" : "Cancel"}
            </button>
          )}
          {onOpenSettings && (
            <button
              type="button"
              className="recommendation-settings-button"
              aria-label="Recommendations settings"
              title="Recommendations settings"
              onClick={onOpenSettings}
            >
              <Settings size={16} aria-hidden="true" />
            </button>
          )}
        </div>
      </div>

      {!hasWorkspace ? (
        <EmptyState message="Choose a workspace to view recommendations." />
      ) : !taskmasterReady ? (
        <p role="status">Taskmaster is unavailable while the workspace or backend is not ready.</p>
      ) : (
        <>
          {isUnavailable && (
            <div className="brain-unavailable-notice" role="status">
              <p>
                {brainStatus?.unavailableReason || "Configure Codex or Claude Code to run Brain analysis."}
              </p>
              {onOpenSettings && (
                <button type="button" onClick={onOpenSettings}>
                  Open Recommendations settings
                </button>
              )}
            </div>
          )}

          {!isUnavailable && privacyNotice && (
            <div className="brain-unavailable-notice" role="status">
              <p>
                <strong>{privacyNotice.title}:</strong> {privacyNotice.message}
              </p>
              {(onOpenPrivacySettings ?? onOpenSettings) && (
                <button type="button" onClick={onOpenPrivacySettings ?? onOpenSettings}>
                  {privacyNotice.actionLabel}
                </button>
              )}
            </div>
          )}

          <BrainReadinessCard
            key={source.scope}
            status={brainStatus}
            loading={brainLoading}
            loadError={brainLoadError}
            actionError={brainActionError}
            isRunning={isRunning}
            startingRun={startingRun}
            nowMs={nowMs}
            selectedSnapshotId={selectedSnapshotId}
            onSelectSnapshot={setSelectedSnapshotId}
            onRetry={() => void refreshBrainStatus(false)}
          />

          <div className="recommendations-tabs" role="tablist" aria-label="Recommendation categories">
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "analysis"}
              className={`recommendations-tab${activeTab === "analysis" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("analysis")}
            >
              {`Analysis (${analysisItems.length})`}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "observations"}
              className={`recommendations-tab${activeTab === "observations" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("observations")}
            >
              {`Observations (${observationItems.length})`}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "history"}
              className={`recommendations-tab${activeTab === "history" ? " recommendations-tab--active" : ""}`}
              onClick={() => selectTab("history")}
            >
              {`History (${historyBadgeCount})`}
            </button>
          </div>

          {listError && (
            <div className="recommendations-list-error" role="alert">
              <p className="recommendation-error">{listError}</p>
              <button
                type="button"
                onClick={() => void refreshRecommendations({ includeHistory: activeTab === "history" })}
              >
                Retry
              </button>
            </div>
          )}

          <DiagnosticList diagnostics={listLoaded ? diagnostics : []} />

          {activeTab === "history" && historyWindow?.hasOlder && (
            <p className="recommendation-history-window">
              Showing {historyRecommendations.length} of {historyTotal} saved records.
            </p>
          )}

          {!tabLoaded && listRefreshing && !listError && (
            <p role="status">Loading recommendations…</p>
          )}

          {tabLoaded && !listError && visibleItems.length === 0 && (
            <EmptyState
              message={
                activeTab === "analysis"
                  ? "No Brain analysis recommendations yet. Run Analyze repo to inspect this repository."
                  : activeTab === "observations"
                    ? "No session observations yet. Recurring workflow friction from Peon will appear here."
                    : legacyInbox
                      ? "History is unavailable on this sidecar."
                      : "No completed or dismissed recommendations yet."
              }
            />
          )}

          {visibleItems.length > 0 && (
            <div className="recommendations-card-list" role="tabpanel">
              {visibleItems.map(renderCard)}
            </div>
          )}
        </>
      )}
    </section>
  );
}

export default RecommendationsPanel;
