import type { KnownSessionIds } from "../applicationShellHelpers.ts";
import { isUnverifiedAdvice } from "../advice.ts";
import type { CompletionPacket, WorkflowRecommendation } from "../api.ts";
import { formatRecommendationUpdateTime, readImprovementReference } from "../taskmaster.ts";
import { EvidenceSessionLink } from "./RecommendationEvidence";

interface OutcomeProps {
  recommendation: WorkflowRecommendation;
  knownSessionIds?: KnownSessionIds;
  onSelectSession?: (id: string) => void;
}

export function RecommendationOutcomeSummary({ recommendation }: { recommendation: WorkflowRecommendation }) {
  if (recommendation.status !== "completed") return null;
  return <p className="recommendation-outcome-summary">
    Completion recorded · {recommendation.type === "cleanup" ? "Per-entry outcomes unknown" : "Verification unknown"} · Effectiveness unknown
  </p>;
}

// A recorded packet belongs to the existing completed record only when its
// workspace, sole source, snapshot and lifecycle binding match. This is a
// presentation consistency check, not an independent validation of the receipt.
function packetIdentityMatches(packet: CompletionPacket, recommendation: WorkflowRecommendation): boolean {
  const reference = readImprovementReference(recommendation.assessment);
  const approval = packet.approval;
  return reference !== null && ![2, 3].includes(reference?.version ?? 0)
    && packet.schemaVersion === 1 && packet.evidenceVersion === 1
    && !!packet.subject && !!packet.provenance
    && packet.subject.workspaceId === recommendation.workspaceId
    && packet.provenance.workspaceId === recommendation.workspaceId
    && Boolean(packet.subject.snapshotId) && packet.provenance.workspaceSnapshotId === packet.subject.snapshotId
    && Boolean(packet.sourceSessionId) && packet.provenance.sourceSessionId === packet.sourceSessionId
    && Array.isArray(recommendation.sourceSessionIds) && recommendation.sourceSessionIds.length === 1
    && recommendation.sourceSessionIds[0] === packet.sourceSessionId
    && Number.isSafeInteger(packet.revision) && packet.revision > 0
    && typeof packet.evidenceFingerprint === "string" && /^[0-9a-f]{64}$/.test(packet.evidenceFingerprint)
    && !!approval && approval.revision === packet.revision && approval.evidenceFingerprint === packet.evidenceFingerprint
    && typeof approval.idempotencyKey === "string" && Boolean(approval.idempotencyKey)
    && packet.completionIdempotencyKey === approval.idempotencyKey;
}

function recordedCheck(packet: CompletionPacket, applicable: boolean): string {
  if (!packet.verification) return "Not recorded";
  if (!applicable) return "Applicability unknown";
  switch (packet.verification.result) {
    case "passed": return "Passed for the captured snapshot";
    case "failed": return "Failed for the captured snapshot";
    case "not_run": return "Not run for the captured snapshot";
    default: return "Unknown";
  }
}

function recordedIndependentReview(packet: CompletionPacket, applicable: boolean): string {
  if (!packet.review) return "Not recorded";
  if (!applicable) return "Applicability unknown";
  switch (packet.review.outcome) {
    case "no_findings": return "No findings for the captured snapshot";
    case "findings": return "Findings for the captured snapshot";
    default: return "Unknown";
  }
}

