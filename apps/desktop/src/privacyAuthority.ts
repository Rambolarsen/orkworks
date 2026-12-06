// Independently defined renderer contract; Electron owns transport and credentials.
export type PrivacyRevision = number[];
export interface PrivacyGrantView {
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
export type PrivacyAuthorityView = { dispatchIntegration: "not-integrated" } & (
  { state: "stored"; revision: PrivacyRevision | null; locallyDenied: boolean; grants: PrivacyGrantView[] }
  | { state: "recovery-required"; pendingId: string }
  | { state: "corrupt"; recoveryToken: number[] }
);
export type PrivacyAuthorityMutation =
  | { action: "approvePeon"; expectedRevision: PrivacyRevision | null; reviewToken: number[] }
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

export interface PeonDisclosurePreview {
  state: "preview-only";
  dispatchIntegration: "not-integrated";
  workspace: string;
  purpose: "peon";
  provider: "ollama";
  model: string;
  endpoint: string;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
}

export interface PeonDisclosureReview {
  state: "review-ready";
  dispatchIntegration: "not-integrated";
  workspace: string;
  purpose: "peon";
  provider: "ollama";
  model: string;
  endpoint: string;
  execution: "local" | "external" | "unknown";
  automatic: true;
  context: "peon_terminal";
  disclosureVersion: number;
  terminalMayContainPrivateContent: true;
  contextLimits: PeonDisclosureContextLimits;
  expectedRevision: PrivacyRevision | null;
  reviewToken: number[];
}
