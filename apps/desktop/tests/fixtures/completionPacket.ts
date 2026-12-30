import type { CompletionPacket } from "../../src/api.ts";

export const completionPacket: CompletionPacket = {
  schemaVersion: 1,
  evidenceVersion: 1,
  packetId: "packet-1",
  sourceSessionId: "session-source",
  observedAt: "2026-09-24T10:00:00Z",
  provenance: {
    sourceSessionId: "session-source",
    workspaceId: "workspace-1",
    workspaceSnapshotId: "snapshot-1",
    observedAt: "2026-09-24T10:00:00Z",
  },
  subject: {
    workspaceId: "workspace-1",
    scope: "src/taskmaster",
    snapshotId: "snapshot-1",
    attribution: "unambiguous",
    changedPaths: ["src/taskmaster/mod.rs"],
  },
  verification: {
    command: "cargo test",
    result: "passed",
    applicableRevision: "snapshot-1",
    observedAt: "2026-09-24T10:01:00Z",
  },
  review: null,
  missingEvidence: [],
  conflictingEvidence: [],
  action: { prompt: "Review", model: "review-model", scope: "src/taskmaster", role: "review" },
  readiness: "review_ready",
  revision: 1,
  evidenceFingerprint: "a".repeat(64),
  approval: null,
  supersedesPacketId: null,
  lineage: [],
  completionIdempotencyKey: null,
};
