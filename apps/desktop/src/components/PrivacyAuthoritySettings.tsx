import { RefreshCw } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { SessionInfo } from "../api";
import type { PeonAppliedState } from "../providerTypes";
import { renderPeonHealth } from "./PeonHealth";
import type {
  AuthorizationStatus,
  UpdatePolicy,
  UpdateRequest,
  PeonDisclosurePreview,
  PeonDisclosureReview,
  PrivacyAuthorityMutation,
  PrivacyAuthorityView,
  PrivacyGrantView,
  TaskmasterCheck,
  TaskmasterHistory,
  TaskmasterCliContextLimits,
  TaskmasterDisclosurePreview,
  TaskmasterDisclosureReview,
  TaskmasterOllamaContextLimits,
  TaskmasterPurposeDisclosure,
  TaskmasterReviewPurpose,
} from "../privacyAuthority";

const purposes: Record<PrivacyGrantView["purpose"], string> = {
  peon: "Peon automatic observation",
  taskmaster_manual: "Taskmaster explicit analysis",
  taskmaster_background: "Taskmaster automatic analysis",
};
const contexts: Record<PrivacyGrantView["context"], string> = {
  peon_terminal: "Recent terminal output and user input for status, summaries, observations and titles",
  session_observations: "Session observations",
  workflow: "Workflow context",
  source_code: "Relevant source code",
};
const execution: Record<PrivacyGrantView["execution"], string> = {
  local: "Local execution recorded", external: "External execution recorded", unknown: "Unknown execution location",
};
const permissionLabels = {
  authorized: "Authorized",
  changed: "Review changed setup",
  verification_failed: "Cannot verify Claude Code. Check Homebrew and refresh permissions, or review the current path only.",
  missing: "Approval needed",
  unavailable: "Cannot verify permission",
  checking: "Checking…",
  restoring: "Restoring Peon configuration…",
  unapplied: "No provider applied",
} as const;

type PermissionLineState = keyof typeof permissionLabels;

function peonPreviewFailureMessage(err: unknown): string {
  const detail = err instanceof Error ? err.message : "";
  if (detail.includes("(409)")) {
    return "Peon route changed while reading the preview. Refresh Peon preview to inspect the current disclosure.";
  }
  if (detail.includes("(503)")) {
    return "No qualified Peon route preview is available for the current workspace. Configure and apply a direct Ollama route without a proxy or an available CLI Peon provider to preview what automatic observation would send.";
  }
  return "Peon disclosure preview is currently unavailable. Refresh Peon preview to retry.";
}

function peonReviewFailureMessage(err: unknown): string {
  const detail = err instanceof Error ? err.message : "";
  if (detail.includes("(409)")) {
    return "Peon route or stored authority changed, or authority requires recovery. Refresh and start a new review.";
  }
  if (detail.includes("(503)")) {
    return "Peon approval is unavailable for the current workspace. Configure and apply a direct Ollama route without a proxy or an available CLI Peon provider, and resolve any local denial, before starting a review.";
  }
  return "Peon disclosure review is currently unavailable. Retry when ready.";
}

function taskmasterPreviewFailureMessage(err: unknown): string {
  const detail = err instanceof Error ? err.message : "";
  if (detail.includes("(409)")) {
    return "Taskmaster route changed while reading the preview. Retry to inspect the current disclosure.";
  }
  if (detail.includes("(503)")) {
    return "No qualified Taskmaster route preview is available for the current workspace. Configure Codex, Claude Code, or a direct Ollama Taskmaster route without a proxy to preview what Taskmaster analysis would send.";
  }
  return "Taskmaster permission check did not finish. This check only reads saved approvals.";
}

function taskmasterReviewFailureMessage(err: unknown): string {
  const detail = err instanceof Error ? err.message : "";
  if (detail.includes("(409)")) {
    return "Taskmaster route or stored authority changed, or authority requires recovery. Refresh and start a new Taskmaster review.";
  }
  if (detail.includes("(503)")) {
    return "Taskmaster approval is unavailable for this purpose in the current workspace. Verify Codex, Claude Code, or a direct Ollama Taskmaster route without a proxy (and enable background analysis for automatic analysis), and resolve any local denial, before starting a review.";
  }
  return "Taskmaster disclosure review is currently unavailable. Retry when ready.";
}

function authorityMutationSuccessMessage(action: PrivacyAuthorityMutation["action"]): string {
  if (action === "approvePeon") {
    return "Peon authorization stored for the reviewed disclosure. Peon automatic observation is now authorized for this workspace until revoked or the route changes.";
  }
  if (action === "approveTaskmasterManual") {
    return "Taskmaster explicit analysis authorization stored for the reviewed disclosure for this workspace.";
  }
  if (action === "approveTaskmasterBackground") {
    return "Taskmaster automatic analysis authorization stored for the reviewed disclosure for this workspace.";
  }
  return "Stored provider authorization updated immediately.";
}

