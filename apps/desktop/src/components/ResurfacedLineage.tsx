import { useEffect, useState } from "react";
import { isUnverifiedAdvice, unverifiedAdviceWarning } from "../advice.ts";
import { getAdviceRecommendation as getTaskmasterRecommendation, type WorkflowRecommendation } from "../api.ts";
import { retainedCompletionEvidence, retainedResurfacingReasons } from "../taskmaster.ts";

export default function ResurfacedLineage({
  recommendation,
  refreshing,
  evidenceRevision,
}: Readonly<{
  recommendation: WorkflowRecommendation;
  refreshing: boolean;
  evidenceRevision: number;
}>) {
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
