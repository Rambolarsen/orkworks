// Independently defined renderer contract; Electron owns transport and credentials.
export type PrivacyRevision = number[];
export interface PrivacyGrantView {
  verifiedCodexVersion?: string;
  grantRevision: PrivacyRevision;
  workspace: string;
  purpose: "peon" | "taskmaster_manual" | "taskmaster_background";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: "local" | "external" | "unknown";
  context: "peon_terminal" | "session_observations" | "workflow" | "source_code";
  exclusions: string[];
  disclosureVersion: number;
}
export type PrivacyAuthorityView = { dispatchIntegration: "active" } & (
  { state: "stored"; revision: PrivacyRevision | null; locallyDenied: boolean; grants: PrivacyGrantView[] }
  | { state: "recovery-required"; pendingId: string }
  | { state: "corrupt"; recoveryToken: number[] }
);
export type PrivacyAuthorityMutation =
  | { action: "approvePeon"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "approveTaskmasterManual"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "approveTaskmasterBackground"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
  | { action: "revokeGrant"; expectedRevision: PrivacyRevision | null; grantRevision: PrivacyRevision }
  | { action: "revokeAll"; expectedRevision: PrivacyRevision | null }
  | { action: "recoverPending"; pendingId: string }
  | { action: "recoverCorrupt"; recoveryToken: number[] };

export interface PeonDisclosureContextLimits {
  outputPrefixMaxScalars: number;
  titleInstructionPrefixMaxScalars: number;
  titleRecentOutputSuffixMaxScalars: number;
  derivedPrReferenceMaxCount: number;
  derivedPrReferenceMaxDigits: number;
  derivedPrReferenceSource: {
    outputAndFinalScan: "full-available-terminal-output";
    title: "full-user-instruction";
  };
  titleIncludesContextualRefinementFlag: true;
}

export type CodexPolicy = "verified" | "exact";
export type AuthorizationStatus = "authorized" | "missing" | "changed" | "unavailable";

export interface PeonDisclosurePreview {
  authorization?: AuthorizationStatus;
  codexPolicy?: CodexPolicy;
  state: "preview-only";
  dispatchIntegration: "active";
  workspace: string;
  purpose: "peon";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
}

export interface PeonDisclosureReview {
  verifiedCodexVersion?: string;
  canTrustCodexUpdates?: true;
  state: "review-ready";
  dispatchIntegration: "active";
  workspace: string;
  purpose: "peon";
  provider: string;
  model: string;
  endpoint: string | null;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

export type TaskmasterReviewPurpose = "taskmaster_manual" | "taskmaster_background";

export interface TaskmasterOllamaContextLimits {
  maxWorkflowObservations: number;
  maxProposedRecommendations: number;
  includesRollupSnapshots: true;
  maxRollupInputBytes: number;
  repositoryFilesEnabled: boolean;
  maxFiles: number;
  maxSingleFileBytes: number;
  maxRangeBytes: number;
  maxRanges: number;
  maxTotalBytes: number;
  maxDepth: number;
  maxPaths: number;
  maxCatalogPaths: number;
  maxCatalogBytes: number;
}

export interface TaskmasterCliContextLimits {
  mode: "cli_read_only";
  reasoningEffort: string | null;
  maxWorkflowObservations: number;
  maxObservationDescriptionChars: number;
  maxObservationEvidenceChars: number;
  embeddedBrainPageBudgetBytes: number;
  maxBackgroundRunsPerDay: number;
  backgroundCooldownMinutes: number;
  cliDirectReadOnlyRepositoryInspection: true;
  sidecarFileCapsEnforced: false;
}

export type TaskmasterContextLimits = TaskmasterOllamaContextLimits | TaskmasterCliContextLimits;

export interface TaskmasterPurposeDisclosure {
  purpose: TaskmasterReviewPurpose;
  automatic: boolean;
  provider: string;
  model: string;
  endpoint: string | null;
  execution: "local" | "external" | "unknown";
  context: "session_observations" | "workflow" | "source_code";
  exclusions: string[];
  disclosureVersion: number;
  includesSignedReferenceKnowledge: true;
  existingWorkflowApprovalGatesRetained: true;
  contextLimits: TaskmasterContextLimits;
}

export interface TaskmasterDisclosurePreview {
  manualCodexPolicy?: CodexPolicy;
  backgroundCodexPolicy?: CodexPolicy;
  manualAuthorization?: AuthorizationStatus;
  backgroundAuthorization?: AuthorizationStatus;
  state: "preview-only";
  dispatchIntegration: "active";
  workspace: string;
  manual: TaskmasterPurposeDisclosure | null;
  background: TaskmasterPurposeDisclosure | null;
}

export interface TaskmasterDisclosureReview extends TaskmasterPurposeDisclosure {
  verifiedCodexVersion?: string;
  canTrustCodexUpdates?: true;
  state: "review-ready";
  dispatchIntegration: "active";
  workspace: string;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

export function permissionNotice(peon: PeonDisclosurePreview | null, taskmaster: TaskmasterDisclosurePreview | null): string | null {
  const needsReview = (state?: AuthorizationStatus) => state === "missing" || state === "changed";
  const names: string[] = [];
  if (needsReview(peon?.authorization)) names.push("Peon");
  if (taskmaster?.manual && needsReview(taskmaster.manualAuthorization)) names.push("Taskmaster on request");
  if (taskmaster?.background && needsReview(taskmaster.backgroundAuthorization)) names.push("automatic Taskmaster");
  if (!names.length) return null;
  const list = new Intl.ListFormat("en-GB").format(names);
  return `Provider approval needed for ${list}.`;
}

// Display only. Never retain a disclosure, review token, or authorization capability.
export interface TaskmasterCheck {
  checkedAt: Date;
  manual?: AuthorizationStatus;
  background?: AuthorizationStatus;
}

export function createTaskmasterHistory(workspace: string) {
  let last: TaskmasterCheck | null = null;
  return {
    get last() { return last; },
    record(preview: TaskmasterDisclosurePreview | null) {
      last = preview?.workspace === workspace && (preview.manualAuthorization || preview.backgroundAuthorization)
        ? { checkedAt: new Date(), manual: preview.manualAuthorization, background: preview.backgroundAuthorization }
        : null;
    },
  };
}

export type TaskmasterHistory = ReturnType<typeof createTaskmasterHistory>;