function authorityMutationErrorMessage(request?: PrivacyAuthorityMutation): string {
  if (!request) {
    return "Stored authorizations unavailable. Refresh to retry.";
  }
  if (request.action === "approvePeon") {
    return "Peon authorization was not confirmed. Refresh and start a new Peon disclosure review before retrying.";
  }
  if (request.action === "approveTaskmasterManual" || request.action === "approveTaskmasterBackground") {
    return "Taskmaster authorization was not confirmed. Refresh and start a new Taskmaster disclosure review before retrying.";
  }
  return "Stored authority update not confirmed. Refresh before retrying.";
}

function resolvePermissionLineState(
  busy: boolean,
  loading: boolean,
  blocked: boolean,
  status: AuthorizationStatus | undefined,
): PermissionLineState {
  if (busy || loading) return "checking";
  if (blocked) return "unavailable";
  return status ?? "unavailable";
}

function renderExclusionList(exclusions: string[]) {
  if (!exclusions.length) return "None recorded";
  const seen = new Map<string, number>();
  return <ul>{exclusions.map((path) => {
    const occurrence = seen.get(path) ?? 0;
    seen.set(path, occurrence + 1);
    return <li key={`${path}#${occurrence}`}>{path}</li>;
  })}</ul>;
}

function formatOllamaRepoFileLimits(ollamaLimits: TaskmasterOllamaContextLimits): string {
  if (!ollamaLimits.repositoryFilesEnabled) {
    return "Repository files disabled (0 files, 0 bytes).";
  }
  const catalogCopy = ollamaLimits.maxCatalogPaths > 0
    ? `; path catalog up to ${ollamaLimits.maxCatalogPaths} paths (${ollamaLimits.maxCatalogBytes} bytes)`
    : "; no path catalog";
  return `Up to ${ollamaLimits.maxFiles} files, ${ollamaLimits.maxSingleFileBytes} bytes per file (${ollamaLimits.maxRanges} ranges of up to ${ollamaLimits.maxRangeBytes} bytes), ${ollamaLimits.maxTotalBytes} total bytes, depth ${ollamaLimits.maxDepth}, ${ollamaLimits.maxPaths} traversed paths${catalogCopy}.`;
}

function renderTaskmasterCliLimits(cliLimits: TaskmasterCliContextLimits, automatic: boolean) {
  return <>
    <div><dt>Repository inspection</dt><dd>Read-only direct workspace inspection by CLI tool (no sidecar file/byte caps or path-exclusion filtering; CLI follows its own read-only sandbox/tool rules).</dd></div>
    <div><dt>Workspace observations &amp; Brain knowledge</dt><dd>Up to {cliLimits.maxWorkflowObservations} recent workflow observations ({cliLimits.maxObservationDescriptionChars} chars description / {cliLimits.maxObservationEvidenceChars} chars evidence each) and verified signed Brain reference pages (up to {cliLimits.embeddedBrainPageBudgetBytes} bytes embedded, remainder read-only).</dd></div>
    {automatic && <div><dt>Background cadence</dt><dd>Automatic background runs on workspace open or Git HEAD change, capped at {cliLimits.maxBackgroundRunsPerDay} runs/day with {cliLimits.backgroundCooldownMinutes}-minute workspace cooldown.</dd></div>}
  </>;
}

function renderTaskmasterOllamaLimits(ollamaLimits: TaskmasterOllamaContextLimits, exclusions: string[]) {
  return <>
    <div><dt>Excluded paths</dt><dd>{renderExclusionList(exclusions)}</dd></div>
    <div><dt>Workspace observation &amp; recommendation limits</dt><dd>Up to {ollamaLimits.maxWorkflowObservations} workflow observations, up to {ollamaLimits.maxProposedRecommendations} proposed recommendations, and rollup snapshots up to {ollamaLimits.maxRollupInputBytes} bytes.</dd></div>
    <div><dt>Repository file limits</dt><dd>{formatOllamaRepoFileLimits(ollamaLimits)}</dd></div>
  </>;
}

