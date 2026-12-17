import { useMemo, useState } from "react";
import type { BrainAnalysisConceptRating, BrainAnalysisStatus } from "../brainAnalysisApi.ts";
import { formatRecommendationUpdateTime } from "../taskmaster.ts";
import {
  CANONICAL_CONCEPT_IDS,
  findPreviousScoredSnapshot,
  formatConceptLabel,
  formatElapsed,
  formatProviderLabel,
  formatRelativeTime,
  formatScoreDelta,
  orderSnapshotsNewestFirst,
  type BreakdownLinkedRecommendation,
} from "../recommendationsPresentation.ts";

export default function BrainReadinessCard({
  status,
  loading,
  loadError,
  actionError,
  isRunning,
  startingRun,
  startingFocusConceptId = null,
  canAnalyze = false,
  nowMs,
  selectedSnapshotId,
  onSelectSnapshot,
  linkedRecommendationsByConcept,
  onOpenRecommendation,
  onCreateRecommendationFromNextStep,
  onRetry,
}: Readonly<{
  status: BrainAnalysisStatus | null;
  loading: boolean;
  loadError?: string;
  actionError?: string;
  isRunning: boolean;
  startingRun: boolean;
  startingFocusConceptId?: string | null;
  canAnalyze?: boolean;
  nowMs: number;
  selectedSnapshotId: string | null;
  onSelectSnapshot: (id: string | null) => void;
  linkedRecommendationsByConcept?: ReadonlyMap<string, readonly BreakdownLinkedRecommendation[]>;
  onOpenRecommendation?: (id: string) => void;
  onCreateRecommendationFromNextStep?: (snapshotId: string, conceptId: string) => void;
  onRetry: () => void;
}>) {
  const [breakdownOpen, setBreakdownOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);

  const orderedSnapshots = useMemo(() => orderSnapshotsNewestFirst(status), [status]);
  const selectedIndex = useMemo(() => {
    if (!selectedSnapshotId) return 0;
    const found = orderedSnapshots.findIndex((item) => item.id === selectedSnapshotId);
    return Math.max(0, found);
  }, [orderedSnapshots, selectedSnapshotId]);

  const activeSnapshot = orderedSnapshots[selectedIndex] ?? null;
  const isViewingLatest = selectedIndex === 0;
  const overallScore = activeSnapshot?.overallScore ?? null;
  const deltaText = activeSnapshot
    ? formatScoreDelta(
      activeSnapshot,
      findPreviousScoredSnapshot(orderedSnapshots, selectedIndex, status?.previousSnapshot),
      isViewingLatest,
    )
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
    !startingRun && run?.state === "running" ? run.provider : status?.provider,
  );
  const activeFocusConceptId = startingRun
    ? startingFocusConceptId
    : (run?.state === "running" ? (run.focusConceptId ?? null) : null);
  const failedError = !isRunning && run?.state === "failed"
    ? (run.error || "Brain analysis failed.")
    : null;
  const elapsedSuffix = run?.startedAt && !startingRun ? ` (${formatElapsed(run.startedAt, nowMs)})` : "";
  const cancelledNotice = !isRunning && run?.state === "cancelled";
  const focusedNoopNotice = !isRunning
    && run?.state === "succeeded"
    && run.focusConceptId
    && (!run.publishedRecommendationIds || run.publishedRecommendationIds.length === 0)
    && run.outcomeNote
    ? `No new recommendation for ${formatConceptLabel(run.focusConceptId)}: ${run.outcomeNote}`
    : null;

  return (
    <section className="brain-readiness-card" aria-label="Agent readiness">
      <div className="brain-readiness-main">
        <div
          className={`brain-readiness-score${overallScore !== null ? "" : " brain-readiness-score--empty"}`}
        >
          <strong>
            {overallScore !== null ? `${overallScore} / 100` : "—"}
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

          {activeSnapshot?.summary && (
            <p className="brain-readiness-summary">{activeSnapshot.summary}</p>
          )}
          {!activeSnapshot && !loading && !isRunning && (
            <p className="brain-readiness-summary">
              No repo analysis yet. Run Analyze repo to score agent readiness and get improvement suggestions.
            </p>
          )}
          {!activeSnapshot && loading && (
            <p className="brain-readiness-summary" role="status">Loading agent readiness…</p>
          )}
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
          {activeFocusConceptId
            ? `Creating recommendation for ${formatConceptLabel(activeFocusConceptId)} with ${activeProviderLabel}…${elapsedSuffix}`
            : `Inspecting repository with ${activeProviderLabel}…${elapsedSuffix}`}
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

      {focusedNoopNotice && (
        <p className="brain-readiness-notice" role="status">
          {focusedNoopNotice}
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
              const linkedRecs = linkedRecommendationsByConcept?.get(conceptId) ?? [];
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
                    <div className="brain-breakdown-next-row">
                      <p className="brain-breakdown-next">
                        <strong>Next step:</strong> {rating.nextStep}
                      </p>
                      {onCreateRecommendationFromNextStep && (
                        <button
                          type="button"
                          className="brain-breakdown-action"
                          aria-label={`Create recommendation for ${formatConceptLabel(conceptId)}`}
                          disabled={!canAnalyze || isRunning}
                          onClick={() => onCreateRecommendationFromNextStep(activeSnapshot.id, conceptId)}
                        >
                          {isRunning
                            && activeFocusConceptId === conceptId
                            && (startingRun || run?.focusSnapshotId === activeSnapshot.id)
                            ? "Analyzing…"
                            : "Create recommendation"}
                        </button>
                      )}
                    </div>
                  )}
                  {linkedRecs.length > 0 && onOpenRecommendation && (
                    <div
                      className="brain-breakdown-links"
                      role="group"
                      aria-label={`Active recommendations for ${formatConceptLabel(conceptId)}`}
                    >
                      <span className="brain-breakdown-links-label">Active:</span>
                      {linkedRecs.map((rec) => {
                        const inProgress = rec.status !== "proposed";
                        return (
                          <button
                            key={rec.id}
                            type="button"
                            className={`brain-breakdown-rec-link${inProgress ? " brain-breakdown-rec-link--in-progress" : ""}`}
                            aria-label={`Open recommendation: ${rec.title}${inProgress ? " (in progress)" : ""}`}
                            title={`Open in Analysis: ${rec.title}`}
                            onClick={() => onOpenRecommendation(rec.id)}
                          >
                            <span className="brain-breakdown-rec-title">{rec.title}</span>
                            {inProgress && <span className="brain-breakdown-rec-status">In progress</span>}
                          </button>
                        );
                      })}
                    </div>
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
