import { useEffect, useRef, useState } from "react";
import type { PeonDisclosurePreview, PrivacyAuthorityMutation, PrivacyAuthorityView, PrivacyGrantView } from "../privacyAuthority";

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
    return "No qualified Peon Ollama route preview is available for the current workspace. Configure and apply a direct Ollama Peon route without a proxy to preview what automatic observation would send.";
  }
  return "Peon disclosure preview is currently unavailable. Refresh Peon preview to retry.";
}

export default function PrivacyAuthoritySettings() {
  const [view, setView] = useState<PrivacyAuthorityView | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [preview, setPreview] = useState<PeonDisclosurePreview | null>(null);
  const [previewBusy, setPreviewBusy] = useState(true);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const generation = useRef(0);
  const inFlight = useRef(false);
  const previewGeneration = useRef(0);
  const previewInFlight = useRef(false);

  async function update(request?: PrivacyAuthorityMutation) {
    if (inFlight.current) return;
    inFlight.current = true;
    const current = ++generation.current;
    setBusy(true); setError(null); setMessage(null);
    try {
      const next = request ? await window.orkworks.mutatePrivacyAuthority(request) : await window.orkworks.getPrivacyAuthority();
      if (generation.current !== current) return;
      setView(next);
      if (request) setMessage("Stored authority updated. Live dispatch enforcement is not integrated yet.");
    } catch {
      if (generation.current !== current) return;
      setView(null);
      setError(request ? "Stored authority update not confirmed. Refresh before retrying; live dispatch is not affected by this control yet." : "Stored authorizations unavailable. Refresh to retry.");
    } finally {
      if (generation.current === current) { inFlight.current = false; setBusy(false); }
    }
  }
  async function refreshPreview() {
    if (previewInFlight.current) return;
    previewInFlight.current = true;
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
  useEffect(() => {
    void update();
    void refreshPreview();
    return () => {
      generation.current += 1; inFlight.current = false;
      previewGeneration.current += 1; previewInFlight.current = false;
    };
  }, []);

  return <section aria-labelledby="privacy-authority-heading" className="settings-section">
    <h3 id="privacy-authority-heading">Stored provider authorizations</h3>
    <p className="settings-section-copy">Peon and Taskmaster authorizations across all workspaces. These records are not yet enforced at live dispatch; removing them does not stop current provider requests or change provider preferences. Changes apply immediately, independently of Save recommendation settings. No new authorization can be granted here.</p>
    {view?.state === "stored" && <>
      {view.locallyDenied && <p role="alert">The authority owner has a pending local denial. Refresh, then retry the same failed revocation or explicitly revoke all stored grants.</p>}
      {view.grants.length === 0 && <p>No stored grants.</p>}
      {view.grants.map(grant => <fieldset key={grant.grantRevision.join("-")}>
        <legend>{purposes[grant.purpose]}</legend>
        <dl className="recommendation-facts" style={{overflowWrap:"anywhere"}}>
          <div><dt>Workspace</dt><dd>{grant.workspace}</dd></div>
          <div><dt>Provider / model</dt><dd>{grant.provider} / {grant.model}</dd></div>
          <div><dt>Configured endpoint</dt><dd>{grant.endpoint ?? "Not disclosed"}</dd></div>
          <div><dt>Execution</dt><dd>{execution[grant.execution]}</dd></div>
          <div><dt>Content scope</dt><dd>{contexts[grant.context]}</dd></div>
          <div><dt>Excluded paths</dt><dd>{grant.exclusions.length ? <ul>{grant.exclusions.map((path, index) => <li key={index}>{path}</li>)}</ul> : "None recorded"}</dd></div>
          <div><dt>Disclosure version</dt><dd>{grant.disclosureVersion}</dd></div>
        </dl>
        <button type="button" aria-label={`Revoke stored grant: ${purposes[grant.purpose]} for ${grant.workspace}`} disabled={busy} onClick={() => void update({action:"revokeGrant",expectedRevision:view.revision,grantRevision:grant.grantRevision})}>Revoke stored grant</button>
      </fieldset>)}
      <button type="button" disabled={busy || (!view.grants.length && !view.locallyDenied)} onClick={() => void update({action:"revokeAll",expectedRevision:view.revision})}>Revoke all stored grants across workspaces</button>
    </>}
    {(view?.state === "recovery-required" || view?.state === "corrupt") && <>
      <p role="alert">{view.state === "corrupt" ? "Stored authority is corrupt." : "Stored authority requires recovery."} Recovery replaces the authority document with an empty document for all workspaces. Existing grants will not be restored.</p>
      <button type="button" disabled={busy} onClick={() => void update(view.state === "corrupt" ? {action:"recoverCorrupt",recoveryToken:view.recoveryToken} : {action:"recoverPending",pendingId:view.pendingId})}>Recover with no grants</button>
    </>}
    {error && <p role="alert">{error}</p>}
    {message && <p role="status">{message}</p>}
    <button type="button" disabled={busy} onClick={() => void update()}>{busy ? "Loading stored authorizations…" : "Refresh stored authorizations"}</button>

    <fieldset aria-labelledby="peon-disclosure-preview-heading">
      <legend id="peon-disclosure-preview-heading">Current Peon disclosure preview</legend>
      <p className="settings-section-copy">Preview only. Shows the sidecar-derived Peon route and outgoing context limits for the current workspace. Live dispatch enforcement is not integrated yet and no authorization can be granted here.</p>
      {preview && <dl className="recommendation-facts" style={{overflowWrap:"anywhere"}}>
        <div><dt>Workspace</dt><dd>{preview.workspace}</dd></div>
        <div><dt>Purpose</dt><dd>{purposes[preview.purpose]}</dd></div>
        <div><dt>Provider / model</dt><dd>{preview.provider} / {preview.model}</dd></div>
        <div><dt>Configured endpoint</dt><dd>{preview.endpoint}</dd></div>
        <div><dt>Execution</dt><dd>{execution[preview.execution]}</dd></div>
        <div><dt>Content scope</dt><dd>{contexts[preview.context]}. Terminal text and typed/pasted input may contain private content; OrkWorks does not promise secret detection.</dd></div>
        <div><dt>Outgoing text limits</dt><dd>Output/final-scan prefix: up to {preview.contextLimits.outputPrefixMaxScalars} Unicode scalars; title instruction prefix: up to {preview.contextLimits.titleInstructionPrefixMaxScalars} Unicode scalars; title recent-output suffix: up to {preview.contextLimits.titleRecentOutputSuffixMaxScalars} Unicode scalars (includes contextual refinement flag).</dd></div>
        <div><dt>Derived PR references</dt><dd>Up to {preview.contextLimits.derivedPrReferenceMaxCount} distinct positive IDs (up to {preview.contextLimits.derivedPrReferenceMaxDigits} digits each), scanned from full available terminal output (output/final scan) and full user instruction (title).</dd></div>
        <div><dt>Disclosure version</dt><dd>{preview.disclosureVersion}</dd></div>
      </dl>}
      {previewError && <p role="status">{previewError}</p>}
      <button type="button" disabled={previewBusy} onClick={() => void refreshPreview()}>{previewBusy ? "Loading Peon preview…" : "Refresh Peon preview"}</button>
    </fieldset>
  </section>;
}