function renderTaskmasterDisclosureFacts(disclosure: TaskmasterPurposeDisclosure, workspace: string) {
  const limits = disclosure.contextLimits;
  const cliLimits = "mode" in limits && limits.mode === "cli_read_only" ? limits : null;
  const ollamaLimits = "mode" in limits ? null : limits;
  let limitsRows = null;
  if (cliLimits) {
    limitsRows = renderTaskmasterCliLimits(cliLimits, disclosure.automatic);
  } else if (ollamaLimits) {
    limitsRows = renderTaskmasterOllamaLimits(ollamaLimits, disclosure.exclusions);
  }
  return <dl className="recommendation-facts" style={{ overflowWrap: "anywhere" }}>
    <div><dt>Workspace</dt><dd>{workspace}</dd></div>
    <div><dt>Purpose</dt><dd>{purposes[disclosure.purpose]}</dd></div>
    <div><dt>Trigger</dt><dd>{disclosure.automatic ? "Automatic background evaluation" : "Explicit user-triggered analysis"}</dd></div>
    <div><dt>Provider / model</dt><dd>{disclosure.provider} / {disclosure.model}</dd></div>
    <div><dt>Configured endpoint</dt><dd>{disclosure.endpoint ?? "Managed by CLI tool (no direct URL)"}</dd></div>
    {cliLimits && <div><dt>Reasoning effort</dt><dd>{cliLimits.reasoningEffort ?? "Provider default"}</dd></div>}
    <div><dt>Execution</dt><dd>{execution[disclosure.execution]}</dd></div>
    <div><dt>Content scope</dt><dd>{contexts[disclosure.context]}</dd></div>
    {limitsRows}
    <div><dt>Reference knowledge &amp; gates</dt><dd>Includes signed reference knowledge; existing workflow approval gates are retained.</dd></div>
    <div><dt>Disclosure version</dt><dd>{disclosure.disclosureVersion}</dd></div>
  </dl>;
}

function renderPeonDisclosureFacts(disclosure: PeonDisclosurePreview | PeonDisclosureReview) {
  return <dl className="recommendation-facts" style={{ overflowWrap: "anywhere" }}>
    <div><dt>Workspace</dt><dd>{disclosure.workspace}</dd></div>
    <div><dt>Purpose</dt><dd>{purposes[disclosure.purpose]}</dd></div>
    <div><dt>Provider / model</dt><dd>{disclosure.provider} / {disclosure.model}</dd></div>
    <div><dt>Configured endpoint</dt><dd>{disclosure.endpoint ?? "Managed by CLI tool (no direct URL)"}</dd></div>
    <div><dt>Execution</dt><dd>{execution[disclosure.execution]}</dd></div>
    <div><dt>Content scope</dt><dd>{contexts[disclosure.context]}. Terminal text and typed/pasted input may contain private content; OrkWorks does not promise secret detection.</dd></div>
    <div><dt>Outgoing text limits</dt><dd>Output/final-scan prefix: up to {disclosure.contextLimits.outputPrefixMaxScalars} Unicode scalars; title instruction prefix: up to {disclosure.contextLimits.titleInstructionPrefixMaxScalars} Unicode scalars; title recent-output suffix: up to {disclosure.contextLimits.titleRecentOutputSuffixMaxScalars} Unicode scalars (includes contextual refinement flag).</dd></div>
    <div><dt>Derived PR references</dt><dd>Up to {disclosure.contextLimits.derivedPrReferenceMaxCount} distinct positive IDs (up to {disclosure.contextLimits.derivedPrReferenceMaxDigits} digits each), scanned from full available terminal output (output/final scan) and full user instruction (title).</dd></div>
    <div><dt>Disclosure version</dt><dd>{disclosure.disclosureVersion}</dd></div>
  </dl>;
}

type PermissionLineProps = Readonly<{
  view: PrivacyAuthorityView | null;
  busy: boolean;
  route: { provider: string; model: string } | null | undefined;
  status: AuthorizationStatus | undefined;
  policy?: UpdatePolicy;
  loading: boolean;
  recovery: boolean;
  label?: string;
  configuration?: "restoring" | "unapplied";
}>;

function renderPermissionLine({ view, busy, route, status, policy, loading, recovery, label, configuration }: PermissionLineProps) {
  const product = route?.provider === "claude-code" ? "Claude Code" : "Codex";
  const blocked = recovery || view?.state !== "stored" || view.locallyDenied;
  const state = configuration ?? resolvePermissionLineState(busy, loading, blocked, status);
  return <div className="permission-line">
    {label ? <strong>{label}</strong> : <h4 id="peon-consent-review-heading">Peon</h4>}
    <strong role="status" data-state={state}>{permissionLabels[state]}</strong>
    {!label && <span className="permission-caption">Automatic observation</span>}
    {route && <span className="permission-route">{route.provider} / <code>{route.model}</code></span>}
    {state === "authorized" && policy && <span className="permission-policy">
      {policy === "verified" ? `Verified ${product} updates enabled` : `Current ${product} path only`}
    </span>}
  </div>;
}

type AuthorityRecoveryBannerProps = Readonly<{
  view: PrivacyAuthorityView | null;
  busy: boolean;
  onUpdate: (request?: PrivacyAuthorityMutation) => void;
}>;

