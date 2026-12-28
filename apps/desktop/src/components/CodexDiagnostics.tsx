import { useLayoutEffect, useRef, useState } from "react";
import type { CaptureSubject } from "../peonCaptureInspector";

type View = { state: "recording"; count: number } | { state: "preview"; rows: string[]; remainingMs: number } | { state: "incomplete" };
type Action = "start" | "finish" | "dismiss" | "status";
export type CodexDiagnosticsBridge = (action: Action, subject: CaptureSubject) => Promise<View | null>;

export default function CodexDiagnostics({ subject }: { subject: CaptureSubject }) {
  const bridge = window.orkworks.codexDiagnostics;
  const target = useRef(subject);
  const [view, setView] = useState<View | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const sequence = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const expiry = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const active = useRef(false);

  function clear() {
    sequence.current++;
    clearTimeout(timer.current);
    clearTimeout(expiry.current);
    if (active.current) void bridge?.("dismiss", target.current).catch(() => { });
    active.current = false;
  }
  function dismiss(message = "") {
    clear();
    setView(null);
    setNotice(message);
    setBusy(false);
  }
  useLayoutEffect(() => {
    function hide() { if (document.hidden) dismiss(); }
    document.addEventListener("visibilitychange", hide);
    const unsubscribe = window.orkworks.onCodexDiagnosticsCleared?.(() => dismiss("Diagnostics ended."));
    return () => { unsubscribe?.(); document.removeEventListener("visibilitychange", hide); clear(); };
  }, []);

  async function run(action: Exclude<Action, "dismiss">) {
    if (!bridge) return;
    const ticket = ++sequence.current;
    clearTimeout(timer.current);
    active.current = true;
    if (action !== "status") setBusy(true);
    setNotice("");
    const requested = Date.now();
    const next = await bridge(action, target.current).catch(() => null);
    if (ticket !== sequence.current) return;
    setBusy(false);
    if (!next || document.hidden) {
      dismiss(action === "start" ? "Cancelled or unavailable. Check that this session uses the updated Codex integration." : "Diagnostics ended or the connection was lost.");
      return;
    }
    if (next.state === "incomplete") {
      dismiss("Incomplete coverage. The samples were discarded.");
      return;
    }
    if (next.state === "preview") {
      const left = next.remainingMs - (Date.now() - requested);
      if (left <= 0) { dismiss("Preview expired."); return; }
      clearTimeout(expiry.current);
      expiry.current = setTimeout(() => dismiss("Preview expired."), left);
    }
    setView(next);
    timer.current = setTimeout(() => void run("status"), 1500);
  }
  if (!bridge) return null;
  return <section className="codex-diagnostics" aria-label="Codex hook diagnostics">
    <strong>Codex hook diagnostics</strong>
    <p role="status">{notice || (view?.state === "recording"
      ? view.count + " of 16 events · Stops after 15 minutes"
      : view?.state === "preview" ? "Temporary preview · Matching numbers identify the same turn or tool use."
        : "Check tool and approval events in memory for this session.")}</p>
    {view?.state === "preview" && <ol>{view.rows.map((row, i) => <li key={i}>{row}</li>)}</ol>}
    {!view && <button className="debug-injection-apply" type="button" disabled={busy} onClick={() => void run("start")}>Start diagnostics</button>}
    {view?.state === "recording" && <button className="debug-injection-apply" type="button" disabled={busy || !view.count} onClick={() => void run("finish")}>Finish and review</button>}
    {view && <button className="debug-injection-apply" type="button" onClick={() => dismiss()}>{view.state === "preview" ? "Dismiss" : "Cancel"}</button>}
  </section>;
}
