// Fixed development examples only. Used only by the offline exercise and development trial.
import type { CompletionPacket, CompletionReviewOutcome, CompletionVerificationResult } from "../../src/api.ts";
import { completionPacket as base } from "./completionPacket.ts";

// Project one invented recommendation's ordered revisions. Taskmaster's
// fingerprint validation is assumed, not reproduced by this fixture.
export function project(history: CompletionPacket[]) {
  const labels = new Map<string, number>();
  return history.map(packet => {
    const {subject, provenance, verification, review, revision, sourceSessionId} = packet;
    const snapshot = subject.snapshotId;
    if (!labels.has(snapshot)) labels.set(snapshot, labels.size + 1);
    const usable = packet.schemaVersion === 1 && packet.evidenceVersion === 1
      && Number.isSafeInteger(revision) && revision > 0
      && sourceSessionId === base.sourceSessionId && provenance.sourceSessionId === sourceSessionId
      && subject.workspaceId === base.subject.workspaceId && provenance.workspaceId === subject.workspaceId
      && subject.attribution === "unambiguous" && snapshot.length > 0
      && provenance.workspaceSnapshotId === snapshot
      && packet.missingEvidence.length === 0 && packet.conflictingEvidence.length === 0
      && (!verification || verification.applicableRevision === snapshot);
    const independent = usable && review?.independent === true && review.applicableRevision === snapshot
      && review.reviewerSessionId.length > 0 && review.reviewerSessionId !== sourceSessionId;
    return {
      revision, snapshot: labels.get(snapshot)!, usable,
      result: usable && verification ? verification.result : null,
      review: independent ? review.outcome : null,
    };
  });
}

export function packet(result: CompletionVerificationResult, outcome?: CompletionReviewOutcome, revision = 1): CompletionPacket {
  const snapshot = `snapshot-${revision}`;
  return {
    ...base, revision,
    subject: {...base.subject, snapshotId: snapshot},
    provenance: {...base.provenance, workspaceSnapshotId: snapshot},
    verification: {...base.verification!, result, applicableRevision: snapshot},
    review: outcome ? {
      outcome, applicableRevision: snapshot, observedAt: "2026-09-24T10:02:00Z",
      reviewerSessionId: "reviewer", reviewerIdentity: "Fixture reviewer", independent: true,
    } : null,
    readiness: result !== "passed" ? "verification_needed"
      : outcome === "findings" ? "findings_need_fix" : outcome ? "ready_for_user_review" : "review_ready",
  };
}

export function examples() {
  const clean = packet("passed", "no_findings");
  const findings = packet("passed", "findings");
  const followUp = packet("passed", "no_findings", 2);
  const failed = packet("failed");
  return {
    before: [[clean], [findings], [findings, followUp], [failed], [failed], []].map(project),
    after: [[clean], [clean], [findings, followUp], [packet("not_run")], [], []].map(project),
  };
}