function renderAuthorityRecoveryBanner({ view, busy, onUpdate }: AuthorityRecoveryBannerProps) {
  if (view?.state === "stored") {
    return view.locallyDenied
      ? <p role="alert">The authority owner has a pending local denial. Refresh, then retry the same failed revocation or explicitly revoke all stored grants.</p>
      : null;
  }
  if (view?.state !== "recovery-required" && view?.state !== "corrupt") {
    return null;
  }
  const recoverRequest: PrivacyAuthorityMutation = view.state === "corrupt"
    ? { action: "recoverCorrupt", recoveryToken: view.recoveryToken }
    : { action: "recoverPending", pendingId: view.pendingId };
  return <>
    <p role="alert">{view.state === "corrupt" ? "Stored authority is corrupt." : "Stored authority requires recovery."} Recovery replaces the authority document with an empty document for all workspaces. Existing grants will not be restored.</p>
    <button type="button" disabled={busy} onClick={() => onUpdate(recoverRequest)}>Recover with no grants</button>
  </>;
}

type PeonConsentFieldsetProps = Readonly<{
  peonRestoring: boolean;
  sessions: readonly SessionInfo[] | null;
  appliedPeon: PeonAppliedState | null;
  view: PrivacyAuthorityView | null;
  busy: boolean;
  preview: PeonDisclosurePreview | null;
  previewBusy: boolean;
  previewError: string | null;
  review: PeonDisclosureReview | null;
  reviewBusy: boolean;
  reviewError: string | null;
  settingsRecoveryRequired: boolean;
  canStartPeonReview: boolean;
  onApprove: (request: PrivacyAuthorityMutation) => void;
  onClearReview: () => void;
  onStartReview: (updates?: UpdateRequest) => void;
}>;

function updateChoice(review: PeonDisclosureReview | TaskmasterDisclosureReview, disabled: boolean, change: (checked: UpdateRequest) => void) {
  const claude = review.provider === "claude-code";
  const release = claude ? review.verifiedClaudeVersion : review.verifiedCodexVersion;
  const publisher = claude ? "Anthropic Claude Code" : "OpenAI Codex";
  if (!review.canTrustCodexUpdates && !review.canTrustClaudeUpdates && !release) return null;
  return <div className="settings-section-copy">
    <label><input type="checkbox" checked={!!release} disabled={disabled}
      onChange={event => change(event.currentTarget.checked && claude ? "claude-code" : event.currentTarget.checked)} /> Trust verified {claude ? "Claude Code" : "Codex"} updates</label>
    <p>{release
      ? `Verified ${publisher} ${release}. This permission covers newer verified Homebrew releases for this workspace and purpose. OrkWorks periodically checks the signed list on GitHub while this permission is active. Revoke or replace all update permissions before downgrading OrkWorks. Older builds cannot read them.`
      : `New reviews start unchecked. Select this to keep approval across verified ${publisher} upgrades. Checking this downloads the signed release list from GitHub and starts a fresh review. Confirming unchecked replaces any existing approval for this use with one for the current path only.`}</p>
    {disabled && <p role="status">Preparing a new review…</p>}
  </div>;
}

function renderPeonConsentFieldset({
  sessions, appliedPeon, peonRestoring, view, busy, preview, previewBusy, previewError, review, reviewBusy, reviewError,
  settingsRecoveryRequired, canStartPeonReview, onApprove, onClearReview, onStartReview,
}: PeonConsentFieldsetProps) {
  const currentRoute = preview ?? (appliedPeon?.provider
    ? { provider: appliedPeon.provider, model: appliedPeon.model ?? "Default model" }
    : null);
  const configuration = currentRoute || settingsRecoveryRequired ? undefined
    : peonRestoring ? "restoring" : appliedPeon?.provider === null ? "unapplied" : undefined;
  return <fieldset className="permission-card" aria-labelledby="peon-consent-review-heading">
    {renderPermissionLine({ view, busy, configuration, route: currentRoute, status: preview?.authorization, policy: preview?.codexPolicy ?? preview?.claudePolicy, loading: previewBusy, recovery: settingsRecoveryRequired })}
    {renderPeonHealth(sessions)}
    {configuration === "unapplied" && <p>Choose a Peon provider below and click Apply.</p>}
    {!configuration && previewError && <p role="status">{previewError}</p>}
    {review ? <>
      <p className="settings-section-copy">Check the workspace and data below. Approving authorizes Peon automatic observation for this workspace only until revoked or the route changes.</p>
      {renderPeonDisclosureFacts(review)}
      {updateChoice(review, busy || reviewBusy, onStartReview)}
      <button type="button" disabled={busy || reviewBusy || settingsRecoveryRequired} onClick={() => onApprove({ action: "approvePeon", expectedRevision: review.expectedRevision, reviewToken: review.reviewToken })}>Confirm Peon approval</button>
      <button type="button" disabled={busy} onClick={onClearReview}>Cancel review</button>
    </> : <>
      {reviewError && <p role="alert">{reviewError}</p>}
      <button className="permission-review" type="button" disabled={!!configuration || !canStartPeonReview} onClick={() => onStartReview()}>{reviewBusy ? "Preparing Peon review…" : preview?.authorization === "authorized" ? "Review disclosure" : "Review Peon disclosure for approval"}</button>
    </>}
  </fieldset>;
}

