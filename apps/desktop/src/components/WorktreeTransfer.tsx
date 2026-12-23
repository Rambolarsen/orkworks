import { useEffect, useRef, useState } from "react";
import type { ProviderRuntimeResponse, SessionInfo } from "../api";
import type { CreateSessionOptions, HarnessConfig } from "../harnessTypes";
import { getHarnessDetectionStatus } from "../harnessDetection";
import {
  computeHandoverDigest, frameUntrustedContinuationHandover, validateContinuationHandover,
  type OrdinaryContinuationDraft,
} from "../ordinaryContinuation";

interface Props {
  seed: OrdinaryContinuationDraft;
  source: NonNullable<OrdinaryContinuationDraft["transferSource"]>;
  sessions: SessionInfo[];
  workspace: string;
  harnesses: HarnessConfig[];
  runtime: ProviderRuntimeResponse | null;
  stop: (id: string, action: "close", token: string) => Promise<void>;
  start: (options: CreateSessionOptions) => Promise<void>;
  cancel: () => void;
}

export default function WorktreeTransfer({ seed, source, sessions, workspace, harnesses, runtime, stop, start, cancel }: Props) {
  const [note, setNote] = useState(seed.handoverText);
  const [confirmedToken, setConfirmedToken] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const lock = useRef(false);
  const active = useRef(true);
  useEffect(() => {
    active.current = true;
    return () => { active.current = false; };
  }, []);
  const id = seed.predecessorSessionId;
  const row = sessions.find(s => s.id === id && s.created_at === source.createdAt);
  const closed = row?.sessionState === "closed" && row.lifecycle === "dead";
  const token = row?.sessionActionToken;
  const unchanged = row?.worktreeBinding?.root === source.root && (row.managedWorktree?.branch || row.branch) === source.branch;
  const confirmed = closed && !!token && confirmedToken === token;
  useEffect(() => { setConfirmedToken(undefined); }, [closed, token, unchanged]);
  const available = runtime && harnesses.some(h => h.id === "claude-code" && !h.retired)
    && !runtime.providers.some(p => (p.harnessId ?? p.id) === "claude-code"
      && ["disabled", "capped", "checking_capacity"].includes(p.effectiveState))
    && !sessions.some(s => (s.harnessId ?? s.harness) === "claude-code" && s.lifecycle === "alive"
      && (s.atUsageLimit || s.capacityCheckPending));
  const validation = validateContinuationHandover(note);
  const allowed = unchanged && token && workspace && available && note.trim() && validation.valid
    && (closed ? confirmed : token === source.token && row?.atUsageLimit && !row.capacityCheckPending);

  async function proceed() {
    if (lock.current || !allowed || !token) return;
    lock.current = true;
    setBusy(true);
    setError("");
    try {
      const detection = await getHarnessDetectionStatus("claude-code");
      if (!active.current) return;
      if (!detection.ok || !detection.status.toolDetected) {
        setError("Claude Code is unavailable. Check the installation before continuing.");
        return;
      }
      if (!closed) {
        await stop(id, "close", token);
        return;
      }
      const lineage = {
        lineageId: seed.lineageId, predecessorSessionId: id, continuationIndex: seed.continuationIndex,
        handoverDigest: await computeHandoverDigest(note),
      };
      if (!active.current) return;
      await start({
        harnessId: "claude-code", expectedWorkspacePath: workspace,
        transfer: { workspace, root: source.root, branch: source.branch, closedToken: token, backgroundJobsStopped: true },
        initialPrompt: frameUntrustedContinuationHandover(note, lineage), continuationLineage: lineage,
      });
    } catch {
      setError(closed ? "Transfer unconfirmed. Keep this note and check for a Claude session before recovery."
        : "Could not confirm Codex stopped. Refresh the session before continuing.");
    } finally {
      lock.current = false;
      setBusy(false);
    }
  }

  return <section className="new-session-composer" aria-labelledby="new-session-title">
    <div className="new-session-composer-card">
      <header className="new-session-header">
        <h2 id="new-session-title">Transfer worktree to Claude Code</h2>
        <p className="new-session-workspace-context">{source.branch} · {source.root}</p>
        <p>{closed ? "Codex has stopped. Transferring permanently disables resume for this Codex session."
          : "Review the note before stopping Codex. Claude starts only after a separate confirmation."}</p>
      </header>
      <div className="new-session-body">
        <div className="new-session-row new-session-row--prompt">
          <textarea className="new-session-textarea" data-shell-composer-focus aria-label="Handover note"
            disabled={busy} value={note} onChange={e => setNote(e.target.value)} />
        </div>
        {closed && <label><input type="checkbox" checked={confirmed} disabled={busy}
          onChange={e => setConfirmedToken(e.target.checked ? token ?? undefined : undefined)} /> I verified that no background jobs are writing to this worktree.</label>}
        <p role="status">{error || validation.error || (!unchanged ? "Worktree changed. Reopen the handover."
          : !available ? "Checking Claude Code availability. Check usage and settings if unavailable." : "")}</p>
      </div>
      <footer className="new-session-footer">
        <div className="new-session-actions">
          <button type="button" disabled={busy} className="new-session-cancel" onClick={cancel}>Cancel</button>
          <button type="button" className="new-session-confirm" disabled={busy || !allowed} onClick={() => void proceed()}>
            {busy ? "Checking…" : closed ? "Transfer and start Claude Code" : "Stop Codex"}
          </button>
        </div>
      </footer>
    </div>
  </section>;
}
