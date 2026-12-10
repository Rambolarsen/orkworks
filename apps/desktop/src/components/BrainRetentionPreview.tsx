import { useEffect, useRef, useState } from "react";
import { previewBrainRetention, type RetentionPreview } from "../retentionPreviewApi";
import Button from "./Button";
import Input from "./Input";

const reasonLabels = {
  obsolete: "Old and unprotected", latest: "Latest report", previous: "Previous report",
  baseline: "Comparison baseline", current_run: "Current run", recommendation: "Recommendation evidence",
  too_young: "Not old enough", capture_unavailable: "Complete ownership or evidence could not be verified",
  workspace_unavailable: "Workspace is unavailable", busy: "Preview already in progress", deadline: "Preview deadline exceeded",
  unsupported_platform: "This storage profile is not qualified", invalid_history: "Report history could not be verified",
  running: "Brain analysis is running or settling", invalid_threshold: "Invalid threshold",
} as const;

export default function BrainRetentionPreview({ workspacePath }: { workspacePath: string | null }) {
  const [draft, setDraft] = useState("30");
  const [result, setResult] = useState<RetentionPreview | null>(null);
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const request = useRef(0);
  useEffect(() => () => { request.current++; }, [workspacePath]);
  const days = /^\d{1,3}$/.test(draft) ? Number(draft) : null;
  const run = async () => {
    if (days === null || !workspacePath || loading) return;
    const sequence = ++request.current;
    setLoading(true); setResult(null); setFailed(false);
    try {
      const preview = await previewBrainRetention(workspacePath, days);
      if (request.current === sequence) setResult(preview);
    } catch {
      if (request.current === sequence) setFailed(true);
    } finally {
      if (request.current === sequence) setLoading(false);
    }
  };
  return <div className="settings-section">
    <h3>Brain report retention preview</h3>
    <p className="settings-section-copy">Read-only estimate for obsolete, unprotected reports in this workspace. This does not save settings or delete reports.</p>
    <div className="retention-row">
      <label className="retention-label" htmlFor="brain-retention-preview-days">Preview reports older than (days)</label>
      <Input id="brain-retention-preview-days" aria-describedby="brain-retention-preview-hint" type="number" min={0} max={999} style={{ width: 72 }} value={draft}
        onChange={event => { request.current++; setDraft(event.target.value); setResult(null); setFailed(false); setLoading(false); }} />
      <Button disabled={!workspacePath || days === null || loading} onClick={run}>Preview</Button>
      <span className="retention-hint" id="brain-retention-preview-hint">0 = off. Existing report and session retention is unchanged.</span>
    </div>
    <div role="status" aria-live="polite">
      {loading && <p>Preparing read-only preview…</p>}
      {failed && <p>Preview unavailable. Retry when the workspace is ready.</p>}
      {result?.outcome === "off" && <p>Preview threshold is off.</p>}
      {result?.outcome === "unavailable" && <p>Preview unavailable: {reasonLabels[result.reason]}.</p>}
      {result?.outcome === "available" && <>
        <p>{result.counts.eligible} eligible · {result.counts.protected} protected · {result.counts.tooYoung} too young</p>
        {result.danglingReferences > 0 && <p>{result.danglingReferences} historical report references are unavailable; the reason is unknown.</p>}
        <p>Estimated encoded report bytes: {result.rows.filter(row => row.classification === "eligible").reduce((sum, row) => sum + row.estimatedLogicalBytes, 0).toLocaleString()}. Actual reclaimed disk space is unknown.</p>
        <ul>{result.rows.map(row => <li key={row.id} style={{ overflowWrap: "anywhere" }}>{row.completedAt} · {row.id} · {reasonLabels[row.reason]}</li>)}</ul>
      </>}
      <p className="retention-note">Recoverability is unverified. Legacy reports and routine diagnostic expiry are unavailable until separately qualified.</p>
    </div>
  </div>;
}