const historicalLabels: Record<AuthorizationStatus, string> = {
  authorized: "Previously authorized",
  missing: "Previously needed approval",
  changed: "Previously required review",
  unavailable: "Previously unavailable",
  verification_failed: "Claude Code verification previously failed",
};

function previousPermission(label: string, status?: AuthorizationStatus) {
  return <div className="permission-line">
    <strong>{label}</strong>
    <span>{status ? historicalLabels[status] : "No previous result"}</span>
  </div>;
}

type TaskmasterConsentFieldsetProps = Readonly<{
  previous: TaskmasterCheck | null;
  view: PrivacyAuthorityView | null;
  busy: boolean;
  tmPreview: TaskmasterDisclosurePreview | null;
  tmPreviewBusy: boolean;
  tmPreviewError: string | null;
  onRetryPreview: () => void;
  tmReview: TaskmasterDisclosureReview | null;
  tmReviewBusy: boolean;
  tmReviewError: string | null;
  canStartTaskmasterReview: boolean;
  onApprove: (request: PrivacyAuthorityMutation) => void;
  onClearReview: () => void;
  onStartReview: (purpose: TaskmasterReviewPurpose, updates?: UpdateRequest) => void;
}>;

function renderTaskmasterConsentFieldset({
  previous, view, busy, tmPreview, tmPreviewBusy, tmPreviewError, tmReview, tmReviewBusy, tmReviewError,
  canStartTaskmasterReview, onApprove, onClearReview, onStartReview, onRetryPreview,
}: TaskmasterConsentFieldsetProps) {
  const isBackgroundReview = tmReview?.purpose === "taskmaster_background";
  return <fieldset className="permission-card" aria-labelledby="taskmaster-consent-review-heading">
    <h4 id="taskmaster-consent-review-heading">Taskmaster</h4>
    {tmReview ? <>
      <p className="settings-section-copy">Check the workspace and data below. Approving authorizes this single Taskmaster purpose for this workspace only until revoked or the route or settings change.</p>
      {renderTaskmasterDisclosureFacts(tmReview, tmReview.workspace)}
      {updateChoice(tmReview, busy || tmReviewBusy, checked => onStartReview(tmReview.purpose, checked))}
      <button
        type="button"
        disabled={busy || tmReviewBusy}
        onClick={() => onApprove({
          action: isBackgroundReview ? "approveTaskmasterBackground" : "approveTaskmasterManual",
          expectedRevision: tmReview.expectedRevision,
          reviewToken: tmReview.reviewToken,
        })}
      >
        {isBackgroundReview
          ? "Confirm Taskmaster automatic analysis approval"
          : "Confirm Taskmaster explicit analysis approval"}
      </button>
      <button type="button" disabled={busy} onClick={onClearReview}>Cancel Taskmaster review</button>
    </> : <>
      {tmPreviewError && <>
        <p role="status">{tmPreviewError}</p>
        <button type="button" disabled={busy || tmPreviewBusy || tmReviewBusy} onClick={onRetryPreview}>Retry Taskmaster check</button>
      </>}
      {previous && <p role="status" className="settings-section-copy">
        Last checked {previous.checkedAt.toLocaleString()}. Refreshing permissions in the background…
      </p>}
      {previous ? previousPermission("On request", previous.manual) :
        renderPermissionLine({ view, busy, route: tmPreview?.manual, status: tmPreview?.manualAuthorization, policy: tmPreview?.manualCodexPolicy ?? tmPreview?.manualClaudePolicy, loading: tmPreviewBusy, recovery: false, label: "On request" })}
      {tmReviewError && <p role="alert">{tmReviewError}</p>}
      <button className="permission-review" type="button" disabled={!canStartTaskmasterReview} onClick={() => onStartReview("taskmaster_manual")}>{tmReviewBusy ? "Preparing Taskmaster review…" : "Review Taskmaster explicit analysis"}</button>
      {previous ? previousPermission("Automatic", previous.background) : tmPreview && !tmPreview.background ? <p>Automatic analysis is off.</p> :
        renderPermissionLine({ view, busy, route: tmPreview?.background, status: tmPreview?.backgroundAuthorization, policy: tmPreview?.backgroundCodexPolicy ?? tmPreview?.backgroundClaudePolicy, loading: tmPreviewBusy, recovery: false, label: "Automatic" })}
      <button className="permission-review" type="button" disabled={!canStartTaskmasterReview || (!!tmPreview && !tmPreview.background)} onClick={() => onStartReview("taskmaster_background")}>{tmReviewBusy ? "Preparing Taskmaster review…" : "Review Taskmaster automatic analysis"}</button>
    </>}
  </fieldset>;
}

