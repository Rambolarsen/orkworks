import { useEffect, useRef, useState } from "react";
import type {
  AuthorizationStatus,
  PeonDisclosurePreview,
  PeonDisclosureReview,
  PrivacyAuthorityMutation,
  PrivacyAuthorityView,
  PrivacyGrantView,
  TaskmasterDisclosurePreview,
  TaskmasterDisclosureReview,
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
    return "Taskmaster route changed while reading the preview. Refresh Taskmaster preview to inspect the current disclosure.";
  }
  if (detail.includes("(503)")) {
    return "No qualified Taskmaster route preview is available for the current workspace. Configure Codex, Claude Code, or a direct Ollama Taskmaster route without a proxy to preview what Taskmaster analysis would send.";
  }
  return "Taskmaster disclosure preview is currently unavailable. Refresh Taskmaster preview to retry.";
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

function renderTaskmasterDisclosureFacts(disclosure: TaskmasterPurposeDisclosure, workspace: string) {
  const limits = disclosure.contextLimits;
  const cliLimits = "mode" in limits && limits.mode === "cli_read_only" ? limits : null;
  const ollamaLimits = "mode" in limits ? null : limits;
  return <dl className="recommendation-facts" style={{ overflowWrap: "anywhere" }}>
    <div><dt>Workspace</dt><dd>{workspace}</dd></div>
    <div><dt>Purpose</dt><dd>{purposes[disclosure.purpose]}</dd></div>
    <div><dt>Trigger</dt><dd>{disclosure.automatic ? "Automatic background evaluation" : "Explicit user-triggered analysis"}</dd></div>
    <div><dt>Provider / model</dt><dd>{disclosure.provider} / {disclosure.model}</dd></div>
    <div><dt>Configured endpoint</dt><dd>{disclosure.endpoint ?? "Managed by CLI tool (no direct URL)"}</dd></div>
    {cliLimits && <div><dt>Reasoning effort</dt><dd>{cliLimits.reasoningEffort ?? "Provider default"}</dd></div>}
    <div><dt>Execution</dt><dd>{execution[disclosure.execution]}</dd></div>
    <div><dt>Content scope</dt><dd>{contexts[disclosure.context]}</dd></div>
    {cliLimits ? <>
      <div><dt>Repository inspection</dt><dd>Read-only direct workspace inspection by CLI tool (no sidecar file/byte caps or path-exclusion filtering; CLI follows its own read-only sandbox/tool rules).</dd></div>
      <div><dt>Workspace observations &amp; Brain knowledge</dt><dd>Up to {cliLimits.maxWorkflowObservations} recent workflow observations ({cliLimits.maxObservationDescriptionChars} chars description / {cliLimits.maxObservationEvidenceChars} chars evidence each) and verified signed Brain reference pages (up to {cliLimits.embeddedBrainPageBudgetBytes} bytes embedded, remainder read-only).</dd></div>
      {disclosure.automatic && <div><dt>Background cadence</dt><dd>Automatic background runs on workspace open or Git HEAD change, capped at {cliLimits.maxBackgroundRunsPerDay} runs/day with {cliLimits.backgroundCooldownMinutes}-minute workspace cooldown.</dd></div>}
    </> : ollamaLimits ? <>
      <div><dt>Excluded paths</dt><dd>{disclosure.exclusions.length ? <ul>{disclosure.exclusions.map((path, index) => <li key={index}>{path}</li>)}</ul> : "None recorded"}</dd></div>
      <div><dt>Workspace observation &amp; recommendation limits</dt><dd>Up to {ollamaLimits.maxWorkflowObservations} workflow observations, up to {ollamaLimits.maxProposedRecommendations} proposed recommendations, and rollup snapshots up to {ollamaLimits.maxRollupInputBytes} bytes.</dd></div>
      <div><dt>Repository file limits</dt><dd>{ollamaLimits.repositoryFilesEnabled ? `Up to ${ollamaLimits.maxFiles} files, ${ollamaLimits.maxSingleFileBytes} bytes per file (${ollamaLimits.maxRanges} ranges of up to ${ollamaLimits.maxRangeBytes} bytes), ${ollamaLimits.maxTotalBytes} total bytes, depth ${ollamaLimits.maxDepth}, ${ollamaLimits.maxPaths} traversed paths${ollamaLimits.maxCatalogPaths > 0 ? `; path catalog up to ${ollamaLimits.maxCatalogPaths} paths (${ollamaLimits.maxCatalogBytes} bytes)` : "; no path catalog"}.` : "Repository files disabled (0 files, 0 bytes)."}</dd></div>
    </> : null}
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

export default function PrivacyAuthoritySettings({ settingsRecoveryRequired = false }: { settingsRecoveryRequired?: boolean } = {}) {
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
        setMessage(request.action === "approvePeon"
          ? "Peon authorization stored for the reviewed disclosure. Peon automatic observation is now authorized for this workspace until revoked or the route changes."
          : request.action === "approveTaskmasterManual"
            ? "Taskmaster explicit analysis authorization stored for the reviewed disclosure for this workspace."
            : request.action === "approveTaskmasterBackground"
              ? "Taskmaster automatic analysis authorization stored for the reviewed disclosure for this workspace."
              : "Stored provider authorization updated immediately.");
      }
    } catch {
      if (generation.current !== current) return;
      setView(null);
      setError(request
        ? request.action === "approvePeon"
          ? "Peon authorization was not confirmed. Refresh and start a new Peon disclosure review before retrying."
          : (request.action === "approveTaskmasterManual" || request.action === "approveTaskmasterBackground")
            ? "Taskmaster authorization was not confirmed. Refresh and start a new Taskmaster disclosure review before retrying."
            : "Stored authority update not confirmed. Refresh before retrying."
        : "Stored authorizations unavailable. Refresh to retry.");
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
  async function startPeonReview() {
    if (reviewInFlight.current || inFlight.current) return;
    reviewInFlight.current = true;
    const current = ++reviewGeneration.current;
    setReviewBusy(true); setReviewError(null);
    try {
      const next = await window.orkworks.preparePeonDisclosureReview();
      if (reviewGeneration.current !== current) return;
      setReview(next);
    } catch (err) {
      if (reviewGeneration.current !== current) return;
      setReview(null);
      setReviewError(peonReviewFailureMessage(err));
    } finally {
      if (reviewGeneration.current === current) { reviewInFlight.current = false; setReviewBusy(false); }
    }
  }
  async function refreshTaskmasterPreview() {
    if (tmPreviewInFlight.current) return;
    tmPreviewInFlight.current = true;
    clearTaskmasterReview();
    const current = ++tmPreviewGeneration.current;
    setTmPreviewBusy(true); setTmPreviewError(null);
    try {
      const next = await window.orkworks.getTaskmasterDisclosure();
      if (tmPreviewGeneration.current !== current) return;
      setTmPreview(next);
    } catch (err) {
      if (tmPreviewGeneration.current !== current) return;
      setTmPreview(null);
      setTmPreviewError(taskmasterPreviewFailureMessage(err));
    } finally {
      if (tmPreviewGeneration.current === current) { tmPreviewInFlight.current = false; setTmPreviewBusy(false); }
    }
  }
  async function startTaskmasterReview(purpose: TaskmasterReviewPurpose) {
    if (tmReviewInFlight.current || inFlight.current) return;
    tmReviewInFlight.current = true;
    const current = ++tmReviewGeneration.current;
    setTmReviewBusy(true); setTmReviewError(null);
    try {
      const next = await window.orkworks.prepareTaskmasterDisclosureReview(purpose);
      if (tmReviewGeneration.current !== current) return;
      setTmReview(next);
    } catch (err) {
      if (tmReviewGeneration.current !== current) return;
      setTmReview(null);
      setTmReviewError(taskmasterReviewFailureMessage(err));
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

  function statusLine(route: {provider: string; model: string} | null | undefined, status: AuthorizationStatus | undefined, loading: boolean, recovery: boolean, label?: string) {
    const blocked = recovery || view?.state !== "stored" || view.locallyDenied;
    const state = busy || loading ? "checking" : blocked ? "unavailable" : status ?? "unavailable";
    const labels = {
      authorized: "Authorized",
      changed: "Review changed setup",
      missing: "Approval needed",
      unavailable: "Cannot verify permission",
      checking: "Checking…",
    };
    return <div className="permission-line">
      <span>{label && <strong>{label} · </strong>}{route && <>{route.provider} / {route.model}</>}</span>
      <strong role="status" data-state={state}>{labels[state]}</strong>
    </div>;
  }

  return <section aria-labelledby="privacy-authority-heading" className="settings-section provider-permissions">
    <h3 id="privacy-authority-heading">Workspace permissions</h3>
    <p className="settings-section-copy">Live model dispatch requires a matching authorization for each use. Approval is separate from provider sign-in and takes effect immediately. An update can change the tool’s location even when its name stays the same.</p>
    {(preview || tmPreview) && <div className="permission-workspace">{preview?.workspace ?? tmPreview?.workspace}</div>}
    {view?.state === "stored" && <>
      {view.locallyDenied && <p role="alert">The authority owner has a pending local denial. Refresh, then retry the same failed revocation or explicitly revoke all stored grants.</p>}
    </>}
    {(view?.state === "recovery-required" || view?.state === "corrupt") && <>
      <p role="alert">{view.state === "corrupt" ? "Stored authority is corrupt." : "Stored authority requires recovery."} Recovery replaces the authority document with an empty document for all workspaces. Existing grants will not be restored.</p>
      <button type="button" disabled={busy} onClick={() => void update(view.state === "corrupt" ? {action:"recoverCorrupt",recoveryToken:view.recoveryToken} : {action:"recoverPending",pendingId:view.pendingId})}>Recover with no grants</button>
    </>}
    {error && <p role="alert">{error}</p>}
    {message && <p role="status">{message}</p>}
    <button type="button" disabled={busy} onClick={() => void update()}>{busy ? "Loading stored authorizations…" : "Refresh stored authorizations"}</button>

    <fieldset aria-labelledby="peon-consent-review-heading">
      <legend id="peon-consent-review-heading">Peon · Automatic observation</legend>
      {statusLine(preview, preview?.authorization, previewBusy, settingsRecoveryRequired)}
      {previewError && <p role="status">{previewError}</p>}
      {review ? <>
        <p className="settings-section-copy">Check the workspace and data below. Approving authorizes Peon automatic observation for this workspace only until revoked or the route changes.</p>
        {renderPeonDisclosureFacts(review)}
        <button type="button" disabled={busy || reviewBusy || settingsRecoveryRequired} onClick={() => void update({ action: "approvePeon", expectedRevision: review.expectedRevision, reviewToken: review.reviewToken })}>Confirm Peon approval</button>
        <button type="button" disabled={busy} onClick={clearReview}>Cancel review</button>
      </> : <>
        {reviewError && <p role="alert">{reviewError}</p>}
        <button type="button" disabled={!canStartPeonReview} onClick={() => void startPeonReview()}>{reviewBusy ? "Preparing Peon review…" : "Review Peon disclosure for approval"}</button>
      </>}
    </fieldset>

    <fieldset aria-labelledby="taskmaster-consent-review-heading">
      <legend id="taskmaster-consent-review-heading">Taskmaster</legend>
      {tmReview ? <>
        <p className="settings-section-copy">Check the workspace and data below. Approving authorizes this single Taskmaster purpose for this workspace only until revoked or the route or settings change.</p>
        {renderTaskmasterDisclosureFacts(tmReview, tmReview.workspace)}
        <button
          type="button"
          disabled={busy || tmReviewBusy}
          onClick={() => void update({
            action: tmReview.purpose === "taskmaster_background" ? "approveTaskmasterBackground" : "approveTaskmasterManual",
            expectedRevision: tmReview.expectedRevision,
            reviewToken: tmReview.reviewToken,
          })}
        >
          {tmReview.purpose === "taskmaster_background"
            ? "Confirm Taskmaster automatic analysis approval"
            : "Confirm Taskmaster explicit analysis approval"}
        </button>
        <button type="button" disabled={busy} onClick={clearTaskmasterReview}>Cancel Taskmaster review</button>
      </> : <>
        {tmPreviewError && <p role="status">{tmPreviewError}</p>}
        {statusLine(tmPreview?.manual, tmPreview?.manualAuthorization, tmPreviewBusy, false, "On request")}
        {tmReviewError && <p role="alert">{tmReviewError}</p>}
        <button type="button" disabled={!canStartTaskmasterReview} onClick={() => void startTaskmasterReview("taskmaster_manual")}>{tmReviewBusy ? "Preparing Taskmaster review…" : "Review Taskmaster explicit analysis"}</button>
        {tmPreview && !tmPreview.background ? <p>Automatic analysis is off.</p> :
          statusLine(tmPreview?.background, tmPreview?.backgroundAuthorization, tmPreviewBusy, false, "Automatic")}
        <button type="button" disabled={!canStartTaskmasterReview || (!!tmPreview && !tmPreview.background)} onClick={() => void startTaskmasterReview("taskmaster_background")}>{tmReviewBusy ? "Preparing Taskmaster review…" : "Review Taskmaster automatic analysis"}</button>
      </>}
    </fieldset>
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
        <button type="button" disabled={tmPreviewBusy} onClick={() => void refreshTaskmasterPreview()}>{tmPreviewBusy ? "Loading Taskmaster preview…" : "Refresh Taskmaster preview"}</button>
      </fieldset>
    </details>
    {view?.state === "stored" && <details open={view.locallyDenied || undefined}>
      <summary>Stored provider authorizations across all workspaces ({view.grants.length})</summary>
      <p>These include older setups. Revoking stops future sends immediately and discards in-flight results, but cannot recall data already sent.</p>
      {view.grants.length === 0 && <p>No stored grants.</p>}
      {view.grants.map(grant => <fieldset key={grant.grantRevision.join("-")}>
        <legend>{purposes[grant.purpose]}</legend>
        <dl className="recommendation-facts" style={{overflowWrap:"anywhere"}}>
          <div><dt>Workspace</dt><dd>{grant.workspace}</dd></div>
          <div><dt>Provider / model</dt><dd>{grant.provider} / {grant.model}</dd></div>
          <div><dt>Configured endpoint</dt><dd>{grant.endpoint ?? "Managed by CLI tool (no direct URL)"}</dd></div>
          <div><dt>Execution</dt><dd>{execution[grant.execution]}</dd></div>
          <div><dt>Content scope</dt><dd>{contexts[grant.context]}</dd></div>
          <div><dt>Excluded paths</dt><dd>{grant.exclusions.length ? <ul>{grant.exclusions.map((path, index) => <li key={index}>{path}</li>)}</ul> : "None recorded"}</dd></div>
          <div><dt>Disclosure version</dt><dd>{grant.disclosureVersion}</dd></div>
        </dl>
        <button type="button" aria-label={`Revoke stored grant: ${purposes[grant.purpose]} for ${grant.workspace}`} disabled={busy} onClick={() => void update({action:"revokeGrant",expectedRevision:view.revision,grantRevision:grant.grantRevision})}>Revoke stored grant</button>
      </fieldset>)}
      <button type="button" disabled={busy || (!view.grants.length && !view.locallyDenied)} onClick={() => void update({action:"revokeAll",expectedRevision:view.revision})}>Revoke all stored grants across workspaces</button>
    </details>}
  </section>;
}
