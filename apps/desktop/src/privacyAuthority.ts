// Independently defined renderer contract; Electron owns transport and credentials.
export type PrivacyRevision = number[];
export interface PrivacyGrantView {
  verifiedCodexVersion?: string;
  verifiedClaudeVersion?: string;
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

export type UpdateRequest = boolean | "claude-code";
export type UpdatePolicy = "verified" | "exact";
export type AuthorizationStatus = "authorized" | "missing" | "changed" | "unavailable" | "verification_failed";

export interface PeonDisclosurePreview {
  authorization?: AuthorizationStatus;
  codexPolicy?: UpdatePolicy;
  claudePolicy?: UpdatePolicy;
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
  verifiedClaudeVersion?: string;
  canTrustCodexUpdates?: true;
  canTrustClaudeUpdates?: true;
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
  manualCodexPolicy?: UpdatePolicy;
  manualClaudePolicy?: UpdatePolicy;
  backgroundCodexPolicy?: UpdatePolicy;
  backgroundClaudePolicy?: UpdatePolicy;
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
  verifiedClaudeVersion?: string;
  canTrustCodexUpdates?: true;
  canTrustClaudeUpdates?: true;
  state: "review-ready";
  dispatchIntegration: "active";
  workspace: string;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}

export function permissionNotice(peon: PeonDisclosurePreview | null, taskmaster: TaskmasterDisclosurePreview | null): string | null {
  const missing: string[] = [];
  const failed: string[] = [];
  function collect(name: string, state?: AuthorizationStatus) {
    if (state === "missing" || state === "changed") missing.push(name);
    if (state === "verification_failed") failed.push(name);
  }
  collect("Peon", peon?.authorization);
  if (taskmaster?.manual) collect("Taskmaster on request", taskmaster.manualAuthorization);
  if (taskmaster?.background) collect("automatic Taskmaster", taskmaster.backgroundAuthorization);
  const format = new Intl.ListFormat("en-GB");
  const messages: string[] = [];
  if (missing.length) messages.push(`Provider approval needed for ${format.format(missing)}.`);
  if (failed.length) messages.push(`Could not verify Claude Code updates for ${format.format(failed)}.`);
  return messages.join(" ") || null;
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