function PacketOutcomeFacts({ packet, recommendation }: { packet: CompletionPacket; recommendation: WorkflowRecommendation }) {
  const identityMatches = packetIdentityMatches(packet, recommendation);
  const missing = Array.isArray(packet.missingEvidence) ? packet.missingEvidence : null;
  const conflicting = Array.isArray(packet.conflictingEvidence) ? packet.conflictingEvidence : null;
  const completeEvidence = identityMatches && packet.subject.attribution === "unambiguous"
    && missing?.length === 0 && conflicting?.length === 0;
  const check = packet.verification;
  const review = packet.review;
  const checkApplicable = completeEvidence && !!check && check.applicableRevision === packet.subject.snapshotId
    && ["passed", "failed", "not_run"].includes(check.result);
  const reviewApplicable = completeEvidence && !!review && review.applicableRevision === packet.subject.snapshotId
    && review.independent && Boolean(review.reviewerSessionId) && review.reviewerSessionId !== packet.sourceSessionId
    && ["no_findings", "findings"].includes(review.outcome);
  const gaps = identityMatches ? [...(missing ?? []), ...(conflicting ?? [])] : [];
  return <>
    <div><dt>Recorded snapshot check</dt><dd>{recordedCheck(packet, checkApplicable)}</dd></div>
    {checkApplicable && check && <>
      <div><dt>Recorded check command</dt><dd>{check.command || "Unknown"}</dd></div>
      <div><dt>Check observed</dt><dd>{formatRecommendationUpdateTime(check.observedAt)}</dd></div>
    </>}
    <div><dt>Independent review</dt><dd>{recordedIndependentReview(packet, reviewApplicable)}</dd></div>
    {reviewApplicable && review && <>
      <div><dt>Recorded reviewer</dt><dd>{review.reviewerIdentity || "Unknown"} · session {review.reviewerSessionId}</dd></div>
      <div><dt>Review observed</dt><dd>{formatRecommendationUpdateTime(review.observedAt)}</dd></div>
    </>}
    <div><dt>Packet snapshot</dt><dd>{identityMatches ? `${packet.subject.snapshotId} · revision ${packet.revision}` : "Unknown"}</dd></div>
    {identityMatches && <div><dt>Packet source</dt><dd>{packet.sourceSessionId} · observed {formatRecommendationUpdateTime(packet.observedAt)}</dd></div>}
    {gaps.length > 0 && <div><dt>Recorded packet evidence gaps</dt><dd><ul>{gaps.map((issue, index) =>
      <li key={index}>{issue?.kind ?? "Unknown"}: {issue?.detail ?? "Details unavailable"}</li>)}</ul></dd></div>}
  </>;
}

export function RecommendationOutcomeDetails({ recommendation, knownSessionIds, onSelectSession }: OutcomeProps) {
  if (recommendation.status !== "completed") return null;
  const cleanup = recommendation.type === "cleanup";
  const redacted = recommendation.assessment?.accessRedacted === true;
  const packet = recommendation.completionPacket;
  return <section className="recommendation-outcome-details" aria-label="Recorded outcome">
    <h4>Recorded outcome</h4>
    <dl className="recommendation-outcome-facts">
      <div><dt>Completion record update</dt><dd>{formatRecommendationUpdateTime(recommendation.updatedAt)}</dd></div>
      {cleanup ? <>
        <div><dt>Cleanup outcome</dt><dd>Recorded complete</dd></div>
        <div><dt>Per-entry outcomes</dt><dd>Unknown</dd></div>
      </> : <>
        <div><dt>Handling session</dt><dd>
          <EvidenceSessionLink sessionId={recommendation.targetSessionId ?? ""} label="Handling session"
            knownSessionIds={knownSessionIds} onSelectSession={onSelectSession} />
        </dd></div>
        <div><dt>Completion verification</dt><dd>Unknown — completed status alone is not independent verification.</dd></div>
        {isUnverifiedAdvice(recommendation) && <div><dt>Advice verification</dt><dd>Unverified</dd></div>}
        {redacted
          ? <div><dt>Recorded packet evidence</dt><dd>Unavailable — Evidence access changed.</dd></div>
          : packet
            ? <PacketOutcomeFacts packet={packet} recommendation={recommendation} />
            : <div><dt>Recorded packet evidence</dt><dd>No completion packet retained.</dd></div>}
      </>}
      <div><dt>Effectiveness</dt><dd>Unknown — completion does not establish a measured improvement.</dd></div>
    </dl>
    {cleanup
      ? <p>{recommendation.audit
        ? "The retained audit lists flagged proposals, not applied dismissals. "
        : "Audit details unavailable. "}Per-entry outcomes unknown; changed entries may have been skipped.</p>
      : <>
        {!redacted && <p>The completion report may appear in the handling session’s Activity checkpoints if retained. The recommendation record does not contain the report text.</p>}
        {packet && !redacted && <p>Packet checks and review describe the captured snapshot only, not verification of later completed work.</p>}
        <p>The cited observations and expected benefit describe recommendation evidence, not its later effect.</p>
      </>}
    <p>Use Agent readiness History to compare compatible saved assessments. A later change or absence of observations is not attributed to this completion.</p>
  </section>;
}