type StoredGrantsDetailsProps = Readonly<{
  view: Extract<PrivacyAuthorityView, { state: "stored" }>;
  busy: boolean;
  onUpdate: (request: PrivacyAuthorityMutation) => void;
}>;

function renderStoredGrantsDetails({ view, busy, onUpdate }: StoredGrantsDetailsProps) {
  return <details open={view.locallyDenied || undefined}>
    <summary>Stored provider authorizations across all workspaces ({view.grants.length})</summary>
    <p>These include older setups. Revoking stops future sends immediately and discards in-flight results, but cannot recall data already sent.</p>
    {view.grants.length === 0 && <p>No stored grants.</p>}
    {view.grants.map(grant => <fieldset key={grant.grantRevision.join("-")}>
      <legend>{purposes[grant.purpose]}</legend>
      <dl className="recommendation-facts" style={{ overflowWrap: "anywhere" }}>
        <div><dt>Workspace</dt><dd>{grant.workspace}</dd></div>
        <div><dt>Provider / model</dt><dd>{grant.provider} / {grant.model}</dd></div>
        <div><dt>Configured endpoint</dt><dd>{grant.endpoint ?? "Managed by CLI tool (no direct URL)"}</dd></div>
        <div><dt>Execution</dt><dd>{execution[grant.execution]}</dd></div>
        <div><dt>Content scope</dt><dd>{contexts[grant.context]}</dd></div>
        <div><dt>Excluded paths</dt><dd>{renderExclusionList(grant.exclusions)}</dd></div>
        {(grant.verifiedCodexVersion || grant.verifiedClaudeVersion) && <div><dt>Verified {grant.verifiedClaudeVersion ? "Anthropic Claude Code" : "OpenAI Codex"} updates</dt><dd>Newest accepted release {grant.verifiedClaudeVersion ?? grant.verifiedCodexVersion}. Revoke or replace with an exact review before downgrading OrkWorks.</dd></div>}
        <div><dt>Disclosure version</dt><dd>{grant.disclosureVersion}</dd></div>
      </dl>
      <button type="button" aria-label={`Revoke stored grant: ${purposes[grant.purpose]} for ${grant.workspace}`} disabled={busy} onClick={() => onUpdate({ action: "revokeGrant", expectedRevision: view.revision, grantRevision: grant.grantRevision })}>Revoke stored grant</button>
    </fieldset>)}
    <button type="button" disabled={busy || (!view.grants.length && !view.locallyDenied)} onClick={() => onUpdate({ action: "revokeAll", expectedRevision: view.revision })}>Revoke all stored grants across workspaces</button>
  </details>;
}

type PrivacyAuthoritySettingsProps = Readonly<{
  peonRestoring?: boolean;
  taskmasterHistory?: TaskmasterHistory;
  settingsRecoveryRequired?: boolean;
  sessions: readonly SessionInfo[] | null;
  appliedPeon: PeonAppliedState | null;
}>;

