import { useEffect, useRef, useState } from "react";
import type { PrivacyAuthorityMutation, PrivacyAuthorityView, PrivacyGrantView } from "../privacyAuthority";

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

export default function PrivacyAuthoritySettings() {
  const [view, setView] = useState<PrivacyAuthorityView | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const generation = useRef(0);
  const inFlight = useRef(false);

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
  useEffect(() => {
    void update();
    return () => { generation.current += 1; inFlight.current = false; };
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
  </section>;
}