export default function PrivacyAuthoritySettings({ taskmasterHistory, peonRestoring = false, settingsRecoveryRequired = false, sessions, appliedPeon }: PrivacyAuthoritySettingsProps) {
  const [view, setView] = useState<PrivacyAuthorityView | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [preview, setPreview] = useState<PeonDisclosurePreview | null>(null);
  const [previewBusy, setPreviewBusy] = useState(true);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [review, setReview] = useState<PeonDisclosureReview | null>(null);
  const [reviewBusy, setReviewBusy] = useState(false);
  const [reviewError, setReviewError] = useState<string | null>(null);
  const [tmPreview, setTmPreview] = useState<TaskmasterDisclosurePreview | null>(null);
  const [tmPreviewBusy, setTmPreviewBusy] = useState(true);
  const [tmPreviewError, setTmPreviewError] = useState<string | null>(null);
  const [tmReview, setTmReview] = useState<TaskmasterDisclosureReview | null>(null);
  const [tmReviewBusy, setTmReviewBusy] = useState(false);
  const [tmReviewError, setTmReviewError] = useState<string | null>(null);
  const generation = useRef(0);
  const inFlight = useRef(false);
  const previewGeneration = useRef(0);
  const previewInFlight = useRef(false);
  const reviewGeneration = useRef(0);
  const reviewInFlight = useRef(false);
  const tmPreviewGeneration = useRef(0);
  const tmPreviewInFlight = useRef(false);
  const tmReviewGeneration = useRef(0);
  const tmReviewInFlight = useRef(false);

  function clearReview() {
    reviewGeneration.current += 1;
    reviewInFlight.current = false;
    setReview(null);
    setReviewBusy(false);
    setReviewError(null);
  }

  function clearTaskmasterReview() {
    tmReviewGeneration.current += 1;
    tmReviewInFlight.current = false;
    setTmReview(null);
    setTmReviewBusy(false);
    setTmReviewError(null);
  }

  async function update(request?: PrivacyAuthorityMutation) {
    if (inFlight.current) return;
    inFlight.current = true;
    if (request) {
      tmPreviewGeneration.current += 1;
      taskmasterHistory?.record(null);
      setTmPreview(null);
    }
    clearReview();
    clearTaskmasterReview();
    const current = ++generation.current;
    setBusy(true); setError(null); setMessage(null);
    try {
      const next = request ? await window.orkworks.mutatePrivacyAuthority(request) : await window.orkworks.getPrivacyAuthority();
      if (generation.current !== current) return;
      setView(next);
      if (request) {
        window.dispatchEvent?.(new Event("orkworks:privacy-authority-changed"));
        setMessage(authorityMutationSuccessMessage(request.action));
      }
    } catch {
      if (generation.current !== current) return;
      setView(null);
      setError(authorityMutationErrorMessage(request));
    } finally {
      if (generation.current === current) {
        inFlight.current = false;
        setBusy(false);
        // Supersede reads started before a mutation or explicit refresh.
        previewInFlight.current = false;
        tmPreviewInFlight.current = false;
        void refreshPreview();
        void refreshTaskmasterPreview();
      }
    }
  }
  async function refreshPreview() {
    if (previewInFlight.current) return;
    previewInFlight.current = true;
    clearReview();
    const current = ++previewGeneration.current;
    setPreviewBusy(true); setPreviewError(null);
    try {
      const next = await window.orkworks.getPeonDisclosure();
      if (previewGeneration.current !== current) return;
      setPreview(next);
    } catch (err) {
      if (previewGeneration.current !== current) return;
      setPreview(null);
      setPreviewError(peonPreviewFailureMessage(err));
    } finally {
      if (previewGeneration.current === current) { previewInFlight.current = false; setPreviewBusy(false); }
    }
  }
  async function startPeonReview(updates: UpdateRequest = false) {
    if (reviewInFlight.current || inFlight.current) return;
    reviewInFlight.current = true;
    const current = ++reviewGeneration.current;
    setReviewBusy(true); setReviewError(null);
    try {
      const next = await window.orkworks.preparePeonDisclosureReview(updates);
      if (reviewGeneration.current !== current) return;
      setReview(next);
    } catch (err) {
      if (reviewGeneration.current !== current) return;
      setReview(null);
      setReviewError(updates ? `${updates === "claude-code" ? "Claude Code" : "Codex"} could not be verified. Check the Homebrew installation and signed release list, or start a new review with updates unchecked.` : peonReviewFailureMessage(err));
    } finally {
      if (reviewGeneration.current === current) { reviewInFlight.current = false; setReviewBusy(false); }
    }
  }
  async function refreshTaskmasterPreview() {
    if (inFlight.current || tmPreviewInFlight.current) return;
    tmPreviewInFlight.current = true;
    clearTaskmasterReview();
    const current = ++tmPreviewGeneration.current;
    setTmPreviewBusy(true); setTmPreviewError(null);
    try {
      const next = await window.orkworks.getTaskmasterDisclosure();
      if (tmPreviewGeneration.current !== current) return;
      taskmasterHistory?.record(next);
      setTmPreview(next);
    } catch (err) {
      if (tmPreviewGeneration.current !== current) return;
      taskmasterHistory?.record(null);
      setTmPreview(null);
      setTmPreviewError(taskmasterPreviewFailureMessage(err));
    } finally {
      if (tmPreviewGeneration.current === current) { tmPreviewInFlight.current = false; setTmPreviewBusy(false); }
    }
  }
  async function startTaskmasterReview(purpose: TaskmasterReviewPurpose, updates: UpdateRequest = false) {
    if (tmReviewInFlight.current || inFlight.current) return;
    tmReviewInFlight.current = true;
    const current = ++tmReviewGeneration.current;
    setTmReviewBusy(true); setTmReviewError(null);
    try {
      const next = await window.orkworks.prepareTaskmasterDisclosureReview(purpose, updates);
      if (tmReviewGeneration.current !== current) return;
      setTmReview(next);
    } catch (err) {
      if (tmReviewGeneration.current !== current) return;
      setTmReview(null);
      setTmReviewError(updates ? `${updates === "claude-code" ? "Claude Code" : "Codex"} could not be verified. Check the Homebrew installation and signed release list, or start a new review with updates unchecked.` : taskmasterReviewFailureMessage(err));
    } finally {
      if (tmReviewGeneration.current === current) { tmReviewInFlight.current = false; setTmReviewBusy(false); }
    }
  }
  useEffect(() => {
    void update();
    return () => {
      generation.current += 1; inFlight.current = false;
      previewGeneration.current += 1; previewInFlight.current = false;
      reviewGeneration.current += 1; reviewInFlight.current = false;
      tmPreviewGeneration.current += 1; tmPreviewInFlight.current = false;
      tmReviewGeneration.current += 1; tmReviewInFlight.current = false;
    };
  }, []);

  const canStartPeonReview = !settingsRecoveryRequired && !busy && !reviewBusy && view?.state === "stored" && !view.locallyDenied;
  const canStartTaskmasterReview = !busy && !tmReviewBusy && view?.state === "stored" && !view.locallyDenied;

  return <section aria-labelledby="privacy-authority-heading" className="settings-section provider-permissions">
    <div className="permission-heading">
      <h3 id="privacy-authority-heading">Workspace permissions</h3>
      <button type="button" disabled={busy} onClick={() => void update()} title="Refresh stored authorizations">
        <RefreshCw aria-hidden="true" size={15} />
        <span className="sr-only">{busy ? "Loading stored authorizations…" : "Refresh stored authorizations"}</span>
      </button>
    </div>
    <p className="settings-section-copy">Live model dispatch requires a matching authorization for each use. Approval is separate from provider sign-in and takes effect immediately. An update can change the tool’s location even when its name stays the same.</p>
    {(preview || tmPreview) && <div className="permission-workspace">{preview?.workspace ?? tmPreview?.workspace}</div>}
    {renderAuthorityRecoveryBanner({ view, busy, onUpdate: (request) => void update(request) })}
    {error && <p role="alert">{error}</p>}
    {message && <p role="status">{message}</p>}

    {renderPeonConsentFieldset({
      sessions,
      appliedPeon,
      peonRestoring,
      view,
      busy,
      preview,
      previewBusy,
      previewError,
      review,
      reviewBusy,
      reviewError,
      settingsRecoveryRequired,
      canStartPeonReview,
      onApprove: (request) => void update(request),
      onClearReview: clearReview,
      onStartReview: updates => void startPeonReview(updates),
    })}

    {renderTaskmasterConsentFieldset({
      previous: tmPreviewBusy && !busy && view?.state === "stored" && !view.locallyDenied
        ? taskmasterHistory?.last ?? null : null,
      view,
      busy,
      tmPreview,
      tmPreviewBusy,
      tmPreviewError,
      onRetryPreview: () => void refreshTaskmasterPreview(),
      tmReview,
      tmReviewBusy,
      tmReviewError,
      canStartTaskmasterReview,
      onApprove: (request) => void update(request),
      onClearReview: clearTaskmasterReview,
      onStartReview: (purpose, updates) => void startTaskmasterReview(purpose, updates),
    })}

    <details>
      <summary>What data can be sent?</summary>
      <fieldset aria-labelledby="peon-disclosure-preview-heading">
        <legend id="peon-disclosure-preview-heading">Current Peon disclosure preview</legend>
        <p className="settings-section-copy">Preview only. These limits apply to the current Peon setup. Reviewing this preview does not store an authorization.</p>
        {preview && renderPeonDisclosureFacts(preview)}
        <button type="button" disabled={previewBusy} onClick={() => void refreshPreview()}>{previewBusy ? "Loading Peon preview…" : "Refresh Peon preview"}</button>
      </fieldset>
      <fieldset aria-labelledby="taskmaster-disclosure-preview-heading">
        <legend id="taskmaster-disclosure-preview-heading">Current Taskmaster disclosure preview</legend>
        <p className="settings-section-copy">Preview only. These limits apply to the current Taskmaster setup. Reviewing this preview does not store an authorization.</p>
        {tmPreview && <>
          {tmPreview.manual && renderTaskmasterDisclosureFacts(tmPreview.manual, tmPreview.workspace)}
          {tmPreview.background
            ? renderTaskmasterDisclosureFacts(tmPreview.background, tmPreview.workspace)
            : <p>Background automatic analysis is currently disabled for this workspace.</p>}
        </>}
        <button type="button" disabled={busy || tmPreviewBusy} onClick={() => void refreshTaskmasterPreview()}>{tmPreviewBusy ? "Loading Taskmaster preview…" : "Refresh Taskmaster preview"}</button>
      </fieldset>
    </details>
    {view?.state === "stored" && renderStoredGrantsDetails({ view, busy, onUpdate: (request) => void update(request) })}
  </section>;
}
